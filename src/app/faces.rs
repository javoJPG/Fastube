//! Las fotos de los canales.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;
use std::path::Path;
use std::time::Duration;

use iced::widget::image::Handle as Picture;
use iced::{Task, task};
use lru::LruCache;
use serde::{Deserialize, Serialize};

use super::{Message, State, flush, save, videos};
use crate::error::Error;
use crate::models::{Channel, ChannelId, Video};
use crate::services::thumbnails;
use crate::services::youtube::{self, Page};
use crate::storage::{Collection, Entry};

/// Fotos en memoria, de 16 KB cada una; el resto se vuelve a leer del disco.
const MAX_FACES: NonZeroUsize = NonZeroUsize::new(300).unwrap();
const MAX_KNOWN: usize = 3_000;
/// Canales que se consultan de una vez.
const TOGETHER: usize = 24;
/// Los que esperan; al pasar deprisa por una lista larga se olvidan los primeros.
const MAX_WANTED: usize = 72;
/// Espera para juntar los que aparecen a la vez.
const GATHER: Duration = Duration::from_millis(300);

/// Dónde está la foto de un canal, si hubo que preguntarlo.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Known {
    channel: ChannelId,
    avatar: String,
}

impl Entry for Known {
    type Id = ChannelId;

    fn id(&self) -> &ChannelId {
        &self.channel
    }
}

pub struct Faces {
    ready: LruCache<ChannelId, Picture>,
    /// Descargas en curso; quitarlas de aquí las cancela.
    loading: HashMap<ChannelId, task::Handle>,
    /// Están a la vista, pero aún no se sabe dónde está su foto.
    wanted: Vec<ChannelId>,
    /// La espera o la consulta en curso.
    asking: Option<task::Handle>,
    failed: HashSet<ChannelId>,
    known: Collection<Known>,
}

impl Default for Faces {
    fn default() -> Self {
        Self {
            ready: LruCache::new(MAX_FACES),
            loading: HashMap::new(),
            wanted: Vec::new(),
            asking: None,
            failed: HashSet::new(),
            known: Collection::default(),
        }
    }
}

impl Faces {
    /// Son datos que se pueden volver a pedir: si el archivo está mal, no se avisa.
    pub fn open(dir: &Path) -> Self {
        Self {
            known: Collection::open(dir, "faces", MAX_KNOWN).0,
            ..Self::default()
        }
    }

    #[cfg(any(test, feature = "medir"))]
    pub fn in_memory() -> Self {
        Self {
            known: Collection::in_memory(MAX_KNOWN),
            ..Self::default()
        }
    }

    /// Al cerrar Fastube se espera al disco.
    pub fn flush(&self) {
        flush(&self.known);
    }

    pub fn get(&self, id: Option<&ChannelId>) -> Option<&Picture> {
        self.ready.peek(id?)
    }

    pub fn receive(&mut self, id: ChannelId, picture: Option<Picture>) {
        self.loading.remove(&id);
        match picture {
            Some(picture) => {
                self.ready.put(id, picture);
            }
            // Se queda con la inicial hasta volver a abrir Fastube.
            None => {
                self.known.remove(&id);
                self.failed.insert(id);
            }
        }
    }
}

/// Anota dónde está la foto de una suscripción, si ha cambiado.
pub fn remember(state: &mut State, id: &ChannelId, avatar: Option<String>) {
    let known = state.subscriptions.get(id);
    if avatar.is_some() && known.is_some_and(|known| known.avatar != avatar) {
        state.subscriptions.edit(id, |known| known.avatar = avatar);
    }
}

/// Dónde está la foto, si algo de lo que se tiene a mano lo dice.
pub fn address(state: &State, id: &ChannelId) -> Option<String> {
    let subscribed = state.subscriptions.get(id);
    if let Some(avatar) = subscribed.and_then(|s| s.avatar.clone()) {
        return Some(avatar);
    }
    let playing = state.playback.as_ref().map(|playback| &playback.video);
    let face = |video: &Video| {
        let same = video.channel_id.as_ref() == Some(id);
        same.then(|| video.channel_avatar.clone()).flatten()
    };
    let shown = playing.into_iter().chain(videos(state)).find_map(face);
    shown.or_else(|| Some(state.faces.known.get(id)?.avatar.clone()))
}

pub fn load(state: &mut State, id: ChannelId) -> Task<Message> {
    let faces = &mut state.faces;
    // `get` la marca además como usada hace poco.
    if faces.ready.get(&id).is_some()
        || faces.loading.contains_key(&id)
        || faces.failed.contains(&id)
    {
        return Task::none();
    }
    let Some(url) = address(state, &id) else {
        let wanted = &mut state.faces.wanted;
        wanted.retain(|other| *other != id);
        wanted.push(id);
        wanted.drain(..wanted.len().saturating_sub(MAX_WANTED));
        return gather(state);
    };
    let (task, handle) = Task::perform(thumbnails::load_face(url), {
        let id = id.clone();
        move |picture| Message::FaceLoaded(id, picture)
    })
    .abortable();
    state.faces.loading.insert(id, handle.abort_on_drop());
    task
}

/// Vuelve a intentarlo con las que faltaban, porque ha llegado algo nuevo.
pub fn load_wanted(state: &mut State) -> Task<Message> {
    let wanted = std::mem::take(&mut state.faces.wanted);
    Task::batch(wanted.into_iter().map(|id| load(state, id)))
}

/// Espera un momento por si aparecen más, y luego se preguntan todas juntas.
fn gather(state: &mut State) -> Task<Message> {
    if state.faces.asking.is_some() {
        return Task::none();
    }
    let (task, handle) = Task::future(async {
        tokio::time::sleep(GATHER).await;
        Message::AskFaces
    })
    .abortable();
    state.faces.asking = Some(handle.abort_on_drop());
    task
}

/// Pregunta a YouTube por los canales de los que no se sabe la foto.
pub fn ask(state: &mut State) -> Task<Message> {
    state.faces.asking = None;
    // Las novedades traen las de las suscripciones: no hay que pedirlas dos veces.
    let coming = state.news.task.is_some();
    let subscriptions = &state.subscriptions;
    let mut asked = Vec::new();
    // Lo último que ha aparecido es lo que se está viendo.
    for index in (0..state.faces.wanted.len()).rev() {
        let later = coming && subscriptions.contains(&state.faces.wanted[index]);
        if !later && asked.len() < TOGETHER {
            asked.push(Channel {
                id: state.faces.wanted.remove(index),
                name: String::new(),
            });
        }
    }
    if asked.is_empty() {
        return Task::none();
    }
    let (task, handle) = Task::perform(youtube::channels(asked), Message::FacesFound).abortable();
    state.faces.asking = Some(handle.abort_on_drop());
    task
}

pub fn found(state: &mut State, results: Vec<(ChannelId, Result<Page, Error>)>) -> Task<Message> {
    state.faces.asking = None;
    let mut tasks = Vec::new();
    for (channel, result) in results {
        match result.map(|page| page.avatar) {
            Ok(Some(avatar)) => {
                remember(state, &channel, Some(avatar.clone()));
                let id = channel.clone();
                state.faces.known.put(Known { channel, avatar });
                tasks.push(load(state, id));
            }
            Ok(None) | Err(Error::ChannelNotFound) => {
                state.faces.failed.insert(channel);
            }
            // Sin conexión, por ejemplo: se intentará cuando vuelva a verse.
            Err(_) => {}
        }
    }
    tasks.push(save(&state.faces.known));
    tasks.push(save(&state.subscriptions));
    if !state.faces.wanted.is_empty() {
        tasks.push(gather(state));
    }
    Task::batch(tasks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u32) -> ChannelId {
        ChannelId::try_from(format!("UC{n:022}")).unwrap()
    }

    fn page(avatar: Option<&str>) -> Page {
        Page {
            videos: Vec::new(),
            next: None,
            avatar: avatar.map(str::to_owned),
        }
    }

    #[test]
    fn pregunta_solo_por_las_que_no_sabe() {
        let mut state = State {
            faces: Faces::in_memory(),
            ..State::default()
        };
        for n in 0..100 {
            let _ = load(&mut state, id(n));
        }
        assert_eq!(state.faces.wanted.len(), MAX_WANTED);
        let _ = ask(&mut state);
        assert_eq!(state.faces.wanted.len(), MAX_WANTED - TOGETHER);
        assert!(!state.faces.wanted.contains(&id(99)), "lo último, primero");
        assert!(state.faces.asking.is_some());

        let results = vec![
            (id(99), Ok(page(Some("https://yt3.ggpht.com/a=s88-c")))),
            (id(98), Ok(page(None))),
            (id(97), Err(Error::Network)),
        ];
        let _ = found(&mut state, results);
        assert!(state.faces.loading.contains_key(&id(99)));
        assert!(address(&state, &id(99)).is_some(), "y se recuerda");
        let _ = load(&mut state, id(98));
        assert!(!state.faces.wanted.contains(&id(98)), "no tiene foto");
        let _ = load(&mut state, id(97));
        assert!(state.faces.wanted.contains(&id(97)), "se reintenta");

        // Si la dirección ya no vale, se olvida.
        state.faces.receive(id(99), None);
        assert!(address(&state, &id(99)).is_none());
    }
}

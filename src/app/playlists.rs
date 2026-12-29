//! Listas de reproducción: las de la cuenta y los mixes que hace YouTube.

use std::collections::{HashMap, HashSet};

use iced::{Task, task};

use super::account::Session;
use super::{
    List, Listing, Message, More, Results, Screen, Source, State, load, playback, show,
    without_repeated,
};
use crate::error::Error;
use crate::models::{Video, VideoId};
use crate::services::google::Listed;
use crate::services::youtube::{self, Page};
use crate::storage;

/// Mixes que se enseñan.
const MIXES: usize = 8;
/// Vídeos con los que se prueba: los que no son de música no tienen mix.
const SEEDS: usize = 14;
/// Lo más reciente de cada sitio de donde salen.
const RECENT: usize = 40;
/// Segundos durante los que no se vuelven a pedir.
const FRESH: u64 = 60 * 60;
const RETRY: u64 = 60;
/// Con menos vídeos por delante, se piden más de la lista.
const LOW: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListId {
    /// El que sale de este vídeo.
    Mix(VideoId),
    /// Una lista de la cuenta.
    Account(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playlist {
    pub id: ListId,
    pub title: String,
    pub details: String,
    /// El vídeo que pone la imagen.
    pub cover: Option<Video>,
}

impl Playlist {
    pub fn from_account(listed: Listed) -> Self {
        let cover = listed.cover.map(|(id, thumbnail)| Video {
            id,
            title: listed.title.clone(),
            channel_id: None,
            channel_name: None,
            channel_avatar: None,
            duration_s: None,
            published_text: None,
            views_text: None,
            thumbnail: Some(thumbnail),
        });
        Self {
            id: ListId::Account(listed.id),
            title: listed.title,
            details: match listed.total {
                1 => "1 vídeo".to_owned(),
                total => format!("{total} vídeos"),
            },
            cover,
        }
    }

    /// `None` si YouTube no ha hecho un mix de ese vídeo.
    fn from_mix(seed: &VideoId, videos: &[Video]) -> Option<Self> {
        const NAMES: usize = 3;
        let cover = videos.first()?;
        let mut names: Vec<&str> = Vec::new();
        for name in videos.iter().filter_map(|v| v.channel_name.as_deref()) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let more = if names.len() > NAMES { " y más" } else { "" };
        names.truncate(NAMES);
        let title = names.first().copied().unwrap_or(&cover.title);
        Some(Self {
            id: ListId::Mix(seed.clone()),
            title: format!("Mix: {title}"),
            details: format!("{}{more}", names.join(", ")),
            cover: Some(cover.clone()),
        })
    }

    pub fn is_mix(&self) -> bool {
        matches!(self.id, ListId::Mix(_))
    }
}

/// Mixes a partir de lo que se ve y lo que gusta.
#[derive(Default)]
pub struct Mixes {
    pages: HashMap<VideoId, Page>,
    lists: Vec<Playlist>,
    /// Momento a partir del cual se vuelven a pedir.
    until: u64,
    pub task: Option<task::Handle>,
}

impl Mixes {
    pub fn lists(&self) -> &[Playlist] {
        &self.lists
    }

    pub fn expire(&mut self) {
        self.until = 0;
    }

    /// Si no llega ninguno por un fallo, se conservan los que había.
    fn receive(&mut self, results: Vec<(VideoId, Result<Page, Error>)>, now: u64) {
        self.task = None;
        let failed = results.iter().all(|(_, result)| result.is_err());
        self.until = now + if failed { RETRY } else { FRESH };
        if failed {
            return;
        }
        self.pages.clear();
        self.lists.clear();
        for (seed, page) in results {
            let Ok(page) = page else { continue };
            if self.lists.len() < MIXES
                && let Some(list) = Playlist::from_mix(&seed, &page.videos)
            {
                self.lists.push(list);
                self.pages.insert(seed, page);
            }
        }
    }
}

/// Vídeos de los que sacar los mixes: por turnos de lo visto, lo que gusta y los
/// favoritos, y uno por canal para que sean distintos.
fn seeds(state: &State) -> Vec<VideoId> {
    let mut sources = [
        state.history.items().iter().map(|s| &s.video).collect(),
        state.account.likes.iter().collect::<Vec<_>>(),
        state.favorites.items().iter().map(|s| &s.video).collect(),
    ]
    .map(|videos| videos.into_iter().take(RECENT));
    let (mut found, mut seen) = (Vec::new(), HashSet::new());
    for _ in 0..RECENT {
        for video in sources.iter_mut().filter_map(Iterator::next) {
            let channel = video.channel_name.as_deref().unwrap_or(&video.title);
            if seen.insert(channel) && found.len() < SEEDS {
                found.push(video.id.clone());
            }
        }
    }
    found
}

/// Pide los mixes si hace rato que no se piden.
pub fn ask_mixes(state: &mut State) -> Task<Message> {
    if state.mixes.task.is_some() || storage::now() < state.mixes.until {
        return Task::none();
    }
    let seeds = seeds(state);
    if seeds.is_empty() {
        return Task::none();
    }
    let (task, handle) = Task::perform(youtube::mixes(seeds), Message::MixesDone).abortable();
    state.mixes.task = Some(handle.abort_on_drop());
    task
}

pub fn mixes_done(state: &mut State, results: Vec<(VideoId, Result<Page, Error>)>) {
    state.mixes.receive(results, storage::now());
}

/// Los vídeos que ponen imagen a las listas que se ven.
pub fn covers(state: &State) -> impl Iterator<Item = &Video> {
    let shown = matches!(state.screen, Screen::Home | Screen::Playlists);
    let lists = state.mixes.lists().iter().chain(&state.account.playlists);
    lists
        .filter(move |_| shown)
        .filter_map(|list| list.cover.as_ref())
}

/// Pide una página de la lista abierta: la primera, o la que diga `token`.
pub fn page(
    state: &State,
    token: Option<String>,
) -> Option<impl Future<Output = Result<Page, Error>> + Send + use<>> {
    let id = state.list.as_ref()?.id.clone();
    let session = match &state.account.session {
        Session::In(session) => Some(session.clone()),
        _ => None,
    };
    Some(async move {
        match (id, token) {
            (ListId::Mix(_), Some(token)) => youtube::mix_more(token).await,
            (ListId::Mix(seed), None) => youtube::mixes(vec![seed]).await.remove(0).1,
            (ListId::Account(id), token) => match session {
                Some(session) => session.page(id, token).await,
                None => Err(Error::SignedOut),
            },
        }
    })
}

pub fn open(state: &mut State, list: Playlist) -> Task<Message> {
    let same = state.list.as_ref().is_some_and(|open| open.id == list.id);
    let shown = show(state, Screen::List);
    if same && matches!(state.list_videos.results, Results::Loaded(_)) {
        return shown;
    }
    let ready = match &list.id {
        ListId::Mix(seed) => state.mixes.pages.get(seed).cloned(),
        ListId::Account(_) => None,
    };
    state.list = Some(list);
    let Some(page) = ready else {
        return Task::batch([shown, load(state, Source::List)]);
    };
    state.scroll.offset = 0.0;
    state.list_videos = Listing {
        results: Results::Loaded(List {
            videos: without_repeated(&[], page.videos),
            next: page.next,
            more: More::Idle,
        }),
        request: state.list_videos.request + 1,
        task: None,
    };
    shown
}

/// Empieza la lista abierta por el principio.
pub fn play_all(state: &mut State) -> Task<Message> {
    match &state.list_videos.results {
        Results::Loaded(List { videos, .. }) if !videos.is_empty() => {
            let first = videos[0].clone();
            playback::choose(state, first)
        }
        _ => Task::none(),
    }
}

/// La lista que se está viendo es la que está abierta.
fn is_open(state: &State) -> bool {
    let open = state.list.as_ref().map(|list| &list.id);
    state.following.is_some() && state.following.as_ref() == open
}

/// Si quedan pocos vídeos de la lista que se está viendo, pide más.
pub fn keep_going(state: &mut State) -> Task<Message> {
    if !is_open(state) || state.related.len() >= LOW {
        return Task::none();
    }
    super::load_more(state, Source::List)
}

/// Añade a lo que viene después los vídeos que acaban de llegar.
pub fn add_following(state: &mut State, new: &[Video]) {
    if is_open(state) {
        state.related.extend_from_slice(new);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Saved;
    use crate::storage::Collection;

    fn video(id: &str, channel: &str) -> Video {
        let json = format!(r#"{{"id":"{id:a>11}","title":"t","channel_name":"{channel}"}}"#);
        serde_json::from_str(&json).unwrap()
    }

    fn page(videos: Vec<Video>) -> Page {
        Page {
            videos,
            next: Some("sigue".into()),
            avatar: None,
        }
    }

    #[test]
    fn elige_un_video_por_canal_y_por_turnos() {
        let mut state = State {
            history: Collection::in_memory(10),
            favorites: Collection::in_memory(10),
            ..State::default()
        };
        for (id, channel) in [("3", "C"), ("2", "A"), ("1", "A")] {
            state.history.put(Saved::new(&video(id, channel), 1));
        }
        state.favorites.put(Saved::new(&video("4", "D"), 1));
        state.account.likes = vec![video("5", "A"), video("6", "B")];
        let ids: Vec<String> = seeds(&state).into_iter().map(String::from).collect();
        let short: Vec<_> = ids.iter().map(|id| id.trim_start_matches('a')).collect();
        assert_eq!(short, ["1", "4", "6", "3"]);
    }

    #[test]
    fn muestra_solo_los_que_tienen_mix() {
        let seed = |id| video(id, "x").id;
        let mix = vec![
            video("1", "ROMA"),
            video("2", "ROMA"),
            video("3", "Jamie"),
            video("4", "Teto"),
            video("5", "Otro"),
        ];
        let mut mixes = Mixes::default();
        let results = vec![
            (seed("9"), Ok(page(Vec::new()))),
            (seed("1"), Ok(page(mix))),
            (seed("8"), Err(Error::Network)),
        ];
        mixes.receive(results, 0);
        let [list] = mixes.lists() else {
            panic!("solo hay un mix");
        };
        assert_eq!(list.title, "Mix: ROMA");
        assert_eq!(list.details, "ROMA, Jamie, Teto y más");
        assert_eq!(mixes.until, FRESH);

        mixes.receive(vec![(seed("1"), Err(Error::Network))], 0);
        assert_eq!((mixes.lists().len(), mixes.until), (1, RETRY));
    }

    #[test]
    fn la_lista_sigue_sola_y_pide_mas() {
        let mut state = State::default();
        let videos: Vec<Video> = ["1", "2", "3"].map(|id| video(id, "x")).into();
        let list = Playlist::from_mix(&videos[0].id, &videos).unwrap();
        state
            .mixes
            .receive(vec![(videos[0].id.clone(), Ok(page(videos.clone())))], 0);
        let _ = open(&mut state, list);
        assert_eq!(state.screen, Screen::List);
        let _mpv = play_all(&mut state);
        assert_eq!(state.next_video(), Some(&videos[1]), "sin «Seguir solo»");
        let Results::Loaded(open) = &state.list_videos.results else {
            panic!("ya se tenía");
        };
        assert!(matches!(open.more, More::Loading), "quedan pocos");

        let request = state.list_videos.request;
        let more = page(vec![video("3", "x"), video("4", "x")]);
        let done = Message::MoreDone(Source::List, request, Ok(more));
        let _ = crate::app::update(&mut state, done);
        let related: Vec<_> = state.related.iter().map(|v| v.id.clone()).collect();
        assert_eq!(related, ["2", "3", "4"].map(|id| video(id, "x").id));

        let _ = crate::app::update(&mut state, Message::ToggleAutoplay(false));
        assert_eq!(state.next_video(), None, "se puede parar");
    }
}

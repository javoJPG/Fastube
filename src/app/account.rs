//! La cuenta de Google: entrar, salir y traer lo que hay en ella.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::{fs, io};

use iced::{Task, task, window};
use serde::{Deserialize, Serialize};

use super::playlists::{Playlist, ask_mixes};
use super::{Message, State, ask_news, faces, flush, save, toast};
use crate::error::Error;
use crate::models::{ChannelId, Subscription, Video};
use crate::services::google::{self, App, Keys, Library, Server};
use crate::services::native;
use crate::storage::{self, Collection, Entry, write_atomic};

/// Segundos durante los que no se vuelve a preguntar al abrir Listas.
const FRESH: u64 = 15 * 60;
const CONSOLE: &str = "https://console.cloud.google.com/apis/library/youtube.googleapis.com";

#[derive(Default)]
pub struct Account {
    /// Lo escrito en Ajustes.
    pub app: App,
    pub session: Session,
    pub problem: Option<Error>,
    pub playlists: Vec<Playlist>,
    /// Los últimos «me gusta».
    pub likes: Vec<Video>,
    pub synced_at: Option<u64>,
    pub syncing: Option<task::Handle>,
    known: Collection<Known>,
    /// Dónde se guarda el permiso, cifrado.
    path: Option<PathBuf>,
}

#[derive(Default)]
pub enum Session {
    #[default]
    Out,
    /// Se está entrando en el navegador; al quitarlo de aquí se deja de esperar.
    Entering(#[allow(dead_code, reason = "cancela la espera al descartarse")] task::Handle),
    In(google::Account),
}

/// Canales a los que la cuenta estaba suscrita la última vez. Sirve para saber
/// qué ha cambiado en YouTube sin deshacer lo que se haya cambiado en Fastube.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Known {
    channels: Vec<ChannelId>,
}

impl Entry for Known {
    type Id = ();

    fn id(&self) -> &() {
        &()
    }
}

#[derive(Debug, Clone)]
pub enum Event {
    IdWritten(String),
    SecretWritten(String),
    OpenConsole,
    SignIn,
    Cancelled,
    SignedIn(Result<Keys, Error>),
    SignOut,
    Sync,
    Synced(Result<Library, Error>),
}

impl Account {
    pub fn open(dir: &Path) -> (Self, Option<String>) {
        let (known, notice) = Collection::open(dir, "account", 1);
        let path = dir.join("google.bin");
        let mut account = Self {
            known,
            ..Self::default()
        };
        match read(&path) {
            Ok(Some(keys)) => {
                account.app.id.clone_from(&keys.app.id);
                account.session = Session::In(google::Account::new(Server::default(), keys));
            }
            Ok(None) => {}
            Err(error) => account.problem = Some(error),
        }
        account.path = Some(path);
        (account, notice)
    }

    /// Nada que guardar en disco, para las pruebas.
    #[cfg(any(test, feature = "medir"))]
    pub fn in_memory() -> Self {
        Self {
            known: Collection::in_memory(1),
            ..Self::default()
        }
    }

    pub fn is_in(&self) -> bool {
        matches!(self.session, Session::In(_))
    }

    /// Al cerrar Fastube se espera al disco.
    pub fn flush(&self) {
        flush(&self.known);
    }

    /// Deja de usar la cuenta. El ID y el secreto se quedan escritos, para entrar
    /// de nuevo sin buscarlos.
    fn leave(&mut self) {
        if let Session::In(session) = std::mem::take(&mut self.session) {
            self.app = session.app().clone();
        }
        self.syncing = None;
        self.playlists.clear();
        self.likes.clear();
        self.synced_at = None;
    }

    /// Olvida el permiso y lo que se trajo. Las suscripciones se quedan.
    fn forget(&mut self) -> Task<Message> {
        self.leave();
        self.known.clear();
        let path = self.path.clone();
        let removed = blocking(move || match path.map(fs::remove_file) {
            Some(Err(e)) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        });
        Task::batch([removed, save(&self.known)])
    }
}

fn read(path: &Path) -> Result<Option<Keys>, Error> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    // En otro equipo o con otro usuario de Windows no se puede descifrar.
    let keys = native::unprotect(&bytes).and_then(|json| serde_json::from_slice(&json).ok());
    keys.map(Some).ok_or(Error::SignedOut)
}

fn write(path: &Path, keys: &Keys) -> io::Result<()> {
    let json = serde_json::to_vec(keys)?;
    let secret = native::protect(&json).ok_or_else(|| io::Error::other("Windows no lo cifra"))?;
    write_atomic(path, &secret)
}

fn blocking(work: impl FnOnce() -> io::Result<()> + Send + 'static) -> Task<Message> {
    Task::future(async {
        let result = tokio::task::spawn_blocking(work).await;
        let result = result.unwrap_or_else(|e| Err(io::Error::other(e)));
        Message::Saved(result.map_err(|e| format!("No se pudo guardar la cuenta: {e}")))
    })
}

pub(super) fn update(state: &mut State, event: Event) -> Task<Message> {
    let account = &mut state.account;
    match event {
        Event::IdWritten(id) => {
            account.app.id = id;
            account.problem = None;
            Task::none()
        }
        Event::SecretWritten(secret) => {
            account.app.secret = secret;
            account.problem = None;
            Task::none()
        }
        Event::OpenConsole => {
            native::open_in_browser(CONSOLE);
            Task::none()
        }
        Event::SignIn => {
            account.problem = None;
            let app = App {
                id: account.app.id.trim().to_owned(),
                secret: account.app.secret.trim().to_owned(),
            };
            let entering = google::sign_in(Server::default(), app, native::open_in_browser);
            let (task, handle) =
                Task::perform(entering, |result| Message::Account(Event::SignedIn(result)))
                    .abortable();
            account.session = Session::Entering(handle.abort_on_drop());
            task
        }
        Event::Cancelled => {
            account.session = Session::Out;
            Task::none()
        }
        Event::SignedIn(Err(error)) => {
            account.session = Session::Out;
            account.problem = Some(error);
            focus(state)
        }
        Event::SignedIn(Ok(keys)) => {
            account.app.secret.clear();
            let session = google::Account::new(Server::default(), keys.clone());
            account.session = Session::In(session);
            let saved = match account.path.clone() {
                Some(path) => blocking(move || write(&path, &keys)),
                None => Task::none(),
            };
            let notice = toast(state, "Sesión iniciada");
            Task::batch([saved, notice, focus(state), sync(state)])
        }
        Event::SignOut => {
            let revoked = match &account.session {
                Session::In(session) => Task::future(session.clone().revoke()).discard(),
                _ => Task::none(),
            };
            account.problem = None;
            Task::batch([revoked, account.forget()])
        }
        Event::Sync => sync(state),
        Event::Synced(Ok(library)) => receive(state, library),
        Event::Synced(Err(error)) => {
            account.syncing = None;
            if error == Error::SignedOut {
                // El permiso caducado sigue en el disco: con él se recuerdan el ID
                // y el secreto, también después de cerrar Fastube.
                account.leave();
            }
            account.problem = Some(error);
            Task::none()
        }
    }
}

/// El navegador se ha quedado delante.
fn focus(state: &State) -> Task<Message> {
    state.window.map_or_else(Task::none, window::gain_focus)
}

pub(super) fn sync(state: &mut State) -> Task<Message> {
    let account = &mut state.account;
    let Session::In(session) = &account.session else {
        return Task::none();
    };
    if account.syncing.is_some() {
        return Task::none();
    }
    account.problem = None;
    let (task, handle) = Task::perform(session.clone().library(), |result| {
        Message::Account(Event::Synced(result))
    })
    .abortable();
    account.syncing = Some(handle.abort_on_drop());
    task
}

/// Pregunta de nuevo si hace rato que no se pregunta.
pub(super) fn refresh(state: &mut State) -> Task<Message> {
    let now = storage::now();
    let recent = |at: u64| now.saturating_sub(at) < FRESH;
    if state.account.synced_at.is_some_and(recent) {
        return Task::none();
    }
    sync(state)
}

fn receive(state: &mut State, library: Library) -> Task<Message> {
    let account = &mut state.account;
    account.syncing = None;
    account.synced_at = Some(storage::now());
    account.playlists = library
        .playlists
        .into_iter()
        .map(Playlist::from_account)
        .collect();
    let new_likes = account.likes.first() != library.likes.first();
    account.likes = library.likes;
    if new_likes {
        // Los «me gusta» también sirven para elegir los mixes.
        state.mixes.expire();
    }
    let subscribed = match library.subscriptions {
        Some(subscriptions) => follow(state, subscriptions),
        None => Task::none(),
    };
    Task::batch([subscribed, ask_mixes(state)])
}

/// Aplica lo que ha cambiado en YouTube desde la última vez.
fn follow(state: &mut State, theirs: Vec<Subscription>) -> Task<Message> {
    let known: HashSet<ChannelId> = state
        .account
        .known
        .items()
        .iter()
        .flat_map(|known| known.channels.iter().cloned())
        .collect();
    let ids: Vec<ChannelId> = theirs.iter().map(|s| s.channel.id.clone()).collect();
    let current: HashSet<&ChannelId> = ids.iter().collect();
    for gone in known.iter().filter(|id| !current.contains(id)) {
        state.subscriptions.remove(gone);
    }
    // Vienen por orden alfabético, y lo último que se añade queda el primero.
    for subscription in theirs.into_iter().rev() {
        let id = &subscription.channel.id;
        if state.subscriptions.contains(id) {
            faces::remember(state, id, subscription.avatar.clone());
        } else if !known.contains(id) {
            state.subscriptions.put(subscription);
        }
    }
    state.account.known.put(Known { channels: ids });
    state.news.merge(state.subscriptions.items());
    Task::batch([
        save(&state.subscriptions),
        save(&state.account.known),
        faces::load_wanted(state),
        ask_news(state),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::MAX_SUBSCRIPTIONS;
    use crate::models::Channel;

    fn channel(n: u32) -> Subscription {
        let id = ChannelId::try_from(format!("UC{n:022}")).unwrap();
        let name = format!("Canal {n}");
        Subscription {
            channel: Channel { id, name },
            at: 1,
            avatar: None,
        }
    }

    fn state() -> State {
        State {
            subscriptions: Collection::in_memory(MAX_SUBSCRIPTIONS),
            account: Account::in_memory(),
            ..State::default()
        }
    }

    fn synced(state: &mut State, channels: &[u32]) {
        let library = Library {
            subscriptions: Some(channels.iter().copied().map(channel).collect()),
            playlists: Vec::new(),
            likes: Vec::new(),
        };
        let _ = update(state, Event::Synced(Ok(library)));
    }

    fn names(state: &State) -> Vec<&str> {
        let items = state.subscriptions.items().iter();
        items.map(|s| s.channel.name.as_str()).collect()
    }

    #[test]
    fn respeta_lo_que_se_cambia_en_cada_sitio() {
        let mut state = state();
        state.subscriptions.put(channel(9));
        synced(&mut state, &[1, 2, 3]);
        assert_eq!(names(&state), ["Canal 1", "Canal 2", "Canal 3", "Canal 9"]);

        // Se deja el 1 en Fastube, y el 2 y a favor del 4 en YouTube.
        state.subscriptions.remove(&channel(1).channel.id);
        synced(&mut state, &[1, 3, 4]);
        assert_eq!(names(&state), ["Canal 4", "Canal 3", "Canal 9"]);
    }

    #[test]
    fn una_cuenta_sin_youtube_no_quita_nada() {
        let mut state = state();
        synced(&mut state, &[1]);
        let library = Library {
            subscriptions: None,
            playlists: Vec::new(),
            likes: Vec::new(),
        };
        let _ = update(&mut state, Event::Synced(Ok(library)));
        assert_eq!(names(&state), ["Canal 1"]);
        let _ = update(&mut state, Event::SignOut);
        assert_eq!(names(&state), ["Canal 1"], "al salir se conservan");
    }

    #[test]
    fn si_caduca_el_permiso_no_hay_que_buscar_los_datos() {
        let mut state = state();
        let json = r#"{"app":{"id":"mi-id","secret":"GOCSPX"},"refresh":"1//0"}"#;
        let session = google::Account::new(Server::default(), serde_json::from_str(json).unwrap());
        state.account.session = Session::In(session);
        synced(&mut state, &[1]);
        let _ = update(&mut state, Event::Synced(Err(Error::Network)));
        assert!(state.account.is_in(), "sin red se conserva la sesión");
        let _ = update(&mut state, Event::Synced(Err(Error::SignedOut)));
        assert!(!state.account.is_in() && state.account.app.secret == "GOCSPX");
        // Al volver a entrar, lo que se dejó en Fastube sigue dejado.
        state.subscriptions.remove(&channel(1).channel.id);
        synced(&mut state, &[1]);
        assert!(names(&state).is_empty());
    }

    #[test]
    fn el_permiso_se_guarda_cifrado() {
        let dir = std::env::temp_dir().join(format!("fastube-cuenta-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("google.bin");
        let json = r#"{"app":{"id":"mi-id","secret":"GOCSPX"},"refresh":"1//0"}"#;
        let keys: Keys = serde_json::from_str(json).unwrap();
        write(&path, &keys).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("GOCSPX"));

        let (account, _) = Account::open(&dir);
        assert!(account.is_in() && account.app.id == "mi-id" && account.app.secret.is_empty());

        fs::write(&path, "de otro equipo").unwrap();
        let (account, _) = Account::open(&dir);
        assert!(!account.is_in() && account.problem == Some(Error::SignedOut));
        fs::remove_dir_all(&dir).unwrap();
    }
}

use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use iced::keyboard::key::Named;
use iced::keyboard::{self, Key, Modifiers};
use iced::widget::image::Handle as Picture;
use iced::widget::operation;
use iced::widget::scrollable::AbsoluteOffset;
use iced::{
    Event, Rectangle, Size, Subscription as Listen, Task, Theme, clipboard, event, mouse, task,
    window,
};
use lru::LruCache;

use crate::error::{Error, Tool};
use crate::models::{
    Channel, ChannelId, Config, Saved, Session, Subscription, Video, VideoId, linked_video,
};
use crate::services::native::{self, Host};
use crate::services::player::{Command, Quality};
use crate::services::resolver::Resolver;
use crate::services::youtube::Page;
use crate::services::{player, thumbnails, tools, youtube};
use crate::storage::{self, Collection, Entry};
use crate::ui::settings::Program;
use crate::ui::theme::{self, Accent, Cards, Look, ZOOMS};
use crate::ui::video_grid::LIST;
use account::Account;
use faces::Faces;
use news::News;
pub use playback::{Playback, PlaybackState};
use playback::{Player, VideoWindow, prepare_next, prepare_player};
pub use playlists::Playlist;
use playlists::{ListId, Mixes, ask_mixes};
use recommended::Recommended;

pub mod account;
mod faces;
#[cfg(feature = "medir")]
pub mod medir;
mod news;
mod playback;
mod playlists;
mod recommended;
mod view;

/// Píxeles RGBA; los genera `assets/icon.ps1`.
const ICON: &[u8] = include_bytes!("../assets/icon.rgba");
const ICON_SIDE: u32 = 64;
const MIN_SIZE: Size = Size::new(720.0, 480.0);
const SEARCH_INPUT: &str = "search";
/// Miniaturas en memoria; el resto se vuelve a leer del disco.
const MAX_THUMBNAILS: NonZeroUsize = NonZeroUsize::new(100).unwrap();
const SUGGEST_DELAY: Duration = Duration::from_millis(300);
/// Tiempo sin moverse para dar por terminado el desplazamiento.
const SCROLL_END: Duration = Duration::from_millis(150);
const SUGGEST_MIN_CHARS: usize = 2;
const MAX_SUGGESTIONS: usize = 8;
const MAX_HISTORY: usize = 5_000;
const MAX_FAVORITES: usize = 5_000;
const MAX_SUBSCRIPTIONS: usize = 1_000;
const MAX_SEARCHES: usize = 8;
/// Vídeos de cada apartado de Inicio.
const HOME_VIDEOS: usize = 12;
/// Pantallas a las que se puede volver.
const MAX_TRAIL: usize = 20;
const TOAST_TIME: Duration = Duration::from_millis(2500);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Screen {
    #[default]
    Home,
    Search,
    News,
    Favorites,
    History,
    /// Las listas de la cuenta y los mixes.
    Playlists,
    Styles,
    Settings,
    /// Los vídeos de un canal; se llega desde una tarjeta o una suscripción.
    Channel,
    /// Los vídeos de una lista o de un mix.
    List,
    /// El vídeo en grande.
    Watch,
}

impl Screen {
    pub fn name(self) -> &'static str {
        match self {
            Self::Home => "Inicio",
            Self::Search => "Resultados",
            Self::News => "Novedades",
            Self::Favorites => "Favoritos",
            Self::History => "Historial",
            Self::Styles => "Estilos",
            Self::Settings => "Ajustes",
            Self::Playlists => "Listas",
            Self::Channel => "Canal",
            Self::List => "Lista",
            Self::Watch => "Vídeo",
        }
    }
}

#[derive(Default)]
struct State {
    window: Option<window::Id>,
    screen: Screen,
    /// Por dónde se ha pasado, para volver atrás.
    trail: Vec<Screen>,
    history: Collection<Saved>,
    /// Parte vista de cada vídeo del historial.
    progress: HashMap<VideoId, f32>,
    favorites: Collection<Saved>,
    subscriptions: Collection<Subscription>,
    config: Config,
    /// Donde se guarda `config`.
    config_file: Collection<Config>,
    /// La cola, las búsquedas y la ventana.
    session: Session,
    session_file: Collection<Session>,
    theme: Paint,
    /// En el orden de [`Tool::ALL`].
    programs: [Program; 3],
    /// Se ha pedido borrar el historial y falta confirmarlo.
    confirm_clear: bool,
    /// Problemas al leer o guardar los datos.
    notices: Vec<String>,
    /// Aviso breve, y su temporizador.
    toast: Option<(String, task::Handle)>,
    query: String,
    /// Último texto buscado, para reintentar aunque se haya editado el campo.
    submitted: String,
    /// Vídeo del enlace que se ha buscado, para abrirlo en cuanto llegue.
    linked: Option<VideoId>,
    search: Listing,
    channel: Option<Channel>,
    channel_videos: Listing,
    /// La lista abierta.
    list: Option<Playlist>,
    list_videos: Listing,
    mixes: Mixes,
    /// Lista de donde se eligió el vídeo: se sigue hasta el final.
    following: Option<ListId>,
    account: Account,
    faces: Faces,
    news: News,
    recommended: Recommended,
    suggestions: Vec<String>,
    suggest_task: Option<task::Handle>,
    thumbnails: Thumbnails,
    scroll: Scroll,
    resolver: Resolver,
    /// `mpv` abierto; al quitarlo de aquí se cierra.
    player: Option<Player>,
    /// Número del último `mpv`, para ignorar los avisos de los anteriores.
    player_id: u64,
    playback: Option<Playback>,
    video: VideoWindow,
    fullscreen: bool,
    minimized: bool,
    /// Último clic sobre el vídeo.
    clicked: Option<Instant>,
    /// Número del último vídeo pedido a `mpv`.
    load_id: u64,
    /// Velocidad, en tanto por ciento.
    speed: Speed,
    /// Los que siguen al vídeo en la lista de donde se eligió.
    related: Vec<Video>,
    /// Calidad, velocidad y subtítulos a la vista.
    show_options: bool,
}

/// El tema ya calculado.
struct Paint(Theme);

impl Default for Paint {
    fn default() -> Self {
        Self(theme::Style::default().theme())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Speed(u16);

impl Default for Speed {
    fn default() -> Self {
        Self(100)
    }
}

/// De dónde sale una lista de vídeos que se pide por páginas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Search,
    Channel,
    List,
}

#[derive(Default)]
struct Listing {
    results: Results,
    /// Número de la última consulta; las respuestas con otro número se ignoran.
    request: u64,
    /// Al sustituirla se cancela la tarea y se cierra su proceso.
    task: Option<task::Handle>,
}

impl State {
    fn listing(&mut self, source: Source) -> &mut Listing {
        match source {
            Source::Search => &mut self.search,
            Source::Channel => &mut self.channel_videos,
            Source::List => &mut self.list_videos,
        }
    }
}

#[derive(Default)]
enum Results {
    #[default]
    Idle,
    Loading,
    Loaded(List),
    Failed(Error),
}

struct List {
    videos: Vec<Video>,
    next: Option<String>,
    more: More,
}

/// Estado de «Cargar más».
enum More {
    Idle,
    Loading,
    Failed(Error),
}

struct Thumbnails {
    ready: LruCache<VideoId, Picture>,
    /// Descargas en curso; quitarlas de aquí las cancela.
    loading: HashMap<VideoId, task::Handle>,
}

impl Default for Thumbnails {
    fn default() -> Self {
        Self {
            ready: LruCache::new(MAX_THUMBNAILS),
            loading: HashMap::new(),
        }
    }
}

#[derive(Default)]
struct Scroll {
    offset: f32,
    /// Posición en la que se dejó cada pantalla.
    saved: HashMap<Screen, f32>,
    /// Alterna para repintar de una vez; ver [`theme::page`].
    repaint: bool,
    /// Presente mientras dura el movimiento.
    moving: Option<task::Handle>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Show(Screen),
    QueryChanged(String),
    Search,
    Retry(Source),
    PageDone(Source, u64, Result<Page, Error>),
    LoadMore(Source),
    MoreDone(Source, u64, Result<Page, Error>),
    OpenChannel(Channel),
    OpenList(Playlist),
    PlayAll,
    /// Cada vídeo, y el mix que sale de él.
    MixesDone(Vec<(VideoId, Result<Page, Error>)>),
    Account(account::Event),
    #[cfg(feature = "medir")]
    DemoLists(Vec<Playlist>),
    /// Se ve el hueco de la foto de un canal.
    FaceShown(ChannelId),
    FaceLoaded(ChannelId, Option<Picture>),
    /// Pregunta por las fotos que no se sabe dónde están.
    AskFaces,
    FacesFound(Vec<(ChannelId, Result<Page, Error>)>),
    ToggleSubscription(Channel),
    /// Reintenta los canales que fallaron y, si es `true`, actualiza todos.
    RefreshNews(bool),
    NewsDone(u64, Vec<(ChannelId, Result<Page, Error>)>),
    /// Cada búsqueda, y lo que ha encontrado.
    RecommendedDone(Vec<(String, Result<Page, Error>)>),
    /// Texto para el que se pidieron, y las sugerencias.
    Suggested(String, Vec<String>),
    SuggestionChosen(String),
    SuggestionsDismissed,
    /// Posición, y los vídeos que quedan a la vista.
    Scrolled(f32, Range<usize>),
    ScrollStopped,
    CardShown(VideoId),
    CardHidden(VideoId),
    ThumbnailLoaded(VideoId, Option<Picture>),
    ToggleFavorite(Video),
    RemoveFromHistory(VideoId),
    AskClearHistory(bool),
    ClearHistory,
    Saved(Result<(), String>),
    NoticeClosed,
    CloseRequested,
    WindowOpened(window::Id),
    HostReady(Option<Host>),
    WindowResized(Size),
    /// El tamaño de la ventana, y si está maximizada.
    WindowMeasured(Size, bool),
    /// Se ha pulsado en la interfaz, no en el vídeo.
    Pressed,
    /// Hueco que la interfaz deja para el vídeo.
    VideoPlaced(Rectangle),
    VideoMoved,
    /// Se ha pulsado en el vídeo.
    VideoPressed,
    Play(Video),
    /// Pasa al siguiente de la cola.
    PlayNext,
    ClosePlayer,
    Player(u64, player::Event),
    TogglePause,
    /// Se está arrastrando la barra de progreso.
    Seeking(u32),
    SeekReleased,
    SeekBy(i32),
    VolumeChosen(u8),
    VolumeBy(i8),
    ToggleMute,
    ToggleFullscreen,
    ShowOptions(bool),
    QualityChosen(Quality),
    SpeedChosen(u16),
    SubtitlesChosen(Option<i64>),
    ToggleSubtitles,
    ToggleQueued(Video),
    ClearQueue,
    ToggleAutoplay(bool),
    CopyLink(VideoId),
    OpenInBrowser(VideoId),
    ToastDone,
    Back,
    Escape,
    FocusSearch,
    RepeatSearch(String),
    ClearSearches,
    LookChosen(Look),
    AccentChosen(Option<Accent>),
    CardsChosen(Cards),
    ZoomChosen(u16),
    ZoomBy(i8),
    ToggleGlow(bool),
    /// Qué programas se han encontrado, en el orden de [`Tool::ALL`].
    ProgramsFound(Vec<Result<PathBuf, Error>>),
    PathWritten(Tool, String),
    PathSubmitted(Tool),
    /// Vuelve a buscar el programa por su cuenta.
    PathCleared(Tool),
    PathChecked(Tool, Result<Option<PathBuf>, String>),
    CopyInstallCommand(Tool),
}

pub fn run() -> iced::Result {
    application(storage::data_dir()).run()
}

/// `data` es la carpeta de los datos del usuario; sin ella no se guarda nada.
fn application(
    data: Option<PathBuf>,
) -> iced::Application<impl iced::Program<State = State, Message = Message>> {
    // El tamaño de la ventana hace falta antes de abrirla; los problemas de los
    // archivos los cuenta `boot`.
    let session = data
        .as_deref()
        .and_then(|dir| {
            open_one::<Session>(dir, "session")
                .0
                .items()
                .first()
                .cloned()
        })
        .unwrap_or_default();
    let zoom = data
        .as_deref()
        .and_then(|dir| open_one::<Config>(dir, "config").0.items().first().cloned())
        .unwrap_or_default()
        .style
        .zoom();
    let (width, height) = session.size.unwrap_or((1240.0, 780.0));
    // `iced` lo multiplica por el aumento de la interfaz.
    let (width, height) = (width / zoom, height / zoom);
    iced::application(move || boot(data.as_deref()), update, view::view)
        .title(|state: &State| match &state.playback {
            Some(playback) => format!("{} - Fastube", playback.video.title),
            None => "Fastube".to_owned(),
        })
        .theme(|state: &State| state.theme.0.clone())
        .style(|state, theme| theme::page(theme, state.scroll.repaint))
        .scale_factor(|state| state.config.style.zoom())
        .subscription(subscription)
        .default_font(theme::TEXT)
        .window(window::Settings {
            size: Size::new(
                width.clamp(MIN_SIZE.width, 8000.0),
                height.clamp(MIN_SIZE.height, 8000.0),
            ),
            min_size: Some(MIN_SIZE),
            maximized: session.maximized,
            icon: window::icon::from_rgba(ICON.to_vec(), ICON_SIDE, ICON_SIDE).ok(),
            ..window::Settings::default()
        })
        // Antes de salir se guarda lo que falte.
        .exit_on_close_request(false)
}

/// Un archivo con un único elemento.
fn open_one<T: Entry>(dir: &Path, name: &str) -> (Collection<T>, Option<String>) {
    Collection::open(dir, name, 1)
}

fn boot(data: Option<&Path>) -> (State, Task<Message>) {
    let mut state = match data {
        Some(dir) => {
            let (history, history_notice) = Collection::open(dir, "history", MAX_HISTORY);
            let (favorites, favorites_notice) = Collection::open(dir, "favorites", MAX_FAVORITES);
            let (subscriptions, subscriptions_notice) =
                Collection::open(dir, "subscriptions", MAX_SUBSCRIPTIONS);
            let (account, account_notice) = Account::open(dir);
            let (config_file, config_notice) = open_one::<Config>(dir, "config");
            let (session_file, session_notice) = open_one::<Session>(dir, "session");
            let config = config_file.items().first().cloned().unwrap_or_default();
            tools::use_paths(config.programs.clone());
            State {
                theme: Paint(config.style.theme()),
                config,
                config_file,
                session: session_file.items().first().cloned().unwrap_or_default(),
                session_file,
                history,
                favorites,
                subscriptions,
                account,
                faces: Faces::open(dir),
                notices: [
                    config_notice,
                    session_notice,
                    history_notice,
                    favorites_notice,
                    subscriptions_notice,
                    account_notice,
                ]
                .into_iter()
                .flatten()
                .collect(),
                ..State::default()
            }
        }
        None => State {
            notices: vec!["No se encuentra tu carpeta de datos: no se guardará nada.".to_owned()],
            ..State::default()
        },
    };
    state.update_progress();
    let tasks = Task::batch([
        operation::focus(SEARCH_INPUT),
        window::latest().and_then(|id| Task::done(Message::WindowOpened(id))),
        prepare_player(&state),
        refresh_news(&mut state),
        ask_recommended(&mut state),
        account::sync(&mut state),
        ask_mixes(&mut state),
        Task::future(thumbnails::prune()).discard(),
    ]);
    (state, tasks)
}

fn subscription(state: &State) -> Listen<Message> {
    let mut all = vec![
        window::close_requests().map(|_| Message::CloseRequested),
        window::open_events().map(Message::WindowOpened),
        event::listen_with(on_event),
    ];
    if state.video.visible {
        all.push(event::listen_with(on_press));
    }
    Listen::batch(all)
}

/// Los clics en el vídeo no pasan por aquí: los recibe `mpv`.
fn on_press(event: Event, _status: event::Status, _window: window::Id) -> Option<Message> {
    matches!(event, Event::Mouse(mouse::Event::ButtonPressed(_))).then_some(Message::Pressed)
}

fn on_event(event: Event, status: event::Status, _window: window::Id) -> Option<Message> {
    match event {
        Event::Window(window::Event::Resized(size)) => Some(Message::WindowResized(size)),
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Back)) => Some(Message::Back),
        Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => {
            let writing = status == event::Status::Captured;
            shortcut(key.as_ref(), modifiers, writing)
        }
        _ => None,
    }
}

/// Atajos de teclado. `writing` es que la tecla ya la ha usado un campo de texto.
fn shortcut(key: Key<&str>, modifiers: Modifiers, writing: bool) -> Option<Message> {
    if key == Key::Named(Named::Escape) {
        return Some(Message::Escape);
    }
    if modifiers.command() {
        return Some(match key {
            Key::Character("k" | "f" | "l") => Message::FocusSearch,
            Key::Character("+" | "=") => Message::ZoomBy(1),
            Key::Character("-") => Message::ZoomBy(-1),
            Key::Character("0") => Message::ZoomChosen(100),
            Key::Character("1") => Message::Show(Screen::Home),
            Key::Character("2") => Message::Show(Screen::News),
            Key::Character("3") => Message::Show(Screen::Favorites),
            Key::Character("4") => Message::Show(Screen::History),
            Key::Character("5") => Message::Show(Screen::Playlists),
            _ => return None,
        });
    }
    if modifiers.alt() {
        return (key == Key::Named(Named::ArrowLeft)).then_some(Message::Back);
    }
    if writing {
        return None;
    }
    Some(match key {
        Key::Named(Named::Space) | Key::Character("k") => Message::TogglePause,
        Key::Named(Named::ArrowLeft) => Message::SeekBy(-5),
        Key::Named(Named::ArrowRight) => Message::SeekBy(5),
        Key::Character("j") => Message::SeekBy(-10),
        Key::Character("l") => Message::SeekBy(10),
        Key::Named(Named::ArrowUp) => Message::VolumeBy(5),
        Key::Named(Named::ArrowDown) => Message::VolumeBy(-5),
        Key::Character("m") => Message::ToggleMute,
        Key::Character("f") => Message::ToggleFullscreen,
        Key::Character("n") => Message::PlayNext,
        Key::Character("c") => Message::ToggleSubtitles,
        Key::Character("/") => Message::FocusSearch,
        _ => return None,
    })
}

fn update(state: &mut State, message: Message) -> Task<Message> {
    let task = handle(state, message);
    Task::batch([task, playback::follow_video(state)])
}

fn handle(state: &mut State, message: Message) -> Task<Message> {
    match message {
        Message::Show(screen) => show(state, screen),
        Message::ToggleFavorite(video) => {
            if state.favorites.contains(&video.id) {
                state.favorites.remove(&video.id);
            } else {
                state.favorites.put(Saved::new(&video, storage::now()));
            }
            save(&state.favorites)
        }
        Message::RemoveFromHistory(id) => {
            state.history.remove(&id);
            state.update_progress();
            save(&state.history)
        }
        Message::AskClearHistory(ask) => {
            state.confirm_clear = ask;
            Task::none()
        }
        Message::ClearHistory => {
            state.confirm_clear = false;
            state.history.clear();
            state.update_progress();
            save(&state.history)
        }
        Message::Saved(result) => {
            if let Err(notice) = result
                && !state.notices.contains(&notice)
            {
                state.notices.push(notice);
            }
            Task::none()
        }
        Message::NoticeClosed => {
            state.notices.clear();
            Task::none()
        }
        Message::CloseRequested => {
            let _ = playback::remember(state);
            // Aquí sí se espera al disco: después ya no habrá otra ocasión.
            flush(&state.history);
            flush(&state.favorites);
            flush(&state.subscriptions);
            state.account.flush();
            state.faces.flush();
            flush(&state.config_file);
            flush(&state.session_file);
            iced::exit()
        }
        Message::QueryChanged(query) => {
            state.query = query;
            suggest(state)
        }
        Message::Suggested(query, suggestions) => {
            if query == state.query.trim() {
                state.suggest_task = None;
                state.suggestions = suggestions;
                state.suggestions.truncate(MAX_SUGGESTIONS);
            }
            Task::none()
        }
        Message::SuggestionsDismissed => {
            close_suggestions(state);
            Task::none()
        }
        Message::SuggestionChosen(suggestion) => {
            state.query = suggestion;
            submit(state)
        }
        Message::Search => submit(state),
        Message::Retry(source) => load(state, source),
        Message::PageDone(source, request, result) => {
            let linked = match (&result, source) {
                (Ok(page), Source::Search) if request == state.search.request => {
                    let linked = state.linked.take();
                    linked.map(|id| page.videos.iter().find(|video| video.id == id).cloned())
                }
                _ => None,
            };
            if let (Ok(page), Source::Search, None) = (&result, source, &linked)
                && request == state.search.request
            {
                // Lo recién buscado ya sirve para recomendar.
                let query = state.submitted.clone();
                recommend(state, vec![(query, Ok(page.clone()))]);
            }
            let listing = state.listing(source);
            if request == listing.request {
                listing.task = None;
                listing.results = match result {
                    Ok(page) => Results::Loaded(List {
                        videos: without_repeated(&[], page.videos),
                        next: page.next,
                        more: More::Idle,
                    }),
                    Err(error) => Results::Failed(error),
                };
            }
            match linked {
                Some(Some(video)) => playback::choose(state, video),
                Some(None) => toast(state, "No se encuentra el vídeo de ese enlace"),
                None => Task::batch([prepare_player(state), faces::load_wanted(state)]),
            }
        }
        Message::LoadMore(source) => load_more(state, source),
        Message::MoreDone(source, request, result) => {
            let listing = state.listing(source);
            let mut added = Vec::new();
            if request == listing.request
                && let Results::Loaded(list) = &mut listing.results
            {
                listing.task = None;
                match result {
                    Ok(page) => {
                        let new = without_repeated(&list.videos, page.videos);
                        list.videos.extend_from_slice(&new);
                        added = new;
                        list.next = page.next;
                        list.more = More::Idle;
                    }
                    Err(error) => list.more = More::Failed(error),
                }
            }
            if source == Source::List {
                playlists::add_following(state, &added);
            }
            Task::none()
        }
        Message::OpenChannel(channel) => open_channel(state, channel),
        Message::OpenList(list) => playlists::open(state, list),
        Message::PlayAll => playlists::play_all(state),
        Message::MixesDone(results) => {
            playlists::mixes_done(state, results);
            Task::none()
        }
        Message::Account(event) => account::update(state, event),
        #[cfg(feature = "medir")]
        Message::DemoLists(lists) => {
            state.account.playlists = lists;
            Task::none()
        }
        Message::FaceShown(id) => faces::load(state, id),
        Message::FaceLoaded(id, picture) => {
            state.faces.receive(id, picture);
            Task::none()
        }
        Message::AskFaces => faces::ask(state),
        Message::FacesFound(results) => faces::found(state, results),
        Message::ToggleSubscription(channel) => {
            if state.subscriptions.contains(&channel.id) {
                state.subscriptions.remove(&channel.id);
                state.news.merge(state.subscriptions.items());
            } else {
                let at = storage::now();
                let avatar = faces::address(state, &channel.id);
                state.subscriptions.put(Subscription {
                    channel,
                    at,
                    avatar,
                });
            }
            save(&state.subscriptions)
        }
        Message::RefreshNews(all) => {
            if all {
                state.news.expire();
            }
            refresh_news(state)
        }
        Message::NewsDone(request, results) => {
            if request != state.news.request {
                return Task::none();
            }
            state.news.task = None;
            for (id, result) in &results {
                if let Ok(page) = result {
                    faces::remember(state, id, page.avatar.clone());
                }
            }
            let subscriptions = state.subscriptions.items();
            state.news.receive(results, subscriptions, storage::now());
            // Puede haber suscripciones nuevas desde que se preguntó.
            Task::batch([
                ask_news(state),
                prepare_player(state),
                save(&state.subscriptions),
                faces::load_wanted(state),
            ])
        }
        Message::RecommendedDone(results) => {
            state.recommended.task = None;
            recommend(state, results);
            Task::batch([prepare_player(state), faces::load_wanted(state)])
        }
        Message::Scrolled(offset, visible) => {
            if offset == state.scroll.offset {
                return Task::none();
            }
            cancel_hidden_thumbnails(state, visible);
            state.scroll.offset = offset;
            state.scroll.repaint = !state.scroll.repaint;
            let (task, handle) = Task::future(async {
                tokio::time::sleep(SCROLL_END).await;
                Message::ScrollStopped
            })
            .abortable();
            state.scroll.moving = Some(handle.abort_on_drop());
            task
        }
        Message::ScrollStopped => {
            state.scroll.moving = None;
            state.scroll.repaint = !state.scroll.repaint;
            Task::none()
        }
        Message::CardShown(id) => {
            let shown = videos(state);
            let video = shown.iter().find(|video| video.id == id);
            let channel = video.and_then(|video| video.channel_id.clone());
            let face = channel.map_or_else(Task::none, |id| faces::load(state, id));
            Task::batch([load_thumbnail(state, id), face])
        }
        Message::CardHidden(id) => {
            state.thumbnails.loading.remove(&id);
            Task::none()
        }
        Message::ThumbnailLoaded(id, picture) => {
            state.thumbnails.loading.remove(&id);
            if let Some(picture) = picture {
                state.thumbnails.ready.put(id, picture);
            }
            Task::none()
        }
        Message::WindowOpened(id) => {
            if state.window.is_some() {
                return Task::none();
            }
            state.window = Some(id);
            window::run(id, Host::create).map(Message::HostReady)
        }
        Message::HostReady(host) => {
            state.video.host = host;
            Task::none()
        }
        // Windows avisa así de que se ha minimizado.
        Message::WindowResized(size) if size.width < 1.0 || size.height < 1.0 => {
            state.minimized = true;
            state.tell(Command::Picture(false));
            Task::none()
        }
        Message::WindowResized(_) if std::mem::take(&mut state.minimized) => {
            state.tell(Command::Picture(true));
            Task::none()
        }
        Message::WindowResized(size) => match state.window {
            Some(id) if !state.fullscreen => {
                window::is_maximized(id).map(move |max| Message::WindowMeasured(size, max))
            }
            _ => Task::none(),
        },
        Message::WindowMeasured(size, maximized) => {
            state.session.maximized = maximized;
            // El tamaño normal se conserva para cuando se restaure.
            if !maximized && !state.fullscreen {
                let zoom = state.config.style.zoom();
                state.session.size = Some((size.width * zoom, size.height * zoom));
            }
            // Se escribirá al cerrar.
            state.session_file.put(state.session.clone());
            Task::none()
        }
        Message::Pressed => match state.window {
            Some(id) => window::run(id, native::take_focus).discard(),
            None => Task::none(),
        },
        Message::VideoPlaced(area) => playback::place_video(state, area),
        Message::VideoMoved => {
            // Donde estaba el vídeo hay que volver a pintar la interfaz.
            state.scroll.repaint = !state.scroll.repaint;
            Task::none()
        }
        Message::VideoPressed => playback::press(state),
        Message::Play(video) => playback::choose(state, video),
        Message::PlayNext => playback::play_next(state),
        Message::ClosePlayer => playback::close(state),
        Message::Player(id, event) if id == state.player_id => playback::player_event(state, event),
        Message::Player(..) => Task::none(),
        Message::TogglePause => {
            playback::toggle_pause(state);
            Task::none()
        }
        Message::Seeking(second) => {
            if let Some(playback) = &mut state.playback {
                playback.seeking = Some(second);
            }
            Task::none()
        }
        Message::SeekReleased => {
            if let Some(second) = state.playback.as_mut().and_then(|p| p.seeking.take()) {
                playback::seek(state, second);
            }
            Task::none()
        }
        Message::SeekBy(seconds) => {
            if let Some(status) = state.playing() {
                let second = status.position.saturating_add_signed(seconds);
                playback::seek(state, second);
            }
            Task::none()
        }
        Message::VolumeChosen(volume) => {
            playback::set_volume(state, volume);
            Task::none()
        }
        Message::VolumeBy(change) => {
            if state.playback.is_some() {
                let volume = state.config.volume.saturating_add_signed(change);
                playback::set_volume(state, volume);
            }
            Task::none()
        }
        Message::ToggleMute => {
            playback::toggle_mute(state);
            Task::none()
        }
        Message::ToggleFullscreen => playback::set_fullscreen(state, !state.fullscreen),
        Message::ShowOptions(show) => {
            state.show_options = show;
            Task::none()
        }
        Message::QualityChosen(quality) => {
            if quality == state.config.quality {
                return Task::none();
            }
            state.config.quality = quality;
            let saved = save_config(state);
            // Hay que volver a abrir el vídeo; sigue por donde iba.
            let start = state.playback.as_ref().and_then(|p| match &p.state {
                PlaybackState::Playing(status) => Some((p.video.clone(), status.position)),
                PlaybackState::Opening => Some((p.video.clone(), p.start)),
                PlaybackState::Failed(_) => None,
            });
            let next = match start {
                Some((video, start)) => playback::play(state, video, start),
                None => prepare_player(state),
            };
            Task::batch([saved, next])
        }
        Message::SpeedChosen(speed) => {
            state.speed = Speed(speed);
            state.tell(Command::Speed(speed));
            Task::none()
        }
        Message::SubtitlesChosen(track) => playback::choose_subtitles(state, track),
        Message::ToggleSubtitles => playback::toggle_subtitles(state),
        Message::ToggleQueued(video) => {
            let queue = &mut state.session.queue;
            let total = queue.len();
            queue.retain(|queued| queued.id != video.id);
            if queue.len() == total {
                queue.push_back(video);
            }
            Task::batch([save_session(state), prepare_next(state)])
        }
        Message::ClearQueue => {
            state.session.queue.clear();
            save_session(state)
        }
        Message::ToggleAutoplay(on) => {
            state.config.autoplay = on;
            if !on {
                state.following = None;
            }
            Task::batch([save_config(state), prepare_next(state)])
        }
        Message::CopyLink(id) => Task::batch([
            clipboard::write(id.watch_url()),
            toast(state, "Enlace copiado"),
        ]),
        Message::OpenInBrowser(id) => {
            // Que no suenen los dos a la vez.
            if state.playing().is_some_and(|status| !status.paused) {
                playback::toggle_pause(state);
            }
            Task::future(async move {
                let open = move || native::open_in_browser(&id.watch_url());
                let _ = tokio::task::spawn_blocking(open).await;
            })
            .discard()
        }
        Message::ToastDone => {
            state.toast = None;
            Task::none()
        }
        Message::Back => back(state),
        Message::Escape => {
            if !state.suggestions.is_empty() {
                close_suggestions(state);
                // Escape también quita el foco, y lo normal es seguir escribiendo.
                return operation::focus(SEARCH_INPUT);
            }
            playback::escape(state)
        }
        Message::FocusSearch => {
            let leave = playback::set_fullscreen(state, false);
            Task::batch([
                leave,
                operation::focus(SEARCH_INPUT),
                operation::select_all(SEARCH_INPUT),
            ])
        }
        Message::RepeatSearch(query) => {
            state.query = query;
            submit(state)
        }
        Message::ClearSearches => {
            state.session.searches.clear();
            state.recommended = Recommended::default();
            save_session(state)
        }
        Message::LookChosen(look) => {
            state.config.style.look = look;
            restyle(state)
        }
        Message::AccentChosen(accent) => {
            state.config.style.accent = accent;
            restyle(state)
        }
        Message::CardsChosen(cards) => {
            state.config.style.cards = cards;
            restyle(state)
        }
        Message::ZoomChosen(zoom) => {
            state.config.style.zoom = zoom;
            restyle(state)
        }
        Message::ZoomBy(steps) => {
            let zoom = state.config.style.zoom;
            let now = ZOOMS.iter().position(|other| *other >= zoom);
            let next = now.unwrap_or(0).saturating_add_signed(steps.into());
            state.config.style.zoom = ZOOMS[next.min(ZOOMS.len() - 1)];
            restyle(state)
        }
        Message::ToggleGlow(on) => {
            state.config.style.glow = on;
            restyle(state)
        }
        Message::ProgramsFound(found) => {
            for (program, found) in state.programs.iter_mut().zip(found) {
                program.found = Some(found);
            }
            Task::none()
        }
        Message::PathWritten(tool, written) => {
            let program = state.program(tool);
            program.written = written;
            program.problem = None;
            Task::none()
        }
        Message::PathSubmitted(tool) => {
            let written = state.program(tool).written.clone();
            Task::future(async move {
                let check = tokio::task::spawn_blocking(move || tools::check_path(tool, &written));
                let result = check.await.unwrap_or_else(|e| Err(e.to_string()));
                Message::PathChecked(tool, result)
            })
        }
        Message::PathCleared(tool) => use_program(state, tool, None),
        Message::PathChecked(tool, Ok(path)) => use_program(state, tool, path),
        Message::PathChecked(tool, Err(problem)) => {
            state.program(tool).problem = Some(problem);
            Task::none()
        }
        Message::CopyInstallCommand(tool) => clipboard::write(tool.install_command().to_owned()),
    }
}

impl State {
    fn program(&mut self, tool: Tool) -> &mut Program {
        let index = Tool::ALL.iter().position(|other| *other == tool);
        &mut self.programs[index.unwrap_or_default()]
    }

    fn update_progress(&mut self) {
        let items = self.history.items().iter();
        self.progress = items
            .filter_map(|saved| Some((saved.video.id.clone(), saved.progress()?)))
            .collect();
    }
}

/// Aplica y guarda lo elegido en Estilos.
fn restyle(state: &mut State) -> Task<Message> {
    state.theme = Paint(state.config.style.theme());
    state.scroll.repaint = !state.scroll.repaint;
    state.video.epoch += 1;
    save_config(state)
}

/// Muestra un aviso que se va solo.
fn toast(state: &mut State, notice: &str) -> Task<Message> {
    let (task, handle) = Task::future(async {
        tokio::time::sleep(TOAST_TIME).await;
        Message::ToastDone
    })
    .abortable();
    state.toast = Some((notice.to_owned(), handle.abort_on_drop()));
    task
}

/// Cambia la ruta de un programa; `None` es buscarlo solo.
fn use_program(state: &mut State, tool: Tool, path: Option<PathBuf>) -> Task<Message> {
    state.config.programs.set(tool, path);
    tools::use_paths(state.config.programs.clone());
    state.resolver.reset();
    let saved = save_config(state);
    write_path(state, tool);
    Task::batch([saved, find_programs()])
}

/// Escribe en el campo la ruta que se está usando.
fn write_path(state: &mut State, tool: Tool) {
    let path = state.config.programs.get(tool);
    let written = path.map(|path| path.display().to_string());
    let program = state.program(tool);
    program.written = written.unwrap_or_default();
    program.problem = None;
}

fn find_programs() -> Task<Message> {
    Task::future(async {
        let search = tokio::task::spawn_blocking(|| {
            let tools = tools::Tools::detect();
            Tool::ALL.map(|tool| tools.find(tool)).to_vec()
        });
        Message::ProgramsFound(search.await.unwrap_or_default())
    })
}

fn save_config(state: &mut State) -> Task<Message> {
    state.config_file.put(state.config.clone());
    save(&state.config_file)
}

fn save_session(state: &mut State) -> Task<Message> {
    state.session_file.put(state.session.clone());
    save(&state.session_file)
}

fn show(state: &mut State, screen: Screen) -> Task<Message> {
    if screen != state.screen {
        state.trail.push(state.screen);
        if state.trail.len() > MAX_TRAIL {
            state.trail.remove(0);
        }
    }
    go(state, screen)
}

fn back(state: &mut State) -> Task<Message> {
    // La pantalla del vídeo no tiene nada que enseñar si ya no hay ninguno.
    let there = |screen: &Screen| *screen != Screen::Watch || state.playback.is_some();
    let current = state.screen;
    while let Some(screen) = state.trail.pop() {
        if there(&screen) && screen != current {
            return go(state, screen);
        }
    }
    match current {
        Screen::Watch => go(state, Screen::Home),
        _ => Task::none(),
    }
}

fn go(state: &mut State, screen: Screen) -> Task<Message> {
    state.confirm_clear = false;
    close_suggestions(state);
    if screen == state.screen {
        return Task::none();
    }
    let scroll = &mut state.scroll;
    scroll.saved.insert(state.screen, scroll.offset);
    scroll.offset = scroll.saved.get(&screen).copied().unwrap_or_default();
    scroll.moving = None;
    scroll.repaint = !scroll.repaint;
    state.screen = screen;
    // Las pantallas comparten la misma lista, así que hay que recolocarla.
    let offset = AbsoluteOffset {
        x: 0.0,
        y: state.scroll.offset,
    };
    let scroll = Task::batch([operation::scroll_to(LIST, offset), prepare_player(state)]);
    match screen {
        Screen::Home => {
            let asked = Task::batch([ask_recommended(state), ask_mixes(state)]);
            // Con un vídeo abierto, las teclas son para controlarlo.
            let focus = match state.playback {
                None => operation::focus(SEARCH_INPUT),
                Some(_) => Task::none(),
            };
            Task::batch([scroll, asked, focus])
        }
        Screen::News => Task::batch([scroll, refresh_news(state)]),
        Screen::Playlists => Task::batch([scroll, account::refresh(state), ask_mixes(state)]),
        // Para que las teclas controlen el vídeo y no escriban en el campo.
        Screen::Watch => Task::batch([scroll, unfocus()]),
        Screen::Settings => {
            for tool in Tool::ALL {
                write_path(state, tool);
            }
            Task::batch([scroll, find_programs()])
        }
        _ => scroll,
    }
}

fn unfocus() -> Task<Message> {
    iced::advanced::widget::operate(iced::advanced::widget::operation::focusable::unfocus())
}

fn open_channel(state: &mut State, channel: Channel) -> Task<Message> {
    let open = state.channel.as_ref() == Some(&channel);
    if open && state.screen == Screen::Channel {
        return Task::none();
    }
    let shown = show(state, Screen::Channel);
    if open && matches!(state.channel_videos.results, Results::Loaded(_)) {
        return shown;
    }
    let id = channel.id.clone();
    state.channel = Some(channel);
    let videos = load(state, Source::Channel);
    Task::batch([shown, videos, faces::load(state, id)])
}

/// Pide las novedades que falten, también las que fallaron.
fn refresh_news(state: &mut State) -> Task<Message> {
    state.news.retry();
    ask_news(state)
}

fn ask_news(state: &mut State) -> Task<Message> {
    let stale = state
        .news
        .stale(state.subscriptions.items(), storage::now());
    // Si ya hay una consulta en curso, al terminar se pedirá lo que falte.
    if stale.is_empty() || state.news.task.is_some() {
        return Task::none();
    }
    state.news.request += 1;
    let request = state.news.request;
    let (task, handle) = Task::perform(youtube::channels(stale), move |results| {
        Message::NewsDone(request, results)
    })
    .abortable();
    state.news.task = Some(handle.abort_on_drop());
    task
}

/// Pide vídeos de las últimas búsquedas, si no se tienen ya.
fn ask_recommended(state: &mut State) -> Task<Message> {
    let searches = &state.session.searches;
    let stale = state.recommended.stale(searches, storage::now());
    if stale.is_empty() || state.recommended.task.is_some() {
        return Task::none();
    }
    let (task, handle) =
        Task::perform(youtube::search_many(stale), Message::RecommendedDone).abortable();
    state.recommended.task = Some(handle.abort_on_drop());
    task
}

fn recommend(state: &mut State, results: Vec<(String, Result<Page, Error>)>) {
    let now = storage::now();
    for (query, result) in results {
        let videos = result.map(|page| page.videos);
        state.recommended.receive(query, videos, now);
    }
    state.recommended.merge(&state.session.searches);
}

/// Guarda los cambios sin salir de este hilo.
fn flush<T: Entry>(collection: &Collection<T>) {
    if let Some(save) = collection.pending() {
        let _ = save.run();
    }
}

/// Guarda los cambios en otro hilo.
fn save<T: Entry + Send + 'static>(collection: &Collection<T>) -> Task<Message> {
    let Some(save) = collection.pending() else {
        return Task::none();
    };
    Task::future(async {
        let result = tokio::task::spawn_blocking(|| save.run()).await;
        Message::Saved(result.unwrap_or_else(|e| Err(e.to_string())))
    })
}

fn submit(state: &mut State) -> Task<Message> {
    let query = state.query.trim().to_owned();
    if query.is_empty() {
        return Task::none();
    }
    state.linked = linked_video(&query);
    let remembered = match &state.linked {
        // YouTube encuentra un vídeo si se busca su identificador.
        Some(id) => {
            state.submitted = id.clone().into();
            Task::none()
        }
        None => {
            let searches = &mut state.session.searches;
            searches.retain(|other| other.to_lowercase() != query.to_lowercase());
            searches.insert(0, query.clone());
            searches.truncate(MAX_SEARCHES);
            state.submitted = query;
            save_session(state)
        }
    };
    let shown = show(state, Screen::Search);
    Task::batch([remembered, shown, load(state, Source::Search), unfocus()])
}

/// Pide la primera página.
fn load(state: &mut State, source: Source) -> Task<Message> {
    close_suggestions(state);
    state.thumbnails.loading.clear();
    state.scroll.offset = 0.0;
    state.scroll.moving = None;
    let request = state.listing(source).request + 1;
    let done = move |result| Message::PageDone(source, request, result);
    let task = match source {
        Source::Search => Task::perform(youtube::search(state.submitted.clone()), done),
        Source::Channel => match state.channel.clone() {
            Some(channel) => Task::perform(youtube::channel(channel), done),
            None => return Task::none(),
        },
        Source::List => match playlists::page(state, None) {
            Some(page) => Task::perform(page, done),
            None => return Task::none(),
        },
    };
    let (task, handle) = task.abortable();
    *state.listing(source) = Listing {
        results: Results::Loading,
        request,
        task: Some(handle.abort_on_drop()),
    };
    task
}

fn load_more(state: &mut State, source: Source) -> Task<Message> {
    let listing = state.listing(source);
    let Results::Loaded(list) = &listing.results else {
        return Task::none();
    };
    let Some(token) = list.next.clone() else {
        return Task::none();
    };
    if matches!(list.more, More::Loading) {
        return Task::none();
    }
    let request = listing.request;
    let done = move |result| Message::MoreDone(source, request, result);
    let task = match source {
        Source::Search => Task::perform(youtube::search_more(token), done),
        Source::Channel => match state.channel.clone() {
            Some(channel) => Task::perform(youtube::channel_more(channel, token), done),
            None => return Task::none(),
        },
        Source::List => match playlists::page(state, Some(token)) {
            Some(page) => Task::perform(page, done),
            None => return Task::none(),
        },
    };
    let listing = state.listing(source);
    if let Results::Loaded(list) = &mut listing.results {
        list.more = More::Loading;
    }
    let (task, handle) = task.abortable();
    listing.task = Some(handle.abort_on_drop());
    task
}

/// Espera a que se deje de escribir y pide sugerencias.
fn suggest(state: &mut State) -> Task<Message> {
    state.suggest_task = None;
    let query = state.query.trim().to_owned();
    if query.chars().count() < SUGGEST_MIN_CHARS {
        state.suggestions.clear();
        return Task::none();
    }
    let (task, handle) = Task::future(async move {
        tokio::time::sleep(SUGGEST_DELAY).await;
        // Son una ayuda: si fallan no hay nada que avisar.
        let suggestions = youtube::suggest(query.clone()).await.unwrap_or_default();
        Message::Suggested(query, suggestions)
    })
    .abortable();
    state.suggest_task = Some(handle.abort_on_drop());
    task
}

fn close_suggestions(state: &mut State) {
    state.suggest_task = None;
    state.suggestions.clear();
}

fn load_thumbnail(state: &mut State, id: VideoId) -> Task<Message> {
    // `get` la marca además como usada hace poco.
    if state.thumbnails.ready.get(&id).is_some() || state.thumbnails.loading.contains_key(&id) {
        return Task::none();
    }
    let playing = state.playback.as_ref().map(|playback| &playback.video);
    let Some(url) = videos(state)
        .into_iter()
        .chain(playlists::covers(state))
        .chain(playing)
        .find(|video| video.id == id)
        .and_then(|video| video.thumbnail.clone())
    else {
        return Task::none();
    };
    let (task, handle) = Task::perform(thumbnails::load(id.clone(), url), {
        let id = id.clone();
        move |picture| Message::ThumbnailLoaded(id, picture)
    })
    .abortable();
    state.thumbnails.loading.insert(id, handle.abort_on_drop());
    task
}

/// Los vídeos de la pantalla actual.
fn videos(state: &State) -> Vec<&Video> {
    fn saved(collection: &Collection<Saved>) -> Vec<&Video> {
        let items = collection.items().iter();
        items.map(|saved| &saved.video).collect()
    }
    fn loaded(listing: &Listing) -> Vec<&Video> {
        match &listing.results {
            Results::Loaded(list) => list.videos.iter().collect(),
            _ => Vec::new(),
        }
    }
    match state.screen {
        Screen::Home => {
            let resume = unfinished(state).map(|saved| &saved.video);
            let news = state.news.videos().iter().take(HOME_VIDEOS);
            let favorites = state.favorites.items().iter().take(HOME_VIDEOS);
            let favorites = favorites.map(|saved| &saved.video);
            resume
                .chain(recommended(state))
                .chain(news)
                .chain(favorites)
                .collect()
        }
        Screen::Watch => state.session.queue.iter().chain(&state.related).collect(),
        Screen::Search => loaded(&state.search),
        Screen::Channel => loaded(&state.channel_videos),
        Screen::List => loaded(&state.list_videos),
        Screen::News => state.news.videos().iter().collect(),
        Screen::Favorites => saved(&state.favorites),
        Screen::History => saved(&state.history),
        Screen::Playlists | Screen::Styles | Screen::Settings => Vec::new(),
    }
}

/// Los que se dejaron a medias, sin el que se está viendo.
fn unfinished(state: &State) -> impl Iterator<Item = &Saved> {
    let items = state.history.items().iter();
    items
        .filter(|saved| saved.resume().is_some() && !playback::is_playing(state, &saved.video.id))
        .take(HOME_VIDEOS)
}

/// Según lo que se busca, sin lo que ya se ha visto.
fn recommended(state: &State) -> impl Iterator<Item = &Video> {
    let videos = state.recommended.videos().iter();
    videos
        .filter(|video| !state.history.contains(&video.id))
        .take(HOME_VIDEOS)
}

/// Al pasar deprisa por la lista no hay que descargar todo lo que se cruza.
fn cancel_hidden_thumbnails(state: &mut State, visible: Range<usize>) {
    if state.thumbnails.loading.is_empty() {
        return;
    }
    let videos = videos(state);
    let visible = visible.start.min(videos.len())..visible.end.min(videos.len());
    let keep: HashSet<VideoId> = videos[visible]
        .iter()
        .copied()
        .chain(playlists::covers(state))
        .map(|video| video.id.clone())
        .collect();
    state.thumbnails.loading.retain(|id, _| keep.contains(id));
}

/// YouTube repite vídeos entre páginas, y a veces dentro de la misma.
fn without_repeated(current: &[Video], new: Vec<Video>) -> Vec<Video> {
    let mut seen: HashSet<VideoId> = current.iter().map(|video| video.id.clone()).collect();
    new.into_iter()
        .filter(|video| seen.insert(video.id.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::VideoId;

    fn video() -> Video {
        Video {
            id: VideoId::try_from("5C_HPTJg5ek".to_owned()).unwrap(),
            title: "Rust".into(),
            channel_id: None,
            channel_name: None,
            channel_avatar: None,
            duration_s: None,
            published_text: None,
            views_text: None,
            thumbnail: Some("https://i.ytimg.com/x.jpg".into()),
        }
    }

    fn page(ids: &[&str], next: Option<&str>) -> Page {
        let videos = ids
            .iter()
            .map(|id| Video {
                id: VideoId::try_from((*id).to_owned()).unwrap(),
                ..video()
            })
            .collect();
        Page {
            videos,
            next: next.map(str::to_owned),
            avatar: None,
        }
    }

    /// Estado con una búsqueda ya resuelta.
    fn with_results(page: Page) -> State {
        let mut state = State::default();
        send(&mut state, Message::QueryChanged("rust".into()));
        send(&mut state, Message::Search);
        send(&mut state, Message::PageDone(Source::Search, 1, Ok(page)));
        state
    }

    fn list(state: &State) -> &List {
        match &state.search.results {
            Results::Loaded(list) => list,
            _ => panic!("no hay resultados"),
        }
    }

    fn send(state: &mut State, message: Message) {
        // Las tareas no se ejecutan: solo se comprueba el estado.
        let _ = update(state, message);
    }

    #[test]
    fn los_ajustes_sobreviven_al_cierre() {
        let dir = std::env::temp_dir().join(format!("fastube-ajustes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (mut state, _) = boot(Some(&dir));
        assert_eq!(state.config, Config::default());
        let quality = Quality::ALL[3];
        send(&mut state, Message::QualityChosen(quality));
        flush(&state.config_file);
        let (state, _) = boot(Some(&dir));
        assert_eq!(state.config.quality, quality);
        assert!(state.notices.is_empty());

        // Una calidad inventada: se avisa, se guarda copia y se sigue.
        let file = dir.join("config.json");
        let json = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, json.replace("720", "721")).unwrap();
        let (state, _) = boot(Some(&dir));
        assert_eq!(state.config, Config::default());
        assert_eq!(state.notices.len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn una_ruta_que_no_vale_no_se_guarda() {
        let mut state = State::default();
        send(&mut state, Message::Show(Screen::Settings));
        let written = Message::PathWritten(Tool::YtDlp, "x".into());
        send(&mut state, written.clone());
        let problem = Err("No existe x.".to_owned());
        send(&mut state, Message::PathChecked(Tool::YtDlp, problem));
        assert!(state.program(Tool::YtDlp).problem.is_some());
        assert_eq!(state.config, Config::default());
        send(&mut state, written);
        assert!(
            state.program(Tool::YtDlp).problem.is_none(),
            "se está corrigiendo"
        );
        assert_eq!(state.program(Tool::Mpv).written, "");
    }

    #[test]
    fn la_cola_y_las_busquedas_sobreviven_al_cierre() {
        let dir = std::env::temp_dir().join(format!("fastube-sesion-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (mut state, _) = boot(Some(&dir));
        send(&mut state, Message::ToggleQueued(named("a")));
        for query in ["uno", "dos", "UNO"] {
            send(&mut state, Message::QueryChanged(query.into()));
            send(&mut state, Message::Search);
        }
        send(
            &mut state,
            Message::WindowMeasured(Size::new(900.0, 700.0), false),
        );
        // Maximizarla no olvida el tamaño normal.
        send(
            &mut state,
            Message::WindowMeasured(Size::new(1920.0, 1000.0), true),
        );
        send(&mut state, Message::VolumeChosen(30));
        send(&mut state, Message::LookChosen(Look::Papel));
        send(&mut state, Message::CloseRequested);

        let (state, _) = boot(Some(&dir));
        assert_eq!(state.session.queue.len(), 1);
        assert_eq!(state.session.searches, ["UNO", "dos"]);
        assert_eq!(state.session.size, Some((900.0, 700.0)));
        assert!(state.session.maximized);
        assert_eq!(state.config.volume, 30);
        assert_eq!(state.config.style.look, Look::Papel);

        // Un tema que ya no existe no estropea lo demás.
        let file = dir.join("config.json");
        let json = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, json.replace("papel", "otro")).unwrap();
        let (state, _) = boot(Some(&dir));
        assert_eq!(state.config.style.look, Look::default());
        assert_eq!(state.config.volume, 30);
        assert!(state.notices.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn las_teclas_no_molestan_al_escribir() {
        let press = |key: &str, writing| shortcut(Key::Character(key), Modifiers::empty(), writing);
        assert!(matches!(press("f", false), Some(Message::ToggleFullscreen)));
        assert!(press("f", true).is_none());
        let search = shortcut(Key::Character("k"), Modifiers::COMMAND, true);
        assert!(matches!(search, Some(Message::FocusSearch)));
        let space = shortcut(Key::Named(Named::Space), Modifiers::empty(), false);
        assert!(matches!(space, Some(Message::TogglePause)));
    }

    #[test]
    fn un_enlace_abre_el_video() {
        let mut state = State::default();
        let link = "https://youtu.be/bbbbbbbbbbb?t=3";
        send(&mut state, Message::QueryChanged(link.into()));
        send(&mut state, Message::Search);
        assert!(state.session.searches.is_empty(), "no es una búsqueda");
        let found = Ok(page(&["aaaaaaaaaaa", "bbbbbbbbbbb"], None));
        send(&mut state, Message::PageDone(Source::Search, 1, found));
        assert_eq!(state.screen, Screen::Watch);
        let playback = state.playback.as_ref().unwrap();
        assert_eq!(String::from(playback.video.id.clone()), "bbbbbbbbbbb");

        send(&mut state, Message::Search);
        let other = Ok(page(&["aaaaaaaaaaa"], None));
        send(&mut state, Message::PageDone(Source::Search, 2, other));
        assert!(state.toast.is_some(), "avisa si no está");
    }

    #[test]
    fn sigue_un_video_por_donde_se_dejo() {
        let mut state = State {
            history: Collection::in_memory(10),
            ..State::default()
        };
        let long = Video {
            duration_s: Some(100),
            ..named("a")
        };
        send(&mut state, Message::Play(long.clone()));
        mpv(&mut state, player::Event::Playing(1));
        mpv(&mut state, player::Event::Status(1, status(20, false)));
        assert_eq!(state.history.items()[0].position, Some(0), "aún es pronto");
        mpv(&mut state, player::Event::Status(1, status(40, false)));
        assert_eq!(state.history.items()[0].position, Some(40));
        mpv(&mut state, player::Event::Status(1, status(55, false)));
        send(&mut state, Message::ClosePlayer);
        assert_eq!(state.progress[&long.id], 0.55);
        send(&mut state, Message::Play(long.clone()));
        assert_eq!(state.playback.as_ref().unwrap().start, 55);

        // Al llegar al final, la próxima vez empieza de cero.
        mpv(&mut state, player::Event::Playing(2));
        mpv(&mut state, player::Event::Status(2, status(99, false)));
        mpv(&mut state, player::Event::Ended(2, Ok(())));
        send(&mut state, Message::Play(long));
        assert_eq!(state.playback.as_ref().unwrap().start, 0);
    }

    #[test]
    fn seguir_solo_usa_la_lista_de_la_que_salio() {
        let mut state = with_results(page(&["aaaaaaaaaaa", "bbbbbbbbbbb", "ccccccccccc"], None));
        let videos = list(&state).videos.clone();
        // Al descartar la tarea se cerraría `mpv`.
        let _mpv = update(&mut state, Message::Play(videos[0].clone()));
        assert_eq!(state.screen, Screen::Watch);
        assert_eq!(state.related.len(), 2);
        assert!(state.next_video().is_none(), "está apagado");
        send(&mut state, Message::ToggleAutoplay(true));
        send(&mut state, Message::ToggleQueued(videos[2].clone()));
        mpv(&mut state, player::Event::Playing(1));
        mpv(&mut state, player::Event::Ended(1, Ok(())));
        assert!(
            playback::is_playing(&state, &videos[2].id),
            "antes, la cola"
        );
        assert!(state.next_video().is_none(), "era el último de la lista");
        send(&mut state, Message::ClosePlayer);
        assert_eq!(state.screen, Screen::Search, "vuelve a donde estaba");
    }

    #[test]
    fn los_clics_en_el_video() {
        let input = |state: &mut State, input| mpv(state, player::Event::Input(input));
        let mut state = State {
            window: Some(window::Id::unique()),
            ..State::default()
        };
        let _mpv = update(&mut state, Message::Play(named("a")));
        mpv(&mut state, player::Event::Playing(1));
        mpv(&mut state, player::Event::Status(1, status(5, false)));
        send(&mut state, Message::Show(Screen::Home));
        input(&mut state, player::Input::Click);
        assert_eq!(state.screen, Screen::Watch, "en pequeño, lo agranda");
        assert!(!state.playing().unwrap().paused);
        input(&mut state, player::Input::Click);
        assert!(state.playing().unwrap().paused);
        input(&mut state, player::Input::Click);
        assert!(state.fullscreen && !state.playing().unwrap().paused);
        input(&mut state, player::Input::Escape);
        assert!(!state.fullscreen && state.screen == Screen::Watch);
        input(&mut state, player::Input::Escape);
        assert_eq!(state.screen, Screen::Home, "y sigue sonando");
        assert!(state.playback.is_some());

        input(&mut state, player::Input::Fullscreen);
        assert!(state.fullscreen);
        input(&mut state, player::Input::Close);
        assert!(!state.fullscreen, "sin vídeo no hay pantalla completa");
    }

    #[test]
    fn recuerda_los_subtitulos_elegidos() {
        let track = |id, language: &str| player::Track {
            id,
            name: language.to_owned(),
            language: language.to_owned(),
        };
        let tracks = vec![track(1, "en"), track(2, "es-419")];
        let chosen = |state: &State| state.playback.as_ref().unwrap().track;
        let mut state = State::default();
        let _mpv = update(&mut state, Message::Play(named("a")));
        mpv(&mut state, player::Event::Tracks(1, tracks.clone(), None));
        assert_eq!(chosen(&state), None);
        send(&mut state, Message::ToggleSubtitles);
        assert_eq!(chosen(&state), Some(2), "mejor en español");
        send(&mut state, Message::Play(named("b")));
        mpv(&mut state, player::Event::Tracks(2, tracks.clone(), None));
        assert_eq!(chosen(&state), Some(2));
        send(&mut state, Message::ToggleSubtitles);
        send(&mut state, Message::Play(named("c")));
        mpv(&mut state, player::Event::Tracks(3, tracks, None));
        assert_eq!(chosen(&state), None);
    }

    #[test]
    fn no_busca_un_texto_vacio() {
        let mut state = State::default();
        send(&mut state, Message::QueryChanged("  ".into()));
        send(&mut state, Message::Search);
        assert!(matches!(state.search.results, Results::Idle));
    }

    #[test]
    fn descarta_la_respuesta_de_una_busqueda_anterior() {
        let mut state = State::default();
        send(&mut state, Message::QueryChanged("uno".into()));
        send(&mut state, Message::Search);
        send(&mut state, Message::QueryChanged("dos".into()));
        send(&mut state, Message::Search);
        send(
            &mut state,
            Message::PageDone(Source::Search, 1, Ok(page(&["5C_HPTJg5ek"], None))),
        );
        assert!(matches!(state.search.results, Results::Loading));
        send(
            &mut state,
            Message::PageDone(Source::Search, 2, Err(Error::Network)),
        );
        assert!(matches!(
            state.search.results,
            Results::Failed(Error::Network)
        ));
    }

    #[test]
    fn reintenta_lo_ultimo_buscado() {
        let mut state = State::default();
        send(&mut state, Message::QueryChanged(" uno ".into()));
        send(&mut state, Message::Search);
        send(&mut state, Message::QueryChanged("otra cosa".into()));
        send(&mut state, Message::Retry(Source::Search));
        assert_eq!(state.submitted, "uno");
        assert!(matches!(state.search.results, Results::Loading));
    }

    /// Aviso del `mpv` abierto, como si llegara de verdad.
    fn mpv(state: &mut State, event: player::Event) {
        let id = state.player_id;
        send(state, Message::Player(id, event));
    }

    fn status(position: u32, paused: bool) -> player::Status {
        player::Status {
            position,
            duration: Some(100),
            paused,
            buffering: false,
        }
    }

    fn current(state: &State) -> &str {
        state.playback.as_ref().map_or("", |p| &p.video.title)
    }

    fn named(title: &str) -> Video {
        Video {
            id: VideoId::try_from(format!("{title:_<11}")).unwrap(),
            title: title.to_owned(),
            ..video()
        }
    }

    #[test]
    fn cambia_de_video_en_el_mismo_mpv() {
        let mut state = State::default();
        // Al descartar la tarea se cerraría `mpv`.
        let _mpv = update(&mut state, Message::Play(named("a")));
        mpv(&mut state, player::Event::Playing(1));
        send(&mut state, Message::Play(named("b")));
        assert_eq!(state.player_id, 1, "no se abre otro");
        // Avisos atrasados del primero.
        mpv(&mut state, player::Event::Status(1, status(9, false)));
        mpv(&mut state, player::Event::Ended(1, Ok(())));
        let playback = state.playback.as_ref().unwrap();
        assert!(matches!(playback.state, PlaybackState::Opening));
        assert_eq!(current(&state), "b");
    }

    #[test]
    fn cerrar_mpv_a_mano_quita_la_barra_y_conserva_la_cola() {
        let mut state = State::default();
        send(&mut state, Message::Play(named("a")));
        send(&mut state, Message::ToggleQueued(named("b")));
        mpv(&mut state, player::Event::Playing(1));
        mpv(&mut state, player::Event::Closed(Ok(())));
        assert!(state.playback.is_none() && state.player.is_none());
        assert_eq!(state.session.queue.len(), 1);
        send(&mut state, Message::PlayNext);
        assert_eq!((state.player_id, current(&state)), (2, "b"));
        // El cierre del anterior llega tarde.
        send(
            &mut state,
            Message::Player(1, player::Event::Closed(Ok(()))),
        );
        assert_eq!(current(&state), "b");
    }

    #[test]
    fn la_cola_sigue_sola_y_se_para_si_algo_falla() {
        let mut state = State::default();
        send(&mut state, Message::Play(named("a")));
        for title in ["b", "c", "d", "c"] {
            send(&mut state, Message::ToggleQueued(named(title)));
        }
        assert_eq!(state.session.queue.len(), 2, "la segunda vez lo quita");
        mpv(&mut state, player::Event::Playing(1));
        mpv(&mut state, player::Event::Ended(1, Ok(())));
        assert_eq!(current(&state), "b");
        mpv(&mut state, player::Event::Ended(2, Err(Error::Network)));
        let playback = state.playback.as_ref().unwrap();
        assert!(matches!(playback.state, PlaybackState::Failed(_)));
        assert!(state.player.is_none(), "no deja una ventana vacía");
        send(&mut state, Message::PlayNext);
        assert_eq!(current(&state), "d");
        mpv(&mut state, player::Event::Ended(3, Ok(())));
        assert!(state.playback.is_none() && state.player.is_none());
    }

    #[test]
    fn los_controles_no_esperan_a_mpv() {
        let mut state = State::default();
        send(&mut state, Message::TogglePause);
        send(&mut state, Message::SeekReleased);
        send(&mut state, Message::Play(named("a")));
        send(&mut state, Message::TogglePause);
        mpv(&mut state, player::Event::Playing(1));
        mpv(&mut state, player::Event::Status(1, status(5, false)));
        send(&mut state, Message::TogglePause);
        assert_eq!(state.playing().copied(), Some(status(5, true)));
        send(&mut state, Message::Seeking(40));
        mpv(&mut state, player::Event::Status(1, status(6, true)));
        assert_eq!(state.playback.as_ref().unwrap().seeking, Some(40));
        send(&mut state, Message::SeekReleased);
        assert_eq!(state.playing().copied(), Some(status(40, true)));
    }

    #[test]
    fn cambiar_la_calidad_sigue_por_donde_iba() {
        let mut state = State::default();
        send(&mut state, Message::QualityChosen(Quality::ALL[5]));
        assert!(state.playback.is_none());
        // Al descartar la tarea se cerraría `mpv`.
        let _mpv = update(&mut state, Message::Play(named("a")));
        mpv(&mut state, player::Event::Playing(1));
        mpv(&mut state, player::Event::Status(1, status(70, false)));
        send(&mut state, Message::QualityChosen(Quality::ALL[0]));
        // Otro cambio antes de que se abra no pierde la posición.
        send(&mut state, Message::QualityChosen(Quality::ALL[1]));
        assert_eq!((state.load_id, state.player_id), (3, 1));
        assert_eq!(state.playback.as_ref().unwrap().start, 70);
    }

    #[test]
    fn anade_la_pagina_siguiente_sin_repetir() {
        let mut state = with_results(page(
            &["aaaaaaaaaaa", "aaaaaaaaaaa", "bbbbbbbbbbb"],
            Some("t"),
        ));
        assert_eq!(list(&state).videos.len(), 2);
        send(&mut state, Message::LoadMore(Source::Search));
        assert!(matches!(list(&state).more, More::Loading));
        send(
            &mut state,
            Message::MoreDone(Source::Search, 1, Err(Error::Network)),
        );
        assert!(matches!(list(&state).more, More::Failed(Error::Network)));
        assert_eq!(list(&state).videos.len(), 2, "un fallo no borra la lista");
        send(&mut state, Message::LoadMore(Source::Search));
        let more = page(&["bbbbbbbbbbb", "ccccccccccc"], None);
        send(&mut state, Message::MoreDone(Source::Search, 1, Ok(more)));
        assert_eq!(list(&state).videos.len(), 3);
        send(&mut state, Message::LoadMore(Source::Search));
        assert!(
            matches!(list(&state).more, More::Idle),
            "no hay más páginas"
        );
    }

    #[test]
    fn descarta_la_pagina_de_una_busqueda_anterior() {
        let mut state = with_results(page(&["aaaaaaaaaaa"], Some("t")));
        send(&mut state, Message::LoadMore(Source::Search));
        send(&mut state, Message::Search);
        send(
            &mut state,
            Message::PageDone(Source::Search, 2, Ok(page(&["bbbbbbbbbbb"], None))),
        );
        send(
            &mut state,
            Message::MoreDone(Source::Search, 1, Ok(page(&["ccccccccccc"], None))),
        );
        assert_eq!(list(&state).videos.len(), 1);
    }

    #[test]
    fn las_sugerencias_siguen_al_texto() {
        let mut state = State::default();
        send(&mut state, Message::QueryChanged("rus".into()));
        send(&mut state, Message::QueryChanged("rust".into()));
        send(
            &mut state,
            Message::Suggested("rus".into(), vec!["rusia".into()]),
        );
        assert!(state.suggestions.is_empty());
        let rust = vec!["rust book".to_owned()];
        send(&mut state, Message::Suggested("rust".into(), rust));
        assert_eq!(state.suggestions.len(), 1);
        send(&mut state, Message::SuggestionChosen("rust book".into()));
        assert_eq!(state.submitted, "rust book");
        assert!(state.suggestions.is_empty() && state.suggest_task.is_none());
    }

    #[test]
    fn carga_solo_las_miniaturas_a_la_vista() {
        let mut state = with_results(page(&["aaaaaaaaaaa", "bbbbbbbbbbb"], None));
        let id = |n: usize| {
            list(&with_results(page(&["aaaaaaaaaaa", "bbbbbbbbbbb"], None))).videos[n]
                .id
                .clone()
        };
        send(&mut state, Message::CardShown(id(0)));
        send(&mut state, Message::CardShown(id(1)));
        assert_eq!(state.thumbnails.loading.len(), 2);
        send(&mut state, Message::CardHidden(id(1)));
        let picture = Picture::from_rgba(1, 1, vec![0; 4]);
        send(&mut state, Message::ThumbnailLoaded(id(0), Some(picture)));
        assert!(state.thumbnails.loading.is_empty());
        send(&mut state, Message::CardShown(id(0)));
        assert!(state.thumbnails.loading.is_empty(), "ya está en memoria");
    }

    #[test]
    fn repinta_solo_si_la_lista_se_mueve() {
        let mut state = with_results(page(&["aaaaaaaaaaa"], None));
        let before = state.scroll.repaint;
        send(&mut state, Message::Scrolled(25.0, 0..1));
        assert!(state.scroll.repaint != before && state.scroll.moving.is_some());
        send(&mut state, Message::Scrolled(25.0, 0..1));
        assert!(
            state.scroll.repaint != before,
            "un aviso repetido no repinta"
        );
        send(&mut state, Message::ScrollStopped);
        assert!(state.scroll.repaint == before && state.scroll.moving.is_none());
    }

    /// `mpv` no recibe el ratón: los clics en el vídeo tienen que llegar aquí.
    #[test]
    fn el_clic_en_el_video_llega_a_fastube() {
        fn click(state: &mut State) {
            let size = Size::new(1240.0, 780.0);
            let settings = iced::Settings::default();
            let mut ui = iced_test::Simulator::with_size(settings, size, view::view(state));
            let redraw = window::Event::RedrawRequested(std::time::Instant::now());
            ui.simulate([Event::Window(redraw)]);
            let messages: Vec<_> = ui.into_messages().collect();
            let area = messages.iter().find_map(|message| match message {
                Message::VideoPlaced(area) => Some(*area),
                _ => None,
            });
            let settings = iced::Settings::default();
            let mut ui = iced_test::Simulator::with_size(settings, size, view::view(state));
            ui.point_at(area.unwrap().center());
            ui.simulate(iced_test::simulator::click());
            let messages: Vec<_> = ui.into_messages().collect();
            for message in messages {
                send(state, message);
            }
        }
        let mut state = State::default();
        state.video.host = Some(Host::TEST);
        let _mpv = update(&mut state, Message::Play(video()));
        mpv(&mut state, player::Event::Playing(1));
        send(&mut state, Message::Show(Screen::Styles));
        click(&mut state);
        assert_eq!(state.screen, Screen::Watch, "en pequeño, lo agranda");
        assert!(!state.playing().unwrap().paused);
        click(&mut state);
        assert!(state.playing().unwrap().paused, "en grande, lo pausa");
    }

    #[test]
    fn minimizar_no_cambia_el_tamano_guardado() {
        let mut state = State::default();
        send(
            &mut state,
            Message::WindowMeasured(Size::new(900.0, 700.0), false),
        );
        state.window = Some(window::Id::unique());
        send(&mut state, Message::WindowResized(Size::ZERO));
        assert!(state.minimized);
        send(&mut state, Message::WindowResized(Size::new(900.0, 700.0)));
        assert!(!state.minimized);
        assert_eq!(state.session.size, Some((900.0, 700.0)));
    }

    #[test]
    fn recomienda_segun_lo_buscado() {
        let mut state = State {
            history: Collection::in_memory(10),
            ..State::default()
        };
        send(&mut state, Message::QueryChanged("rust".into()));
        send(&mut state, Message::Search);
        let found = Ok(page(&["aaaaaaaaaaa", "bbbbbbbbbbb"], None));
        send(&mut state, Message::PageDone(Source::Search, 1, found));
        send(&mut state, Message::Show(Screen::Home));
        let ids = |state: &State| -> Vec<String> {
            let shown = videos(state).into_iter();
            shown.map(|video| video.id.clone().into()).collect()
        };
        assert_eq!(ids(&state), ["aaaaaaaaaaa", "bbbbbbbbbbb"]);
        assert!(state.recommended.task.is_none(), "ya se tenía");

        // Lo visto deja de recomendarse.
        let seen = videos(&state)[0].clone();
        state.history.put(Saved::new(&seen, 1));
        assert_eq!(ids(&state), ["bbbbbbbbbbb"]);

        send(&mut state, Message::ClearSearches);
        assert!(ids(&state).is_empty());
    }

    #[test]
    fn el_historial_guarda_solo_lo_que_se_llega_a_ver() {
        let mut state = State {
            history: Collection::in_memory(10),
            ..State::default()
        };
        send(&mut state, Message::Play(video()));
        assert!(state.history.items().is_empty());
        send(&mut state, Message::Player(1, player::Event::Playing(1)));
        assert_eq!(state.history.items().len(), 1);
        send(&mut state, Message::AskClearHistory(true));
        assert_eq!(state.history.items().len(), 1, "falta confirmar");
        send(&mut state, Message::Show(Screen::History));
        assert!(!state.confirm_clear, "cambiar de pantalla cancela");
        send(&mut state, Message::ClearHistory);
        assert!(state.history.items().is_empty());
    }

    #[test]
    fn la_estrella_pone_y_quita_el_favorito() {
        let mut state = State {
            favorites: Collection::in_memory(10),
            ..State::default()
        };
        send(&mut state, Message::ToggleFavorite(video()));
        assert!(state.favorites.contains(&video().id));
        send(&mut state, Message::ToggleFavorite(video()));
        assert!(state.favorites.items().is_empty());
    }

    #[test]
    fn cada_pantalla_recuerda_su_posicion() {
        let mut state = with_results(page(&["aaaaaaaaaaa"], None));
        send(&mut state, Message::Scrolled(900.0, 0..1));
        send(&mut state, Message::Show(Screen::Favorites));
        assert_eq!(state.scroll.offset, 0.0);
        send(&mut state, Message::Show(Screen::Search));
        assert_eq!(state.scroll.offset, 900.0);
        send(&mut state, Message::Search);
        assert_eq!(state.scroll.offset, 0.0, "otra búsqueda empieza arriba");
    }

    #[test]
    fn cancela_las_miniaturas_que_se_dejan_atras() {
        let mut state = with_results(page(&["aaaaaaaaaaa", "bbbbbbbbbbb"], None));
        let ids: Vec<_> = list(&state).videos.iter().map(|v| v.id.clone()).collect();
        for id in &ids {
            send(&mut state, Message::CardShown(id.clone()));
        }
        send(&mut state, Message::Scrolled(300.0, 1..9));
        assert!(!state.thumbnails.loading.contains_key(&ids[0]));
        assert!(state.thumbnails.loading.contains_key(&ids[1]));
    }

    fn channel(n: u8) -> Channel {
        Channel {
            id: ChannelId::try_from(format!("UC{n:022}")).unwrap(),
            name: format!("Canal {n}"),
        }
    }

    #[test]
    fn el_canal_no_pisa_la_busqueda_y_se_puede_volver() {
        let mut state = with_results(page(&["aaaaaaaaaaa"], None));
        send(&mut state, Message::Scrolled(500.0, 0..1));
        send(&mut state, Message::OpenChannel(channel(1)));
        assert!(state.screen == Screen::Channel && state.scroll.offset == 0.0);
        send(&mut state, Message::OpenChannel(channel(2)));
        let late = Ok(page(&["bbbbbbbbbbb"], None));
        send(&mut state, Message::PageDone(Source::Channel, 1, late));
        assert!(
            matches!(state.channel_videos.results, Results::Loading),
            "la respuesta del canal anterior se ignora"
        );
        send(&mut state, Message::Back);
        assert!(state.screen == Screen::Search && state.scroll.offset == 500.0);
        assert_eq!(list(&state).videos.len(), 1);
    }

    #[test]
    fn suscribirse_mientras_cargan_las_novedades() {
        let mut state = State {
            subscriptions: Collection::in_memory(10),
            ..State::default()
        };
        send(&mut state, Message::Show(Screen::News));
        assert!(state.news.task.is_none(), "sin canales no se consulta");
        send(&mut state, Message::ToggleSubscription(channel(1)));
        send(&mut state, Message::RefreshNews(false));
        assert_eq!(state.news.request, 1);
        send(&mut state, Message::ToggleSubscription(channel(2)));
        send(&mut state, Message::RefreshNews(false));
        assert_eq!(state.news.request, 1, "una sola consulta a la vez");

        let videos = Ok(page(&["aaaaaaaaaaa"], None));
        send(
            &mut state,
            Message::NewsDone(1, vec![(channel(1).id, videos)]),
        );
        assert_eq!(state.news.videos().len(), 1);
        assert_eq!(state.news.request, 2, "ahora pide el canal nuevo");
        let failed = vec![(channel(2).id, Err(Error::Network))];
        send(&mut state, Message::NewsDone(2, failed));
        assert_eq!(state.news.videos().len(), 1, "el fallo no borra lo demás");
        assert!(state.news.task.is_none(), "no insiste solo");

        send(&mut state, Message::ToggleSubscription(channel(1)));
        assert!(state.news.videos().is_empty());
    }

    /// Maneja la aplicación entera, con sus tareas y procesos, pero sin ventana.
    mod completa {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        use std::time::{Duration, Instant};

        use iced::futures::channel::mpsc;
        use iced_test::emulator::{Event, Mode};
        use iced_test::{Emulator, Instruction};

        use super::application;
        use crate::error::Tool;
        use crate::services::CREATE_NO_WINDOW;
        use crate::services::tools::Tools;

        /// Sin una ventana de verdad, `mpv` abre la suya.
        const WATCHING: &str = "Se ve en la ventana de mpv.";
        // Iconos de los botones; ver `ui::icon`.
        const PAUSE: &str = "\u{f8ae}";
        const NEXT: &str = "\u{f8ad}";
        const BACK: &str = "\u{e72b}";
        const ADD: &str = "\u{e710}";
        const DONE: &str = "\u{e73e}";
        const STAR_ON: &str = "\u{e735}";

        struct App<P: iced::Program + 'static> {
            program: P,
            emulator: Emulator<P>,
            events: mpsc::Receiver<Event<P>>,
        }

        impl<P: iced::Program + 'static> App<P> {
            fn start(program: P) -> Self {
                let (sender, events) = mpsc::channel(100);
                // Tan alta que «Cargar más» queda a la vista sin desplazarse.
                let size = iced::Size::new(1100.0, 6000.0);
                let emulator = Emulator::new(sender, &program, Mode::Immediate, size);
                let mut app = Self {
                    program,
                    emulator,
                    events,
                };
                assert!(app.settle());
                app
            }

            /// Atiende las tareas hasta saber si la última instrucción funcionó.
            fn settle(&mut self) -> bool {
                loop {
                    match self.events.try_recv() {
                        Ok(Event::Action(action)) => self.emulator.perform(&self.program, action),
                        Ok(Event::Ready) => return true,
                        Ok(Event::Failed(_)) => return false,
                        Err(_) => std::thread::sleep(Duration::from_millis(10)),
                    }
                }
            }

            fn run(&mut self, line: &str) -> bool {
                let instruction = Instruction::parse(line).expect(line);
                self.emulator.run(&self.program, instruction);
                self.settle()
            }

            fn wait_for(&mut self, text: &str, seconds: u64) {
                let start = Instant::now();
                while !self.run(&format!("expect \"{text}\"")) {
                    let waited = start.elapsed();
                    assert!(waited < Duration::from_secs(seconds), "no aparece «{text}»");
                    std::thread::sleep(Duration::from_millis(100));
                }
                println!("«{text}» en {:.1?}", start.elapsed());
            }
        }

        /// Identificadores de los `mpv` abiertos por esta prueba.
        fn players() -> Vec<String> {
            let query = format!(
                "(Get-CimInstance Win32_Process -Filter \"ParentProcessId={} AND Name='mpv.exe'\").ProcessId",
                std::process::id()
            );
            let output = Command::new("powershell")
                .args(["-NoProfile", "-Command", &query])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .unwrap();
            String::from_utf8_lossy(&output.stdout)
                .split_whitespace()
                .map(str::to_owned)
                .collect()
        }

        /// Como pulsar la «X»: `taskkill` avisa a veces a otra ventana del proceso.
        fn close_window(process: &str) {
            const SCRIPT: &str = r#"
                Add-Type -Namespace W -Name U -MemberDefinition '
                    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string name, string title);
                    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
                    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr window, uint message, IntPtr w, IntPtr l);'
                $window = [IntPtr]::Zero
                do {
                    $window = [W.U]::FindWindowEx([IntPtr]::Zero, $window, 'mpv', [NullString]::Value)
                    if ($window -eq [IntPtr]::Zero) { exit 1 }
                    $owner = 0
                    [void][W.U]::GetWindowThreadProcessId($window, [ref]$owner)
                } until ($owner -eq $env:MPV_PID)
                [void][W.U]::PostMessage($window, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
            "#;
            let status = Command::new("powershell")
                .args(["-NoProfile", "-Command", SCRIPT])
                .env("MPV_PID", process)
                .creation_flags(CREATE_NO_WINDOW)
                .status();
            assert!(status.unwrap().success(), "no se encuentra la ventana");
        }

        #[test]
        #[ignore = "usa la red y abre mpv"]
        fn busca_reproduce_cambia_de_video_y_cierra() {
            let _turn = crate::services::player::ONE_MPV.blocking_lock();
            let data = std::env::temp_dir().join(format!("fastube-e2e-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&data);
            let mut app = App::start(application(Some(data.clone())));
            app.wait_for("¿Qué vemos hoy?", 5);
            assert!(app.run("click (400, 32)"));
            assert!(app.run("type \"rust in 100 secon\""));
            app.wait_for("rust in 100 seconds", 10);
            assert!(app.run("click \"rust in 100 seconds\""));
            app.wait_for("Rust in 100 Seconds", 15);
            app.wait_for("Cargar más", 1);
            assert!(app.run("click \"Cargar más\""));
            app.wait_for("Cargando más…", 1);
            app.wait_for("Cargar más", 15);

            assert!(app.run("click \"Rust in 100 Seconds\""));
            app.wait_for("Abriendo vídeo…", 1);
            app.wait_for("A continuación", 1);
            app.wait_for(WATCHING, 40);
            let first = players();
            assert_eq!(first.len(), 1);
            assert!(app.run(&format!("click \"{PAUSE}\"")));
            assert!(!app.run(&format!("expect \"{PAUSE}\"")), "en pausa");

            assert!(app.run(&format!("click \"{BACK}\"")));
            assert!(app.run("click \"Rust in 100 Seconds\""));
            app.wait_for("Abriendo vídeo…", 1);
            std::thread::sleep(Duration::from_secs(1));
            let second = players();
            assert_eq!(first, second, "es el mismo mpv");

            // Cola: el botón de la primera tarjeta, y al siguiente.
            assert!(app.run(&format!("click \"{BACK}\"")));
            assert!(app.run(&format!("click \"{ADD}\"")));
            app.wait_for(DONE, 1);
            assert!(app.run(&format!("click \"{NEXT}\"")));
            assert!(!app.run(&format!("expect \"{DONE}\"")), "cola vacía");
            app.wait_for("Abriendo vídeo…", 1);
            app.wait_for(WATCHING, 40);
            assert_eq!(first, players(), "sigue siendo el mismo mpv");

            // Cerrar `mpv` desde su ventana no deja nada colgado.
            close_window(&first[0]);
            let start = Instant::now();
            while app.run(&format!("expect \"{PAUSE}\"")) {
                assert!(start.elapsed() < Duration::from_secs(8), "sigue la barra");
                std::thread::sleep(Duration::from_millis(100));
            }
            assert!(players().is_empty());

            assert!(app.run("click \"Rust in 100 Seconds\""));
            app.wait_for("Abriendo vídeo…", 1);
            assert!(app.run("click \"Guardar\""));
            app.wait_for("En favoritos", 1);
            assert!(app.run("click \"Historial\""));
            app.wait_for("Visto hace un momento", 1);

            // Canal, suscripción y novedades.
            assert!(app.run("click \"Fireship\""));
            app.wait_for("Suscribirse", 1);
            app.wait_for("Cargar más", 15);
            assert!(app.run("click \"Cargar más\""));
            app.wait_for("Cargando más…", 1);
            app.wait_for("Cargar más", 15);
            assert!(app.run("click \"Suscribirse\""));
            app.wait_for("Cancelar suscripción", 1);
            assert!(app.run(&format!("click \"{BACK}\"")));
            app.wait_for("Visto hace un momento", 1);
            assert!(app.run("click \"Novedades\""));
            app.wait_for("Cargando novedades…", 1);
            app.wait_for("Actualizar", 15);
            assert!(!app.run("expect \"Tus canales no tienen vídeos.\""));

            // Ajustes: elegir a mano el mismo `mpv` que ya se usa.
            let mpv = Tools::detect().find(Tool::Mpv).unwrap();
            let escaped = mpv.display().to_string().escape_default().to_string();
            assert!(app.run("click \"Ajustes\""));
            app.wait_for(&format!("En uso: {escaped}"), 2);
            assert!(app.run("click \"Automática\""));
            assert!(app.run("type \"C:\\\\no-existe\""));
            assert!(app.run("click \"Usar\""));
            app.wait_for("El archivo tiene que ser mpv.exe.", 2);
            assert!(app.run("click \"C:\\\\no-existe\""));
            for _ in 0.."C:\\no-existe".len() {
                assert!(app.run("type backspace"));
            }
            assert!(app.run(&format!("type \"{escaped}\"")));
            assert!(app.run("click \"Usar\""));
            // Sin atender a la aplicación, no llegaría a guardarlo.
            let start = Instant::now();
            let config = loop {
                assert!(app.run("expect \"mpv\""));
                if let Ok(config) = std::fs::read_to_string(data.join("config.json")) {
                    break config;
                }
                assert!(start.elapsed() < Duration::from_secs(3), "no se guarda");
                std::thread::sleep(Duration::from_millis(100));
            };
            assert!(config.contains(&escaped), "{config}");

            drop(app);
            std::thread::sleep(Duration::from_secs(1));
            assert!(players().is_empty(), "mpv debe cerrarse con Fastube");

            // Otra sesión: todo sigue ahí.
            // Una de las suscripciones es de un canal que no existe.
            let file = data.join("subscriptions.json");
            let json = std::fs::read_to_string(&file).unwrap();
            let lost =
                r#"[{"channel":{"id":"UCaaaaaaaaaaaaaaaaaaaaaa","name":"Perdido"},"at":1},{"#;
            assert!(json.contains("Fireship"));
            std::fs::write(&file, json.replacen("[{", lost, 1)).unwrap();
            let mut app = App::start(application(Some(data.clone())));
            assert!(app.run("click \"Ajustes\""));
            app.wait_for(&format!("En uso: {escaped}"), 2);
            assert!(app.run("click \"Novedades\""));
            let problem = "No se pudo cargar «Perdido». Este canal ya no está disponible.";
            app.wait_for(problem, 15);
            assert!(!app.run("expect \"Tus canales no tienen vídeos.\""));
            assert!(app.run("click \"Perdido\""));
            app.wait_for("Este canal ya no está disponible.", 15);
            assert!(app.run("click \"Cancelar suscripción\""));
            app.wait_for("Suscribirse", 1);
            assert!(app.run("click \"Novedades\""));
            assert!(!app.run(&format!("expect \"{problem}\"")));
            assert!(app.run("click \"Fireship\""));
            app.wait_for("Cancelar suscripción", 1);
            app.wait_for("Cargar más", 15);

            assert!(app.run("click \"Historial\""));
            app.wait_for("Visto hace un momento", 1);
            assert!(app.run("click \"Favoritos\""));
            app.wait_for("Guardado hace un momento", 1);
            assert!(app.run(&format!("click \"{STAR_ON}\"")));
            app.wait_for("Pulsa la estrella de un vídeo para guardarlo aquí.", 1);
            assert!(app.run("click \"Historial\""));
            assert!(app.run("click \"Borrar historial\""));
            app.wait_for("Borrar todo", 1);
            assert!(app.run("click \"Borrar todo\""));
            app.wait_for("Los vídeos que veas aparecerán aquí.", 1);
            drop(app);
            let _ = std::fs::remove_dir_all(&data);
        }
    }
}

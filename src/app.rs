use std::collections::{HashMap, HashSet, VecDeque};
use std::num::NonZeroUsize;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

use iced::futures::channel::mpsc::{UnboundedSender, unbounded};
use iced::widget::image::Handle as Picture;
use iced::widget::scrollable::AbsoluteOffset;
use iced::widget::{
    button, center, column, container, operation, row, space, stack, text, text_input,
};
use iced::{Center, Element, Event, Fill, Task, clipboard, event, keyboard, task, window};
use lru::LruCache;

use crate::error::{Error, Tool};
use crate::models::{Channel, ChannelId, Config, Saved, Subscription, Video, VideoId, time_ago};
use crate::services::player::{Command, Load, Quality};
use crate::services::resolver::Resolver;
use crate::services::youtube::Page;
use crate::services::{player, thumbnails, tools, youtube};
use crate::storage::{self, Collection, Entry};
use crate::ui::player_bar::player_bar;
use crate::ui::settings::{Program, settings};
use crate::ui::sidebar::sidebar;
use crate::ui::suggestions::suggestions;
use crate::ui::theme;
use crate::ui::video_card::Card;
use crate::ui::video_grid::{LIST, video_grid};
use news::News;

#[cfg(feature = "medir")]
pub mod medir;
mod news;

/// Píxeles RGBA; los genera `assets/icon.ps1`.
const ICON: &[u8] = include_bytes!("../assets/icon.rgba");
const ICON_SIDE: u32 = 64;
const SEARCH_INPUT: &str = "search";
const PAGE_PADDING: f32 = 16.0;
const HEADER_HEIGHT: f32 = 42.0;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Screen {
    #[default]
    Search,
    News,
    Favorites,
    History,
    Settings,
    /// Los vídeos de un canal; se llega desde una tarjeta o una suscripción.
    Channel,
}

impl Screen {
    pub fn name(self) -> &'static str {
        match self {
            Self::Search => "Buscar",
            Self::News => "Novedades",
            Self::Favorites => "Favoritos",
            Self::History => "Historial",
            Self::Settings => "Ajustes",
            Self::Channel => "Canal",
        }
    }
}

#[derive(Default)]
struct State {
    screen: Screen,
    history: Collection<Saved>,
    favorites: Collection<Saved>,
    subscriptions: Collection<Subscription>,
    config: Config,
    /// Donde se guarda `config`.
    config_file: Collection<Config>,
    /// En el orden de [`Tool::ALL`].
    programs: [Program; 3],
    /// Se ha pedido borrar el historial y falta confirmarlo.
    confirm_clear: bool,
    /// Problemas al leer o guardar los datos.
    notices: Vec<String>,
    query: String,
    /// Último texto buscado, para reintentar aunque se haya editado el campo.
    submitted: String,
    search: Listing,
    channel: Option<Channel>,
    channel_videos: Listing,
    /// Pantalla a la que se vuelve desde la de canal.
    back: Screen,
    news: News,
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
    /// Número del último vídeo pedido a `mpv`.
    load_id: u64,
    /// Vídeos que se verán a continuación.
    queue: VecDeque<Video>,
    show_queue: bool,
}

/// De dónde sale una lista de vídeos que se pide por páginas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Search,
    Channel,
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

struct Player {
    commands: UnboundedSender<Command>,
    _task: task::Handle,
}

pub struct Playback {
    pub video: Video,
    load: u64,
    /// Segundo en el que se pidió empezar.
    start: u32,
    pub state: PlaybackState,
    /// Segundo elegido mientras se arrastra la barra de progreso.
    pub seeking: Option<u32>,
}

pub enum PlaybackState {
    Opening,
    Playing(player::Status),
    Failed(Error),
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
    ToggleSubscription(Channel),
    /// Reintenta los canales que fallaron y, si es `true`, actualiza todos.
    RefreshNews(bool),
    NewsDone(u64, Vec<(ChannelId, Result<Page, Error>)>),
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
    Play(Video),
    /// Pasa al siguiente de la cola.
    PlayNext,
    Player(u64, player::Event),
    TogglePause,
    /// Se está arrastrando la barra de progreso.
    Seeking(u32),
    SeekReleased,
    QualityChosen(Quality),
    /// Qué programas se han encontrado, en el orden de [`Tool::ALL`].
    ProgramsFound(Vec<Result<PathBuf, Error>>),
    PathWritten(Tool, String),
    PathSubmitted(Tool),
    /// Vuelve a buscar el programa por su cuenta.
    PathCleared(Tool),
    PathChecked(Tool, Result<Option<PathBuf>, String>),
    CopyInstallCommand(Tool),
    ToggleQueued(Video),
    ClearQueue,
    ShowQueue(bool),
}

pub fn run() -> iced::Result {
    application(storage::data_dir()).run()
}

/// `data` es la carpeta de los datos del usuario; sin ella no se guarda nada.
fn application(
    data: Option<PathBuf>,
) -> iced::Application<impl iced::Program<State = State, Message = Message>> {
    iced::application(move || boot(data.as_deref()), update, view)
        .title("Fastube")
        .theme(|_: &State| theme::fastube())
        .style(|state, theme| theme::page(theme, state.scroll.repaint))
        .subscription(subscription)
        .window(window::Settings {
            size: iced::Size::new(1100.0, 720.0),
            icon: window::icon::from_rgba(ICON.to_vec(), ICON_SIDE, ICON_SIDE).ok(),
            ..window::Settings::default()
        })
        // Antes de salir se guarda lo que falte.
        .exit_on_close_request(false)
}

fn boot(data: Option<&Path>) -> (State, Task<Message>) {
    let state = match data {
        Some(dir) => {
            let (history, history_notice) = Collection::open(dir, "history", MAX_HISTORY);
            let (favorites, favorites_notice) = Collection::open(dir, "favorites", MAX_FAVORITES);
            let (subscriptions, subscriptions_notice) =
                Collection::open(dir, "subscriptions", MAX_SUBSCRIPTIONS);
            let (config_file, config_notice) = Collection::open(dir, "config", 1);
            let config: Config = config_file.items().first().cloned().unwrap_or_default();
            tools::use_paths(config.programs.clone());
            State {
                config,
                config_file,
                history,
                favorites,
                subscriptions,
                notices: [
                    config_notice,
                    history_notice,
                    favorites_notice,
                    subscriptions_notice,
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
    let tasks = Task::batch([
        operation::focus(SEARCH_INPUT),
        Task::future(thumbnails::prune()).discard(),
    ]);
    (state, tasks)
}

fn subscription(state: &State) -> iced::Subscription<Message> {
    let close = window::close_requests().map(|_| Message::CloseRequested);
    if state.suggestions.is_empty() {
        return close;
    }
    let escape = event::listen_with(|event, _status, _window| match event {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(keyboard::key::Named::Escape),
            ..
        }) => Some(Message::SuggestionsDismissed),
        _ => None,
    });
    iced::Subscription::batch([close, escape])
}

fn update(state: &mut State, message: Message) -> Task<Message> {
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
            save(&state.history)
        }
        Message::AskClearHistory(ask) => {
            state.confirm_clear = ask;
            Task::none()
        }
        Message::ClearHistory => {
            state.confirm_clear = false;
            state.history.clear();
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
            // Aquí sí se espera al disco: después ya no habrá otra ocasión.
            flush(&state.history);
            flush(&state.favorites);
            flush(&state.subscriptions);
            flush(&state.config_file);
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
            // Escape también quita el foco, y lo normal es seguir escribiendo.
            operation::focus(SEARCH_INPUT)
        }
        Message::SuggestionChosen(suggestion) => {
            state.query = suggestion;
            submit(state)
        }
        Message::Search => submit(state),
        Message::Retry(source) => load(state, source),
        Message::PageDone(source, request, result) => {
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
            prepare_player(state)
        }
        Message::LoadMore(source) => load_more(state, source),
        Message::MoreDone(source, request, result) => {
            let listing = state.listing(source);
            if request == listing.request
                && let Results::Loaded(list) = &mut listing.results
            {
                listing.task = None;
                match result {
                    Ok(page) => {
                        let new = without_repeated(&list.videos, page.videos);
                        list.videos.extend(new);
                        list.next = page.next;
                        list.more = More::Idle;
                    }
                    Err(error) => list.more = More::Failed(error),
                }
            }
            Task::none()
        }
        Message::OpenChannel(channel) => open_channel(state, channel),
        Message::ToggleSubscription(channel) => {
            if state.subscriptions.contains(&channel.id) {
                state.subscriptions.remove(&channel.id);
                state.news.merge(state.subscriptions.items());
            } else {
                let at = storage::now();
                state.subscriptions.put(Subscription { channel, at });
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
            let subscriptions = state.subscriptions.items();
            state.news.receive(results, subscriptions, storage::now());
            // Puede haber suscripciones nuevas desde que se preguntó.
            Task::batch([ask_news(state), prepare_player(state)])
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
        Message::CardShown(id) => load_thumbnail(state, id),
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
        Message::Play(video) => play(state, video, 0),
        Message::PlayNext => play_next(state),
        Message::Player(id, event) if id == state.player_id => player_event(state, event),
        Message::Player(..) => Task::none(),
        Message::TogglePause => {
            if let Some(status) = state.playing() {
                status.paused = !status.paused;
                let paused = status.paused;
                state.tell(Command::Pause(paused));
            }
            Task::none()
        }
        Message::Seeking(second) => {
            if let Some(playback) = &mut state.playback {
                playback.seeking = Some(second);
            }
            Task::none()
        }
        Message::SeekReleased => {
            let second = state.playback.as_mut().and_then(|p| p.seeking.take());
            if let (Some(second), Some(status)) = (second, state.playing()) {
                // Sin esperar a `mpv`, para que la barra no vuelva atrás.
                status.position = second;
                state.tell(Command::Seek(second));
            }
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
                Some((video, start)) => play(state, video, start),
                None => prepare_player(state),
            };
            Task::batch([saved, next])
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
        Message::ToggleQueued(video) => {
            let total = state.queue.len();
            state.queue.retain(|queued| queued.id != video.id);
            if state.queue.len() == total {
                state.queue.push_back(video);
            }
            prepare_next(state)
        }
        Message::ClearQueue => {
            state.queue.clear();
            Task::none()
        }
        Message::ShowQueue(show) => {
            state.show_queue = show;
            Task::none()
        }
    }
}

impl State {
    fn program(&mut self, tool: Tool) -> &mut Program {
        let index = Tool::ALL.iter().position(|other| *other == tool);
        &mut self.programs[index.unwrap_or_default()]
    }

    fn playing(&mut self) -> Option<&mut player::Status> {
        match &mut self.playback.as_mut()?.state {
            PlaybackState::Playing(status) => Some(status),
            _ => None,
        }
    }

    /// Devuelve `false` si no hay ningún `mpv` que pueda recibirla.
    fn tell(&self, command: Command) -> bool {
        self.player
            .as_ref()
            .is_some_and(|player| player.commands.unbounded_send(command).is_ok())
    }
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

/// Reproduce el vídeo en el `mpv` abierto, o abre uno.
fn play(state: &mut State, video: Video, start: u32) -> Task<Message> {
    state.load_id += 1;
    let load = Load::new(state.load_id, &video, state.config.quality, start);
    state.playback = Some(Playback {
        video,
        load: state.load_id,
        start,
        state: PlaybackState::Opening,
        seeking: None,
    });
    let load = Command::Load(load);
    if state.tell(load.clone()) {
        return Task::none();
    }
    let (commands, receiver) = unbounded();
    // El otro extremo está justo encima: no puede fallar.
    let _ = commands.unbounded_send(load);
    state.player_id += 1;
    let id = state.player_id;
    let (task, handle) = Task::run(
        player::open(receiver, state.resolver.clone()),
        move |event| Message::Player(id, event),
    )
    .abortable();
    state.player = Some(Player {
        commands,
        _task: handle.abort_on_drop(),
    });
    task
}

/// Si hay vídeos a la vista, adelanta el arranque de `yt-dlp`.
fn prepare_player(state: &State) -> Task<Message> {
    if videos(state).is_empty() {
        return Task::none();
    }
    Task::future(state.resolver.clone().warm(state.config.quality)).discard()
}

/// Consulta el siguiente de la cola mientras se ve el actual.
fn prepare_next(state: &mut State) -> Task<Message> {
    let quality = state.config.quality;
    let resolver = state.resolver.clone();
    match state.queue.front() {
        Some(video) if video.duration_s.is_some() => {
            let id = video.id.clone();
            if state.playing().is_none() {
                return Task::none();
            }
            Task::future(resolver.resolve(id, quality)).discard()
        }
        _ => Task::none(),
    }
}

fn play_next(state: &mut State) -> Task<Message> {
    match state.queue.pop_front() {
        Some(video) => play(state, video, 0),
        None => {
            state.player = None;
            state.playback = None;
            Task::none()
        }
    }
}

fn player_event(state: &mut State, event: player::Event) -> Task<Message> {
    let Some(playback) = &mut state.playback else {
        return Task::none();
    };
    match event {
        player::Event::Playing(load) if load == playback.load => {
            playback.state = PlaybackState::Playing(player::Status {
                position: playback.start,
                ..player::Status::default()
            });
            let saved = Saved::new(&playback.video, storage::now());
            state.history.put(saved);
            Task::batch([save(&state.history), prepare_next(state)])
        }
        player::Event::Status(load, status) if load == playback.load => {
            playback.state = PlaybackState::Playing(status);
            Task::none()
        }
        player::Event::Ended(load, result) if load == playback.load => match result {
            Ok(()) => play_next(state),
            Err(error) => {
                playback.state = PlaybackState::Failed(error);
                state.player = None;
                Task::none()
            }
        },
        player::Event::Closed(result) => {
            state.player = None;
            match result {
                Ok(()) => state.playback = None,
                Err(error) => playback.state = PlaybackState::Failed(error),
            }
            Task::none()
        }
        // De un vídeo anterior.
        _ => Task::none(),
    }
}

fn show(state: &mut State, screen: Screen) -> Task<Message> {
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
        Screen::Search => Task::batch([scroll, operation::focus(SEARCH_INPUT)]),
        Screen::News => Task::batch([scroll, refresh_news(state)]),
        Screen::Settings => {
            for tool in Tool::ALL {
                write_path(state, tool);
            }
            Task::batch([scroll, find_programs()])
        }
        _ => scroll,
    }
}

fn open_channel(state: &mut State, channel: Channel) -> Task<Message> {
    if state.screen == Screen::Channel {
        if state.channel.as_ref() == Some(&channel) {
            return Task::none();
        }
    } else {
        state.back = state.screen;
    }
    state.channel = Some(channel);
    state.scroll.saved.remove(&Screen::Channel);
    let shown = show(state, Screen::Channel);
    Task::batch([shown, load(state, Source::Channel)])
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
    state.submitted = query;
    load(state, Source::Search)
}

/// Pide la primera página.
fn load(state: &mut State, source: Source) -> Task<Message> {
    close_suggestions(state);
    state.thumbnails.loading.clear();
    state.scroll.offset = 0.0;
    state.scroll.moving = None;
    let request = state.listing(source).request + 1;
    let done = move |result| Message::PageDone(source, request, result);
    let task = match (source, &state.channel) {
        (Source::Search, _) => Task::perform(youtube::search(state.submitted.clone()), done),
        (Source::Channel, Some(channel)) => Task::perform(youtube::channel(channel.clone()), done),
        (Source::Channel, None) => return Task::none(),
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
    let channel = state.channel.clone();
    let listing = state.listing(source);
    let Results::Loaded(list) = &mut listing.results else {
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
    let task = match (source, channel) {
        (Source::Search, _) => Task::perform(youtube::search_more(token), done),
        (Source::Channel, Some(channel)) => {
            Task::perform(youtube::channel_more(channel, token), done)
        }
        (Source::Channel, None) => return Task::none(),
    };
    list.more = More::Loading;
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
    let videos = videos(state);
    let Some(url) = videos
        .iter()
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
        Screen::Search => loaded(&state.search),
        Screen::Channel => loaded(&state.channel_videos),
        Screen::News => state.news.videos().iter().collect(),
        Screen::Favorites => saved(&state.favorites),
        Screen::History => saved(&state.history),
        Screen::Settings => Vec::new(),
    }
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

fn view(state: &State) -> Element<'_, Message> {
    let main = match state.screen {
        Screen::Search => search_screen(state),
        Screen::News => news_screen(state),
        Screen::Channel => channel_screen(state),
        Screen::Favorites => favorites_screen(state),
        Screen::History => history_screen(state),
        Screen::Settings => settings_screen(state),
    };
    let mut page = column![main];
    if state.playback.is_some() || !state.queue.is_empty() {
        page = page.push(bar(player_bar(
            state.playback.as_ref(),
            &state.queue,
            state.show_queue,
            state.config.quality,
        )));
    }
    if !state.notices.is_empty() {
        let notice = row![
            text(state.notices.join("\n"))
                .size(14)
                .wrapping(text::Wrapping::WordOrGlyph)
                .width(Fill),
            button("Entendido").on_press(Message::NoticeClosed),
        ]
        .spacing(16)
        .align_y(Center);
        page = page.push(bar(notice.into()));
    }
    let channel = state
        .channel
        .as_ref()
        .filter(|_| state.screen == Screen::Channel);
    row![
        sidebar(state.screen, state.subscriptions.items(), channel),
        page
    ]
    .into()
}

/// Panel fijo al pie de la ventana.
fn bar(content: Element<'_, Message>) -> Element<'_, Message> {
    let panel = container(content)
        .style(theme::panel)
        .padding(12)
        .width(Fill);
    container(panel)
        .padding(iced::Padding {
            top: 0.0,
            right: PAGE_PADDING,
            bottom: PAGE_PADDING,
            left: PAGE_PADDING,
        })
        .into()
}

fn search_screen(state: &State) -> Element<'_, Message> {
    let search_bar = row![
        text_input("Buscar en YouTube", &state.query)
            .id(SEARCH_INPUT)
            .on_input(Message::QueryChanged)
            .on_submit(Message::Search)
            .padding(10),
        button("Buscar")
            .padding(10)
            .on_press_maybe((!state.query.trim().is_empty()).then_some(Message::Search)),
    ]
    .spacing(8)
    .height(HEADER_HEIGHT);

    // La segunda capa existe siempre: si no, el campo perdería el foco al salir.
    stack![
        screen(search_bar.into(), results(state, Source::Search)),
        suggestions(&state.suggestions, PAGE_PADDING, HEADER_HEIGHT)
    ]
    .into()
}

fn channel_screen(state: &State) -> Element<'_, Message> {
    let Some(channel) = &state.channel else {
        return hint("Elige un canal.".to_owned());
    };
    let subscribe = if state.subscriptions.contains(&channel.id) {
        button("Cancelar suscripción").style(theme::outlined)
    } else {
        button("Suscribirse")
    };
    let header = row![
        button("←")
            .style(theme::plain)
            .on_press(Message::Show(state.back)),
        // El alto de una línea oculta lo que sobre de un nombre muy largo.
        text(&channel.name)
            .size(22)
            .line_height(1.3)
            .height(28)
            .wrapping(text::Wrapping::WordOrGlyph)
            .width(Fill),
        subscribe.on_press_with(|| Message::ToggleSubscription(channel.clone())),
    ]
    .spacing(10)
    .height(HEADER_HEIGHT)
    .align_y(Center);
    screen(header.into(), results(state, Source::Channel))
}

fn news_screen(state: &State) -> Element<'_, Message> {
    let videos = state.news.videos();
    let subscriptions = state.subscriptions.items();
    let loading = state.news.task.is_some();
    let mut header = row![title(Screen::News, videos.len())]
        .spacing(8)
        .align_y(Center);
    if loading {
        header = header.push(text("Actualizando…").style(theme::muted));
    } else if !subscriptions.is_empty() {
        header = header.push(
            button("Actualizar")
                .style(theme::plain)
                .on_press(Message::RefreshNews(true)),
        );
    }
    let header = header.height(HEADER_HEIGHT).into();

    let problem = state.news.problem(subscriptions).map(|problem| {
        row![
            text(problem).size(14).style(text::danger).width(Fill),
            button("Reintentar").on_press_maybe((!loading).then_some(Message::RefreshNews(false))),
        ]
        .spacing(16)
        .align_y(Center)
    });
    let content = if subscriptions.is_empty() {
        hint("Suscríbete a un canal desde su página para ver aquí sus vídeos.".to_owned())
    } else if !videos.is_empty() {
        video_grid(
            videos.len(),
            state.scroll.offset,
            |index| card(state, &videos[index], videos[index].details()),
            || space().height(8).into(),
        )
    } else if loading {
        hint("Cargando novedades…".to_owned())
    } else if problem.is_some() {
        space().height(Fill).into()
    } else {
        hint("Tus canales no tienen vídeos.".to_owned())
    };
    let content = match problem {
        Some(problem) => column![problem, content].spacing(12).into(),
        None => content,
    };
    screen(header, content)
}

fn favorites_screen(state: &State) -> Element<'_, Message> {
    let content = if state.favorites.items().is_empty() {
        hint("Pulsa la estrella de un vídeo para guardarlo aquí.".to_owned())
    } else {
        saved_grid(state, state.favorites.items(), "Guardado")
    };
    screen(
        title(Screen::Favorites, state.favorites.items().len()),
        content,
    )
}

fn history_screen(state: &State) -> Element<'_, Message> {
    let total = state.history.items().len();
    let mut header = row![title(Screen::History, total)]
        .spacing(8)
        .align_y(Center);
    if state.confirm_clear {
        header = header
            .push(text("¿Borrar todo el historial? No se puede deshacer."))
            .push(
                button("Borrar todo")
                    .style(button::danger)
                    .on_press(Message::ClearHistory),
            )
            .push(
                button("Cancelar")
                    .style(theme::plain)
                    .on_press(Message::AskClearHistory(false)),
            );
    } else if total > 0 {
        header = header.push(
            button("Borrar historial")
                .style(theme::plain)
                .on_press(Message::AskClearHistory(true)),
        );
    }
    let content = if total == 0 {
        hint("Los vídeos que veas aparecerán aquí.".to_owned())
    } else {
        saved_grid(state, state.history.items(), "Visto")
    };
    screen(header.height(HEADER_HEIGHT).into(), content)
}

fn settings_screen(state: &State) -> Element<'_, Message> {
    let title = container(text(Screen::Settings.name()).size(22))
        .height(HEADER_HEIGHT)
        .align_y(Center);
    screen(title.into(), settings(&state.config, &state.programs))
}

fn screen<'a>(header: Element<'a, Message>, content: Element<'a, Message>) -> Element<'a, Message> {
    column![header, content]
        .spacing(12)
        .padding(PAGE_PADDING)
        .into()
}

fn title<'a>(screen: Screen, total: usize) -> Element<'a, Message> {
    row![
        text(screen.name()).size(22),
        text(total.to_string()).size(15).style(theme::muted),
        space().width(Fill)
    ]
    .spacing(10)
    .height(HEADER_HEIGHT)
    .align_y(Center)
    .into()
}

fn hint<'a>(content: String) -> Element<'a, Message> {
    center(text(content).style(theme::muted)).into()
}

fn saved_grid<'a>(state: &'a State, items: &'a [Saved], verb: &'a str) -> Element<'a, Message> {
    let now = storage::now();
    video_grid(
        items.len(),
        state.scroll.offset,
        move |index| {
            let saved = &items[index];
            let details = format!("{verb} {}", time_ago(now.saturating_sub(saved.at)));
            card(state, &saved.video, details)
        },
        || space().height(8).into(),
    )
}

fn card<'a>(state: &'a State, video: &'a Video, details: String) -> Card<'a> {
    Card {
        video,
        thumbnail: state.thumbnails.ready.peek(&video.id),
        details,
        favorite: state.favorites.contains(&video.id),
        queued: state.queue.iter().any(|queued| queued.id == video.id),
        removable: state.screen == Screen::History,
        moving: state.scroll.moving.is_some(),
    }
}

fn results(state: &State, source: Source) -> Element<'_, Message> {
    let listing = match source {
        Source::Search => &state.search,
        Source::Channel => &state.channel_videos,
    };
    match (&listing.results, source) {
        (Results::Idle, _) => hint("Busca un vídeo para empezar.".to_owned()),
        (Results::Loading, Source::Search) => hint(format!("Buscando «{}»…", state.submitted)),
        (Results::Loading, Source::Channel) => hint("Cargando vídeos…".to_owned()),
        (Results::Failed(error), _) => center(
            column![
                text(error.to_string()).center(),
                button("Reintentar").on_press(Message::Retry(source)),
            ]
            .spacing(12)
            .align_x(Center),
        )
        .into(),
        (Results::Loaded(list), _) if !list.videos.is_empty() => video_grid(
            list.videos.len(),
            state.scroll.offset,
            |index| card(state, &list.videos[index], list.videos[index].details()),
            move || load_more_footer(list, source),
        ),
        (Results::Loaded(_), Source::Search) => {
            hint(format!("Sin resultados para «{}».", state.submitted))
        }
        (Results::Loaded(_), Source::Channel) => hint("Este canal no tiene vídeos.".to_owned()),
    }
}

fn load_more_footer(list: &List, source: Source) -> Element<'_, Message> {
    let content: Element<'_, Message> = match &list.more {
        _ if list.next.is_none() => text("No hay más vídeos.").style(theme::muted).into(),
        More::Idle => button("Cargar más")
            .padding(10)
            .on_press(Message::LoadMore(source))
            .into(),
        More::Loading => text("Cargando más…").style(theme::muted).into(),
        More::Failed(error) => column![
            text(error.to_string()).center().style(text::danger),
            button("Reintentar").on_press(Message::LoadMore(source)),
        ]
        .spacing(8)
        .align_x(Center)
        .into(),
    };
    container(content).center_x(Fill).padding(16).into()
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
        assert_eq!(state.queue.len(), 1);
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
        assert_eq!(state.queue.len(), 2, "la segunda vez lo quita");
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
        send(&mut state, Message::Scrolled(25.0, 0..1));
        assert!(state.scroll.repaint && state.scroll.moving.is_some());
        send(&mut state, Message::Scrolled(25.0, 0..1));
        assert!(state.scroll.repaint, "un aviso repetido no repinta");
        send(&mut state, Message::ScrollStopped);
        assert!(!state.scroll.repaint && state.scroll.moving.is_none());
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
        let back = state.back;
        send(&mut state, Message::Show(back));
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
            assert!(app.run("click (300, 36)"));
            assert!(app.run("type \"rust in 100 secon\""));
            app.wait_for("rust in 100 seconds", 10);
            assert!(app.run("click \"rust in 100 seconds\""));
            app.wait_for("Rust in 100 Seconds", 15);
            app.wait_for("Cargar más", 1);
            assert!(app.run("click \"Cargar más\""));
            app.wait_for("Cargando más…", 1);
            app.wait_for("Cargar más", 15);

            assert!(app.run("click \"Rust in 100 Seconds\""));
            app.wait_for("Abriendo vídeo… Puede tardar unos segundos.", 1);
            app.wait_for("Pausar", 40);
            app.wait_for("Reproduciendo", 1);
            let first = players();
            assert_eq!(first.len(), 1);
            assert!(app.run("click \"Pausar\""));
            app.wait_for("En pausa", 1);
            app.wait_for("Seguir", 1);

            assert!(app.run("click \"Rust in 100 Seconds\""));
            app.wait_for("Abriendo vídeo… Puede tardar unos segundos.", 1);
            std::thread::sleep(Duration::from_secs(1));
            let second = players();
            assert_eq!(first, second, "es el mismo mpv");

            // Cola: el botón de la primera tarjeta, y al siguiente.
            assert!(app.run("click \"+\""));
            app.wait_for("Cola (1)", 1);
            assert!(app.run("click \"Cola (1)\""));
            app.wait_for("Vaciar", 1);
            assert!(app.run("click \"Siguiente\""));
            app.wait_for("Cola (0)", 1);
            app.wait_for("Pausar", 40);
            assert_eq!(first, players(), "sigue siendo el mismo mpv");

            // Cerrar `mpv` desde su ventana no deja nada colgado.
            close_window(&first[0]);
            let start = Instant::now();
            while app.run("expect \"Pausar\"") {
                assert!(start.elapsed() < Duration::from_secs(8), "sigue la barra");
                std::thread::sleep(Duration::from_millis(100));
            }
            assert!(players().is_empty());
            assert!(app.run("click \"Rust in 100 Seconds\""));
            app.wait_for("Abriendo vídeo… Puede tardar unos segundos.", 1);

            assert!(app.run("click \"☆\""));
            app.wait_for("★", 1);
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
            assert!(app.run("click \"←\""));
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
            assert!(app.run("click (480, 310)"));
            assert!(app.run("type \"C:\\\\no-existe\""));
            assert!(app.run("click \"Usar\""));
            app.wait_for("El archivo tiene que ser mpv.exe.", 2);
            assert!(app.run("click (480, 310)"));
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
            assert!(app.run("click \"★\""));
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

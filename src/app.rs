use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Duration;

use iced::widget::image::Handle as Picture;
use iced::widget::scrollable::AbsoluteOffset;
use iced::widget::{
    button, center, column, container, operation, row, space, stack, text, text_input,
};
use iced::{Center, Element, Event, Fill, Subscription, Task, event, keyboard, task, window};
use lru::LruCache;

use crate::error::Error;
use crate::models::{Saved, Video, VideoId, time_ago};
use crate::services::youtube::Page;
use crate::services::{player, thumbnails, youtube};
use crate::storage::{self, Collection};
use crate::ui::sidebar::sidebar;
use crate::ui::suggestions::suggestions;
use crate::ui::theme;
use crate::ui::video_card::Card;
use crate::ui::video_grid::{LIST, video_grid};

#[cfg(feature = "medir")]
pub mod medir;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Screen {
    #[default]
    Search,
    Favorites,
    History,
}

impl Screen {
    pub fn name(self) -> &'static str {
        match self {
            Self::Search => "Buscar",
            Self::Favorites => "Favoritos",
            Self::History => "Historial",
        }
    }
}

#[derive(Default)]
struct State {
    screen: Screen,
    history: Collection,
    favorites: Collection,
    /// Se ha pedido borrar el historial y falta confirmarlo.
    confirm_clear: bool,
    /// Problemas al leer o guardar los datos.
    notices: Vec<String>,
    query: String,
    /// Último texto buscado, para reintentar aunque se haya editado el campo.
    submitted: String,
    results: Results,
    /// Número de la última búsqueda; las respuestas con otro número se ignoran.
    search_id: u64,
    /// Al sustituirlas se cancela la tarea y se cierra su proceso.
    search_task: Option<task::Handle>,
    suggestions: Vec<String>,
    suggest_task: Option<task::Handle>,
    thumbnails: Thumbnails,
    scroll: Scroll,
    playback: Option<Playback>,
    play_id: u64,
    play_task: Option<task::Handle>,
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

struct Playback {
    video: Video,
    status: PlaybackStatus,
}

enum PlaybackStatus {
    Opening,
    Playing,
    Failed(Error),
}

#[derive(Debug, Clone)]
pub enum Message {
    Show(Screen),
    QueryChanged(String),
    Search,
    Retry,
    SearchDone(u64, Result<Page, Error>),
    LoadMore,
    MoreDone(u64, Result<Page, Error>),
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
    Player(u64, player::Event),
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
        .window_size((1100.0, 720.0))
        // Antes de salir se guarda lo que falte.
        .exit_on_close_request(false)
}

fn boot(data: Option<&Path>) -> (State, Task<Message>) {
    let state = match data {
        Some(dir) => {
            let (history, history_notice) = Collection::open(dir, "history", MAX_HISTORY);
            let (favorites, favorites_notice) = Collection::open(dir, "favorites", MAX_FAVORITES);
            State {
                history,
                favorites,
                notices: [history_notice, favorites_notice]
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

fn subscription(state: &State) -> Subscription<Message> {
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
    Subscription::batch([close, escape])
}

fn update(state: &mut State, message: Message) -> Task<Message> {
    match message {
        Message::Show(screen) => show(state, screen),
        Message::ToggleFavorite(video) => {
            if state.favorites.contains(&video.id) {
                state.favorites.remove(&video.id);
            } else {
                state.favorites.put(&video, storage::now());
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
            for save in [&state.history, &state.favorites]
                .into_iter()
                .filter_map(Collection::pending)
            {
                let _ = save.run();
            }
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
        Message::Retry => search(state),
        Message::SearchDone(id, result) => {
            if id == state.search_id {
                state.search_task = None;
                state.results = match result {
                    Ok(page) => Results::Loaded(List {
                        videos: without_repeated(&[], page.videos),
                        next: page.next,
                        more: More::Idle,
                    }),
                    Err(error) => Results::Failed(error),
                };
            }
            Task::none()
        }
        Message::LoadMore => load_more(state),
        Message::MoreDone(id, result) => {
            if id == state.search_id
                && let Results::Loaded(list) = &mut state.results
            {
                state.search_task = None;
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
        Message::Play(video) => {
            state.play_id += 1;
            let id = state.play_id;
            let (task, handle) = Task::run(player::play(video.id.clone()), move |event| {
                Message::Player(id, event)
            })
            .abortable();
            state.play_task = Some(handle.abort_on_drop());
            state.playback = Some(Playback {
                video,
                status: PlaybackStatus::Opening,
            });
            task
        }
        Message::Player(id, event) => {
            if id == state.play_id
                && let Some(playback) = &mut state.playback
            {
                match event {
                    player::Event::Playing => {
                        playback.status = PlaybackStatus::Playing;
                        state.history.put(&playback.video, storage::now());
                        return save(&state.history);
                    }
                    player::Event::Closed(Ok(())) => state.playback = None,
                    player::Event::Closed(Err(error)) => {
                        playback.status = PlaybackStatus::Failed(error);
                    }
                }
            }
            Task::none()
        }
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
    let scroll = operation::scroll_to(LIST, offset);
    if screen == Screen::Search {
        Task::batch([scroll, operation::focus(SEARCH_INPUT)])
    } else {
        scroll
    }
}

/// Guarda los cambios en otro hilo.
fn save(collection: &Collection) -> Task<Message> {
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
    search(state)
}

fn search(state: &mut State) -> Task<Message> {
    close_suggestions(state);
    state.thumbnails.loading.clear();
    state.search_id += 1;
    let id = state.search_id;
    let (task, handle) = Task::perform(youtube::search(state.submitted.clone()), move |result| {
        Message::SearchDone(id, result)
    })
    .abortable();
    state.search_task = Some(handle.abort_on_drop());
    state.results = Results::Loading;
    state.scroll.offset = 0.0;
    state.scroll.moving = None;
    task
}

fn load_more(state: &mut State) -> Task<Message> {
    let Results::Loaded(list) = &mut state.results else {
        return Task::none();
    };
    let Some(token) = list.next.clone() else {
        return Task::none();
    };
    if matches!(list.more, More::Loading) {
        return Task::none();
    }
    list.more = More::Loading;
    let id = state.search_id;
    let (task, handle) = Task::perform(youtube::search_more(token), move |result| {
        Message::MoreDone(id, result)
    })
    .abortable();
    state.search_task = Some(handle.abort_on_drop());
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
    fn saved(collection: &Collection) -> Vec<&Video> {
        let items = collection.items().iter();
        items.map(|saved| &saved.video).collect()
    }
    match (state.screen, &state.results) {
        (Screen::Search, Results::Loaded(list)) => list.videos.iter().collect(),
        (Screen::Search, _) => Vec::new(),
        (Screen::Favorites, _) => saved(&state.favorites),
        (Screen::History, _) => saved(&state.history),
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
        Screen::Favorites => favorites_screen(state),
        Screen::History => history_screen(state),
    };
    let mut page = column![main];
    if let Some(playback) = &state.playback {
        page = page.push(bar(playback_bar(playback)));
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
    row![sidebar(state.screen), page].into()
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
        screen(search_bar.into(), results(state)),
        suggestions(&state.suggestions, PAGE_PADDING, HEADER_HEIGHT)
    ]
    .into()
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
        removable: state.screen == Screen::History,
        moving: state.scroll.moving.is_some(),
    }
}

fn results(state: &State) -> Element<'_, Message> {
    match &state.results {
        Results::Idle => hint("Busca un vídeo para empezar.".to_owned()),
        Results::Loading => hint(format!("Buscando «{}»…", state.submitted)),
        Results::Failed(error) => center(
            column![
                text(error.to_string()).center(),
                button("Reintentar").on_press(Message::Retry),
            ]
            .spacing(12)
            .align_x(Center),
        )
        .into(),
        Results::Loaded(list) if list.videos.is_empty() => {
            hint(format!("Sin resultados para «{}».", state.submitted))
        }
        Results::Loaded(list) => video_grid(
            list.videos.len(),
            state.scroll.offset,
            |index| card(state, &list.videos[index], list.videos[index].details()),
            || load_more_footer(list),
        ),
    }
}

fn load_more_footer(list: &List) -> Element<'_, Message> {
    let content: Element<'_, Message> = match &list.more {
        _ if list.next.is_none() => text("No hay más resultados.").style(theme::muted).into(),
        More::Idle => button("Cargar más")
            .padding(10)
            .on_press(Message::LoadMore)
            .into(),
        More::Loading => text("Cargando más…").style(theme::muted).into(),
        More::Failed(error) => column![
            text(error.to_string()).center().style(text::danger),
            button("Reintentar").on_press(Message::LoadMore),
        ]
        .spacing(8)
        .align_x(Center)
        .into(),
    };
    container(content).center_x(Fill).padding(16).into()
}

fn playback_bar(playback: &Playback) -> Element<'_, Message> {
    let status = match &playback.status {
        PlaybackStatus::Opening => text("Abriendo vídeo… Puede tardar unos segundos."),
        PlaybackStatus::Playing => text("Reproduciendo"),
        PlaybackStatus::Failed(error) => text(error.to_string()).style(text::danger),
    };
    let info = column![text(&playback.video.title), status.size(13)]
        .spacing(2)
        .width(Fill);
    let mut content = row![info].spacing(16).align_y(Center);
    if let PlaybackStatus::Failed(_) = playback.status {
        content = content
            .push(button("Reintentar").on_press_with(|| Message::Play(playback.video.clone())));
    }
    content.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::VideoId;

    fn video() -> Video {
        Video {
            id: VideoId::try_from("5C_HPTJg5ek".to_owned()).unwrap(),
            title: "Rust".into(),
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
        send(&mut state, Message::SearchDone(1, Ok(page)));
        state
    }

    fn list(state: &State) -> &List {
        match &state.results {
            Results::Loaded(list) => list,
            _ => panic!("no hay resultados"),
        }
    }

    fn send(state: &mut State, message: Message) {
        // Las tareas no se ejecutan: solo se comprueba el estado.
        let _ = update(state, message);
    }

    #[test]
    fn no_busca_un_texto_vacio() {
        let mut state = State::default();
        send(&mut state, Message::QueryChanged("  ".into()));
        send(&mut state, Message::Search);
        assert!(matches!(state.results, Results::Idle));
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
            Message::SearchDone(1, Ok(page(&["5C_HPTJg5ek"], None))),
        );
        assert!(matches!(state.results, Results::Loading));
        send(&mut state, Message::SearchDone(2, Err(Error::Network)));
        assert!(matches!(state.results, Results::Failed(Error::Network)));
    }

    #[test]
    fn reintenta_lo_ultimo_buscado() {
        let mut state = State::default();
        send(&mut state, Message::QueryChanged(" uno ".into()));
        send(&mut state, Message::Search);
        send(&mut state, Message::QueryChanged("otra cosa".into()));
        send(&mut state, Message::Retry);
        assert_eq!(state.submitted, "uno");
        assert!(matches!(state.results, Results::Loading));
    }

    #[test]
    fn el_cierre_del_video_anterior_no_afecta_al_nuevo() {
        let mut state = State::default();
        send(&mut state, Message::Play(video()));
        send(&mut state, Message::Play(video()));
        send(
            &mut state,
            Message::Player(1, player::Event::Closed(Ok(()))),
        );
        assert!(state.playback.is_some());
        send(&mut state, Message::Player(2, player::Event::Playing));
        send(
            &mut state,
            Message::Player(2, player::Event::Closed(Ok(()))),
        );
        assert!(state.playback.is_none());
    }

    #[test]
    fn anade_la_pagina_siguiente_sin_repetir() {
        let mut state = with_results(page(
            &["aaaaaaaaaaa", "aaaaaaaaaaa", "bbbbbbbbbbb"],
            Some("t"),
        ));
        assert_eq!(list(&state).videos.len(), 2);
        send(&mut state, Message::LoadMore);
        assert!(matches!(list(&state).more, More::Loading));
        send(&mut state, Message::MoreDone(1, Err(Error::Network)));
        assert!(matches!(list(&state).more, More::Failed(Error::Network)));
        assert_eq!(list(&state).videos.len(), 2, "un fallo no borra la lista");
        send(&mut state, Message::LoadMore);
        let more = page(&["bbbbbbbbbbb", "ccccccccccc"], None);
        send(&mut state, Message::MoreDone(1, Ok(more)));
        assert_eq!(list(&state).videos.len(), 3);
        send(&mut state, Message::LoadMore);
        assert!(
            matches!(list(&state).more, More::Idle),
            "no hay más páginas"
        );
    }

    #[test]
    fn descarta_la_pagina_de_una_busqueda_anterior() {
        let mut state = with_results(page(&["aaaaaaaaaaa"], Some("t")));
        send(&mut state, Message::LoadMore);
        send(&mut state, Message::Search);
        send(
            &mut state,
            Message::SearchDone(2, Ok(page(&["bbbbbbbbbbb"], None))),
        );
        send(
            &mut state,
            Message::MoreDone(1, Ok(page(&["ccccccccccc"], None))),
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
        send(&mut state, Message::Player(1, player::Event::Playing));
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

    /// Maneja la aplicación entera, con sus tareas y procesos, pero sin ventana.
    mod completa {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        use std::time::{Duration, Instant};

        use iced::futures::channel::mpsc;
        use iced_test::emulator::{Event, Mode};
        use iced_test::{Emulator, Instruction};

        use super::*;
        use crate::services::CREATE_NO_WINDOW;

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

        #[test]
        #[ignore = "usa la red y abre mpv"]
        fn busca_reproduce_cambia_de_video_y_cierra() {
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
            app.wait_for("Reproduciendo", 40);
            let first = players();
            assert_eq!(first.len(), 1);

            assert!(app.run("click \"Rust in 100 Seconds\""));
            app.wait_for("Abriendo vídeo… Puede tardar unos segundos.", 1);
            std::thread::sleep(Duration::from_secs(1));
            let second = players();
            assert_eq!(second.len(), 1, "solo puede haber un mpv");
            assert_ne!(first, second);

            assert!(app.run("click \"☆\""));
            app.wait_for("★", 1);
            assert!(app.run("click \"Historial\""));
            app.wait_for("Visto hace un momento", 1);
            // Da tiempo a escribir en el otro hilo.
            std::thread::sleep(Duration::from_secs(1));

            drop(app);
            std::thread::sleep(Duration::from_secs(1));
            assert!(players().is_empty(), "mpv debe cerrarse con Fastube");

            // Otra sesión: todo sigue ahí.
            let mut app = App::start(application(Some(data.clone())));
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

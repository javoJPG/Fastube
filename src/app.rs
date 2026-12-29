use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::time::Duration;

use iced::widget::image::Handle as Picture;
use iced::widget::{
    button, center, column, container, grid, operation, responsive, row, scrollable, stack, text,
    text_input,
};
use iced::{Center, Element, Event, Fill, Subscription, Task, event, keyboard, task};
use lru::LruCache;

use crate::error::Error;
use crate::models::{Video, VideoId};
use crate::services::youtube::Page;
use crate::services::{player, thumbnails, youtube};
use crate::ui::suggestions::suggestions;
use crate::ui::theme;
use crate::ui::video_card::{self, video_card};

#[cfg(feature = "medir")]
pub mod medir;

const SEARCH_INPUT: &str = "search";
const RESULTS: &str = "results";
const PAGE_PADDING: f32 = 16.0;
const SEARCH_HEIGHT: f32 = 42.0;
/// Miniaturas en memoria; el resto se vuelve a leer del disco.
const MAX_THUMBNAILS: NonZeroUsize = NonZeroUsize::new(100).unwrap();
const SUGGEST_DELAY: Duration = Duration::from_millis(300);
/// Tiempo sin moverse para dar por terminado el desplazamiento.
const SCROLL_END: Duration = Duration::from_millis(150);
const SUGGEST_MIN_CHARS: usize = 2;
const MAX_SUGGESTIONS: usize = 8;

#[derive(Default)]
struct State {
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
    Scrolled(f32),
    ScrollStopped,
    CardShown(VideoId),
    CardHidden(VideoId),
    ThumbnailLoaded(VideoId, Option<Picture>),
    Play(Video),
    Player(u64, player::Event),
}

pub fn run() -> iced::Result {
    application().run()
}

fn application() -> iced::Application<impl iced::Program<State = State, Message = Message>> {
    iced::application(boot, update, view)
        .title("Fastube")
        .theme(|_: &State| theme::fastube())
        .style(|state, theme| theme::page(theme, state.scroll.repaint))
        .subscription(subscription)
        .window_size((1100.0, 720.0))
}

fn boot() -> (State, Task<Message>) {
    (
        State::default(),
        Task::batch([
            operation::focus(SEARCH_INPUT),
            Task::future(thumbnails::prune()).discard(),
        ]),
    )
}

fn subscription(state: &State) -> Subscription<Message> {
    if state.suggestions.is_empty() {
        return Subscription::none();
    }
    event::listen_with(|event, _status, _window| match event {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(keyboard::key::Named::Escape),
            ..
        }) => Some(Message::SuggestionsDismissed),
        _ => None,
    })
}

fn update(state: &mut State, message: Message) -> Task<Message> {
    match message {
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
        Message::Scrolled(offset) => {
            if offset == state.scroll.offset {
                return Task::none();
            }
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
                    player::Event::Playing => playback.status = PlaybackStatus::Playing,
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
    state.scroll = Scroll::default();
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
    let Results::Loaded(list) = &state.results else {
        return Task::none();
    };
    // `get` la marca además como usada hace poco.
    if state.thumbnails.ready.get(&id).is_some() || state.thumbnails.loading.contains_key(&id) {
        return Task::none();
    }
    let Some(url) = list
        .videos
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

/// YouTube repite vídeos entre páginas, y a veces dentro de la misma.
fn without_repeated(current: &[Video], new: Vec<Video>) -> Vec<Video> {
    let mut seen: std::collections::HashSet<VideoId> =
        current.iter().map(|video| video.id.clone()).collect();
    new.into_iter()
        .filter(|video| seen.insert(video.id.clone()))
        .collect()
}

fn view(state: &State) -> Element<'_, Message> {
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
    .height(SEARCH_HEIGHT);

    let mut page = column![search_bar, results(state)]
        .spacing(12)
        .padding(PAGE_PADDING);
    if let Some(playback) = &state.playback {
        page = page.push(playback_bar(playback));
    }
    // La segunda capa existe siempre: si no, el campo perdería el foco al salir.
    stack![
        page,
        suggestions(&state.suggestions, PAGE_PADDING, SEARCH_HEIGHT)
    ]
    .into()
}

fn results(state: &State) -> Element<'_, Message> {
    match &state.results {
        Results::Idle => center(text("Busca un vídeo para empezar.").style(theme::muted)).into(),
        Results::Loading => {
            center(text(format!("Buscando «{}»…", state.submitted)).style(theme::muted)).into()
        }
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
            center(text(format!("Sin resultados para «{}».", state.submitted))).into()
        }
        Results::Loaded(list) => video_grid(list, &state.thumbnails, state.scroll.moving.is_some()),
    }
}

fn video_grid<'a>(
    list: &'a List,
    thumbnails: &'a Thumbnails,
    moving: bool,
) -> Element<'a, Message> {
    const SCROLLBAR: f32 = 18.0;
    responsive(move |size| {
        let (columns, width, height) = video_card::layout(size.width - SCROLLBAR);
        let cards = grid(
            list.videos
                .iter()
                .map(|video| video_card(video, thumbnails.ready.peek(&video.id), width, moving)),
        )
        .columns(columns)
        .spacing(video_card::GAP)
        .height(grid::aspect_ratio(width, height));

        scrollable(column![cards, load_more_footer(list)].spacing(8))
            .id(RESULTS)
            .on_scroll(|viewport| Message::Scrolled(viewport.absolute_offset().y))
            .height(Fill)
            .spacing(8)
            .into()
    })
    .into()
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
    container(content)
        .style(theme::panel)
        .padding(12)
        .width(Fill)
        .into()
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
        send(&mut state, Message::Scrolled(25.0));
        assert!(state.scroll.repaint && state.scroll.moving.is_some());
        send(&mut state, Message::Scrolled(25.0));
        assert!(state.scroll.repaint, "un aviso repetido no repinta");
        send(&mut state, Message::ScrollStopped);
        assert!(!state.scroll.repaint && state.scroll.moving.is_none());
    }

    /// Maneja la aplicación entera, con sus tareas y procesos, pero sin ventana.
    mod completa {
        use std::process::Command;
        use std::time::{Duration, Instant};

        use iced::futures::channel::mpsc;
        use iced_test::emulator::{Event, Mode};
        use iced_test::{Emulator, Instruction};

        use super::*;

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
            let mut app = App::start(application());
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

            drop(app);
            std::thread::sleep(Duration::from_secs(1));
            assert!(players().is_empty(), "mpv debe cerrarse con Fastube");
        }
    }
}

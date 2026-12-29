use iced::widget::{button, center, column, container, row, scrollable, text, text_input};
use iced::{Center, Element, Fill, Task, Theme, task};

use crate::error::Error;
use crate::models::{Video, format_duration};
use crate::services::{player, youtube};

const SEARCH_INPUT: &str = "search";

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
    playback: Option<Playback>,
    play_id: u64,
    play_task: Option<task::Handle>,
}

#[derive(Default)]
enum Results {
    #[default]
    Idle,
    Loading,
    Loaded(Vec<Video>),
    Failed(Error),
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
enum Message {
    QueryChanged(String),
    Search,
    Retry,
    SearchDone(u64, Result<Vec<Video>, Error>),
    Play(Video),
    Player(u64, player::Event),
}

pub fn run() -> iced::Result {
    application().run()
}

fn application() -> iced::Application<impl iced::Program<State = State, Message = Message>> {
    iced::application(boot, update, view)
        .title("Fastube")
        .theme(Theme::Dark)
        .window_size((1100.0, 720.0))
}

fn boot() -> (State, Task<Message>) {
    (
        State::default(),
        iced::widget::operation::focus(SEARCH_INPUT),
    )
}

fn update(state: &mut State, message: Message) -> Task<Message> {
    match message {
        Message::QueryChanged(query) => {
            state.query = query;
            Task::none()
        }
        Message::Search => {
            let query = state.query.trim().to_owned();
            if query.is_empty() {
                return Task::none();
            }
            state.submitted = query;
            search(state)
        }
        Message::Retry => search(state),
        Message::SearchDone(id, result) => {
            if id == state.search_id {
                state.search_task = None;
                state.results = match result {
                    Ok(videos) => Results::Loaded(videos),
                    Err(error) => Results::Failed(error),
                };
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

fn search(state: &mut State) -> Task<Message> {
    state.search_id += 1;
    let id = state.search_id;
    let (task, handle) = Task::perform(youtube::search(state.submitted.clone()), move |result| {
        Message::SearchDone(id, result)
    })
    .abortable();
    state.search_task = Some(handle.abort_on_drop());
    state.results = Results::Loading;
    task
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
    .spacing(8);

    let mut page = column![search_bar, results(state)].spacing(12).padding(16);
    if let Some(playback) = &state.playback {
        page = page.push(playback_bar(playback));
    }
    page.into()
}

fn results(state: &State) -> Element<'_, Message> {
    match &state.results {
        Results::Idle => center(text("Busca un vídeo para empezar.")).into(),
        Results::Loading => center(text(format!("Buscando «{}»…", state.submitted))).into(),
        Results::Failed(error) => center(
            column![
                text(error.to_string()).center(),
                button("Reintentar").on_press(Message::Retry),
            ]
            .spacing(12)
            .align_x(Center),
        )
        .into(),
        Results::Loaded(videos) if videos.is_empty() => {
            center(text(format!("Sin resultados para «{}».", state.submitted))).into()
        }
        Results::Loaded(videos) => {
            scrollable(column(videos.iter().map(video_row)).spacing(4).width(Fill))
                .height(Fill)
                .spacing(8)
                .into()
        }
    }
}

fn video_row(video: &Video) -> Element<'_, Message> {
    let duration = video.duration_s.map(format_duration).unwrap_or_default();
    button(
        row![
            column![
                text(&video.title),
                text(video.channel_name.as_deref().unwrap_or("Canal desconocido"))
                    .size(13)
                    .style(text::secondary),
            ]
            .spacing(2)
            .width(Fill),
            text(duration).size(14),
        ]
        .spacing(16)
        .align_y(Center),
    )
    .style(button::subtle)
    .padding(10)
    .width(Fill)
    .on_press_with(|| Message::Play(video.clone()))
    .into()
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
        .style(container::rounded_box)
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
        send(&mut state, Message::SearchDone(1, Ok(vec![video()])));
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
                let size = iced::Size::new(1100.0, 720.0);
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
            assert!(app.run("type \"fireship rust in 100 seconds\""));
            assert!(app.run("type enter"));
            app.wait_for("Rust in 100 Seconds", 15);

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

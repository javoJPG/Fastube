//! Mide la ventana real con más de 100 resultados:
//! `cargo run --release --features medir -- medir`
//!
//! Con `medir historial` mide el historial lleno y 200 suscripciones, y con
//! `medir novedades`, las de los canales de esos vídeos y uno que no existe.
//!
//! `medir pantallas` las recorre todas, con un vídeo de verdad, y escribe el
//! nombre de cada una cuando está lista para fotografiarla. `medir video` abre un
//! enlace pegado y escribe cada medio segundo cómo está. `medir listas` recorre
//! los mixes, las listas de una cuenta inventada y las fotos de los canales.

use std::os::windows::process::CommandExt;
use std::process::Command;
use std::time::Instant;

use iced::widget::scrollable::AbsoluteOffset;

use iced::Element;

use super::*;
use crate::services::CREATE_NO_WINDOW;
use crate::services::google::Listed;

#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant, reason = "solo hay uno a la vez")]
enum Step {
    App(Message),
    Frame(Instant),
    Tick,
}

#[derive(Default)]
struct Run {
    state: State,
    frames: Vec<Instant>,
    /// Pantallas que faltan por recorrer.
    tour: std::vec::IntoIter<Stop>,
    current: Option<Stop>,
    /// Medios segundos que quedan de `medir video`.
    watching: Option<u32>,
}

const WARM_UP: usize = 30;
const STILL: usize = 100;
const MOVING: usize = 300;

/// Una parada: su nombre, los medios segundos que tarda en estar lista y lo que
/// hay que hacer para llegar.
struct Stop(&'static str, i32, Vec<Message>);

/// Medios segundos para hacer la foto.
const PHOTO: i32 = 3;

fn tour(videos: &[Video]) -> Vec<Stop> {
    let look = |look| Message::LookChosen(look);
    vec![
        Stop("inicio", 7, vec![]),
        Stop("busqueda", 4, vec![Message::Show(Screen::Search)]),
        Stop("abriendo", 1, vec![Message::Play(videos[0].clone())]),
        Stop(
            "video",
            14,
            vec![
                Message::ToggleQueued(videos[5].clone()),
                Message::ToggleQueued(videos[6].clone()),
            ],
        ),
        Stop("opciones", 3, vec![Message::ShowOptions(true)]),
        Stop(
            "sugerencias",
            3,
            vec![
                Message::ShowOptions(false),
                Message::Suggested(String::new(), vec!["rust".into(), "rust book".into()]),
            ],
        ),
        Stop("mini", 3, vec![Message::Show(Screen::Home)]),
        Stop("estilos", 3, vec![Message::Show(Screen::Styles)]),
        Stop(
            "papel",
            3,
            vec![look(Look::Papel), Message::Show(Screen::Search)],
        ),
        Stop("papel-video", 3, vec![Message::Show(Screen::Watch)]),
        Stop(
            "ajustes",
            3,
            vec![look(Look::Ciruela), Message::Show(Screen::Settings)],
        ),
        Stop(
            "historial-grande",
            4,
            vec![
                look(Look::Oceano),
                Message::ZoomChosen(125),
                Message::Show(Screen::History),
            ],
        ),
        Stop(
            "completa",
            4,
            vec![Message::ZoomChosen(100), Message::ToggleFullscreen],
        ),
        Stop(
            "canal",
            7,
            vec![
                Message::ToggleFullscreen,
                Message::ClosePlayer,
                look(Look::Menta),
                Message::OpenChannel(videos[0].channel().unwrap()),
            ],
        ),
    ]
}

/// Lo que se está viendo y cómo.
fn describe(state: &mut State) -> String {
    let status = state.playing().copied();
    let position = status.map(|status| status.position);
    let paused = status.is_some_and(|status| status.paused);
    let tracks = state.playback.as_ref().map(|p| (p.tracks.len(), p.track));
    format!(
        "{:?} visible={} completa={} segundo={position:?} pausa={paused} volumen={} mudo={} subtitulos={tracks:?}",
        state.screen,
        state.video.visible,
        state.fullscreen,
        state.config.volume,
        state.config.muted,
    )
}

fn tick(run: &mut Run) -> Task<Step> {
    if let Some(left) = &mut run.watching {
        *left -= 1;
        println!("{}", describe(&mut run.state));
        if *left == 0 {
            return update(&mut run.state, Message::CloseRequested).map(Step::App);
        }
        return Task::none();
    }
    if let Some(Stop(name, left, _)) = &mut run.current {
        *left -= 1;
        if *left == 0 {
            println!("{name}");
        }
        if *left > -PHOTO {
            return Task::none();
        }
    }
    run.current = run.tour.next();
    let Some(Stop(_, _, messages)) = &mut run.current else {
        return update(&mut run.state, Message::CloseRequested).map(Step::App);
    };
    let messages = std::mem::take(messages);
    Task::batch(messages.into_iter().map(|m| update(&mut run.state, m))).map(Step::App)
}

/// Las listas, con un mix de verdad y una cuenta que no existe.
fn lists_tour() -> Vec<Stop> {
    let listed = |id: &str, title: &str, total, video: &str| {
        let thumbnail = format!("https://i.ytimg.com/vi/{video}/mqdefault.jpg");
        let video = VideoId::try_from(video.to_owned()).unwrap();
        playlists::Playlist::from_account(Listed {
            id: id.to_owned(),
            title: title.to_owned(),
            total,
            cover: Some((video, thumbnail)),
        })
    };
    let lists = vec![
        listed("LL", "Vídeos que me gustan", 214, "dQw4w9WgXcQ"),
        listed("PL1", "Para programar", 1, "5C_HPTJg5ek"),
    ];
    let seed = VideoId::try_from("oT-G1wS-57c".to_owned()).unwrap();
    let mix = Playlist {
        id: ListId::Mix(seed),
        title: "Mix: Jamie Paige".to_owned(),
        details: "Jamie Paige, FLAVOR FOLEY, ROMA y más".to_owned(),
        cover: None,
    };
    vec![
        Stop("inicio", 14, vec![]),
        Stop("listas", 4, vec![Message::Show(Screen::Playlists)]),
        Stop("cuenta", 4, vec![Message::DemoLists(lists)]),
        Stop("mix", 12, vec![Message::OpenList(mix)]),
        Stop("mix-video", 14, vec![Message::PlayAll]),
        Stop("ajustes", 3, vec![Message::Show(Screen::Settings)]),
        Stop("historial", 5, vec![Message::Show(Screen::History)]),
    ]
}

fn show_all(videos: Vec<Video>, link: Option<&'static str>, lists: bool) -> iced::Result {
    let boot = move || {
        let (mut state, task) = boot(None);
        state.notices.clear();
        state.config.muted = true;
        state.session.searches = vec!["rust programming".into(), "lofi".into()];
        state.submitted = "rust programming".into();
        state.search.results = Results::Loaded(List {
            videos: videos.clone(),
            next: None,
            more: More::Idle,
        });
        state.history = Collection::in_memory(MAX_HISTORY);
        state.favorites = Collection::in_memory(MAX_FAVORITES);
        state.subscriptions = Collection::in_memory(MAX_SUBSCRIPTIONS);
        state.account = Account::in_memory();
        state.faces = Faces::in_memory();
        for (n, video) in videos.iter().take(24).enumerate() {
            let mut saved = Saved::new(video, storage::now() - n as u64 * 9000);
            state.favorites.put(saved.clone());
            saved.position = video.duration_s.map(|end| end * (n as u32 % 10 + 1) / 11);
            state.history.put(saved);
            if let Some(channel) = video.channel() {
                state.subscriptions.put(Subscription {
                    channel,
                    at: 0,
                    avatar: None,
                });
            }
        }
        state.update_progress();
        let mixes = ask_mixes(&mut state);
        let news = match link {
            Some(link) => {
                state.query = link.to_owned();
                submit(&mut state)
            }
            None => refresh_news(&mut state),
        };
        let run = Run {
            state,
            tour: if lists { lists_tour() } else { tour(&videos) }.into_iter(),
            watching: link.map(|_| 80),
            ..Run::default()
        };
        (run, Task::batch([task, news, mixes]).map(Step::App))
    };
    iced::application(boot, step, show)
        .theme(|run: &Run| run.state.theme.0.clone())
        .default_font(theme::TEXT)
        .style(|run, theme| theme::page(theme, run.state.scroll.repaint))
        .scale_factor(|run| run.state.config.style.zoom())
        .subscription(|run| {
            let tick = iced::time::every(Duration::from_millis(500)).map(|_| Step::Tick);
            Listen::batch([subscription(&run.state).map(Step::App), tick])
        })
        .window_size((1240.0, 780.0))
        .exit_on_close_request(false)
        .run()
}

fn step(run: &mut Run, step: Step) -> Task<Step> {
    match step {
        Step::Tick => tick(run),
        Step::App(message) => update(&mut run.state, message).map(Step::App),
        Step::Frame(at) => {
            run.frames.push(at);
            let frame = run.frames.len();
            if frame == WARM_UP + STILL + MOVING {
                report(run);
                return iced::exit();
            }
            // Baja y sube a 25 px por fotograma, como una rueda rápida.
            // `corto` no llega al final de una página como Estilos.
            let short = std::env::args().any(|arg| arg == "corto");
            let (down, up) = if short { (4, 4) } else { (120, 80) };
            let y = match frame.checked_sub(WARM_UP + STILL) {
                None => 0.0,
                Some(moving) if moving % (down + up) < down => run.state.scroll.offset + 25.0,
                Some(_) => run.state.scroll.offset - 25.0,
            };
            // Con la rueda, el aviso llega antes de dibujar; aquí se imita.
            if std::env::args().any(|arg| arg == "sin-aviso") {
                // Como si la lista no avisara: sin repintar de una vez.
                run.state.scroll.offset = y;
                return operation::scroll_to(LIST, AbsoluteOffset { x: 0.0, y });
            }
            Task::batch([
                update(&mut run.state, Message::Scrolled(y, 0..usize::MAX)).map(Step::App),
                operation::scroll_to(LIST, AbsoluteOffset { x: 0.0, y }),
            ])
        }
    }
}

/// Mediana, percentil 95 y máximo, en milisegundos.
fn summary(frames: &[Instant]) -> String {
    let mut times: Vec<f64> = frames
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).as_secs_f64() * 1000.0)
        .collect();
    times.sort_by(f64::total_cmp);
    let at = |percent: usize| times[(times.len() - 1) * percent / 100];
    format!(
        "mediana {:.1}, p95 {:.1}, max {:.1}",
        at(50),
        at(95),
        at(100)
    )
}

fn show(run: &Run) -> Element<'_, Step> {
    view::view(&run.state).map(Step::App)
}

/// Los fotogramas más lentos, y cuál es cada uno desde que empieza a moverse.
fn slowest(frames: &[Instant]) -> String {
    let mut times: Vec<(u128, usize)> = frames
        .windows(2)
        .enumerate()
        .map(|(n, pair)| ((pair[1] - pair[0]).as_millis(), n + 1))
        .collect();
    times.sort_unstable_by(|a, b| b.cmp(a));
    let worst: Vec<_> = times
        .iter()
        .take(4)
        .map(|(ms, n)| format!("{ms} ms en el {n}"))
        .collect();
    worst.join(", ")
}

fn report(run: &Run) {
    let query = format!(
        "$w=Get-CimInstance Win32_PerfRawData_PerfProc_Process -Filter 'IDProcess={}'; '{{0:N1}} MB' -f ($w.WorkingSetPrivate/1MB)",
        std::process::id()
    );
    let ram = Command::new("powershell")
        .args(["-NoProfile", "-Command", &query])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .unwrap();
    let videos = videos(&run.state).len();
    let (still, moving) = run.frames[WARM_UP..].split_at(STILL);
    println!(
        "{videos} vídeos, {} miniaturas en memoria\n\
         ms por fotograma en movimiento: {}\n\
         Los más lentos: {}\n\
         ms por fotograma quieto (coste de medir): {}\n\
         RAM: {}",
        run.state.thumbnails.ready.len(),
        summary(moving),
        slowest(moving),
        summary(still),
        String::from_utf8_lossy(&ram.stdout).trim()
    );
}

/// Historial lleno: arriba los vídeos reales y debajo otros inventados.
fn history(videos: &[Video]) -> Collection<Saved> {
    let mut history = Collection::in_memory(MAX_HISTORY);
    for n in 0..MAX_HISTORY - videos.len() {
        let video = Video {
            id: VideoId::try_from(format!("{n:011}")).unwrap(),
            thumbnail: None,
            ..videos[n % videos.len()].clone()
        };
        history.put(Saved::new(&video, n as u64));
    }
    for video in videos.iter().rev() {
        history.put(Saved::new(video, storage::now()));
    }
    history
}

type Answers = Vec<(ChannelId, Result<Page, Error>)>;

fn real_news(videos: &[Video]) -> (Vec<Subscription>, Answers) {
    let mut channels = vec![Channel {
        id: ChannelId::try_from("UCaaaaaaaaaaaaaaaaaaaaaa".to_owned()).unwrap(),
        name: "No existe".to_owned(),
    }];
    for channel in videos.iter().filter_map(Video::channel) {
        if !channels.contains(&channel) {
            channels.push(channel);
        }
    }
    let start = Instant::now();
    let news = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(youtube::channels(channels.clone()));
    let failed = news.iter().filter(|(_, result)| result.is_err()).count();
    println!(
        "{} canales en {:.1?}, {failed} con fallos",
        news.len(),
        start.elapsed()
    );
    let subscriptions = channels
        .into_iter()
        .map(|channel| Subscription {
            channel,
            at: 0,
            avatar: None,
        })
        .collect();
    (subscriptions, news)
}

pub fn run() -> iced::Result {
    let videos = tokio::runtime::Runtime::new().unwrap().block_on(async {
        let mut videos = Vec::new();
        // Solo la música tiene mixes.
        let queries = if std::env::args().any(|arg| arg == "listas") {
            ["kasane teto", "city pop", "music", "cooking"]
        } else {
            ["rust programming", "linux", "music", "cooking"]
        };
        for query in queries {
            let mut page = youtube::search(query.into()).await.unwrap();
            loop {
                videos.extend(without_repeated(&videos, page.videos));
                if videos.len() >= 110 {
                    return videos;
                }
                let Some(token) = page.next else { break };
                page = youtube::search_more(token).await.unwrap();
            }
        }
        videos
    });
    let mode = std::env::args().nth(2).unwrap_or_default();
    // Como maximizada.
    let grande = std::env::args().any(|arg| arg == "grande");
    if mode == "pantallas" {
        return show_all(videos, None, false);
    }
    if mode == "video" {
        return show_all(videos, Some("https://youtu.be/5C_HPTJg5ek?si=x"), false);
    }
    if mode == "listas" {
        return show_all(videos, None, true);
    }
    let (subscriptions, news) = match mode.as_str() {
        "novedades" => real_news(&videos),
        _ => Default::default(),
    };
    let boot = move || {
        let mut state = State {
            subscriptions: Collection::in_memory(MAX_SUBSCRIPTIONS),
            ..State::default()
        };
        if mode == "novedades" {
            state.screen = Screen::News;
            for subscription in subscriptions.iter().rev() {
                state.subscriptions.put(subscription.clone());
            }
            state
                .news
                .receive(news.clone(), &subscriptions, storage::now());
        } else if mode == "historial" {
            state.screen = Screen::History;
            state.history = history(&videos);
            for n in 0..200 {
                let id = ChannelId::try_from(format!("UC{n:022}")).unwrap();
                let name = format!("Canal con un nombre largo {n}");
                let channel = Channel { id, name };
                state.subscriptions.put(Subscription {
                    channel,
                    at: 0,
                    avatar: None,
                });
            }
        } else if mode == "estilos" {
            state.screen = Screen::Styles;
        } else if mode == "ajustes" {
            state.screen = Screen::Settings;
        } else {
            state.screen = Screen::Search;
            state.search.results = Results::Loaded(List {
                videos: videos.clone(),
                next: None,
                more: More::Idle,
            });
        }
        Run {
            state,
            ..Run::default()
        }
    };
    iced::application(boot, step, show)
        .theme(|run: &Run| run.state.theme.0.clone())
        .default_font(theme::TEXT)
        .style(|run, theme| theme::page(theme, run.state.scroll.repaint))
        .subscription(|_| iced::window::frames().map(Step::Frame))
        .window_size(if grande {
            (1536.0, 800.0)
        } else {
            (1100.0, 720.0)
        })
        .run()
}

//! Mide la ventana real con más de 100 resultados:
//! `cargo run --release --features medir -- medir`
//!
//! Con `medir historial` mide el historial lleno y 200 suscripciones, y con
//! `medir novedades`, las de los canales de esos vídeos y uno que no existe.

use std::os::windows::process::CommandExt;
use std::process::Command;
use std::time::Instant;

use iced::widget::scrollable::AbsoluteOffset;

use super::*;
use crate::services::CREATE_NO_WINDOW;

#[derive(Debug, Clone)]
enum Step {
    App(Message),
    Frame(Instant),
}

#[derive(Default)]
struct Run {
    state: State,
    frames: Vec<Instant>,
}

const WARM_UP: usize = 30;
const STILL: usize = 100;
const MOVING: usize = 300;

fn step(run: &mut Run, step: Step) -> Task<Step> {
    match step {
        Step::App(message) => update(&mut run.state, message).map(Step::App),
        Step::Frame(at) => {
            run.frames.push(at);
            let frame = run.frames.len();
            if frame == WARM_UP + STILL + MOVING {
                report(run);
                return iced::exit();
            }
            // Baja y sube a 25 px por fotograma, como una rueda rápida.
            let y = match frame.checked_sub(WARM_UP + STILL) {
                None => 0.0,
                Some(moving) if moving % 200 < 120 => run.state.scroll.offset + 25.0,
                Some(_) => run.state.scroll.offset - 25.0,
            };
            // Con la rueda, el aviso llega antes de dibujar; aquí se imita.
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
    view(&run.state).map(Step::App)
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
         ms por fotograma quieto (coste de medir): {}\n\
         RAM: {}",
        run.state.thumbnails.ready.len(),
        summary(moving),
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
        .map(|channel| Subscription { channel, at: 0 })
        .collect();
    (subscriptions, news)
}

pub fn run() -> iced::Result {
    let videos = tokio::runtime::Runtime::new().unwrap().block_on(async {
        let mut videos = Vec::new();
        for query in ["rust programming", "linux", "music", "cooking"] {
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
                state.subscriptions.put(Subscription { channel, at: 0 });
            }
        } else {
            state.search.results = Results::Loaded(List {
                videos: videos.clone(),
                next: None,
                more: More::Idle,
            });
        }
        Run {
            state,
            frames: Vec::new(),
        }
    };
    iced::application(boot, step, show)
        .theme(|_: &Run| theme::fastube())
        .style(|run, theme| theme::page(theme, run.state.scroll.repaint))
        .subscription(|_| iced::window::frames().map(Step::Frame))
        .window_size((1100.0, 720.0))
        .run()
}

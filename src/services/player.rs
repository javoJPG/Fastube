//! Reproduce vídeos en una ventana de `mpv` y la controla por su canal IPC.

use std::fmt;
use std::io;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use iced::futures::channel::mpsc::{Sender, UnboundedReceiver};
use iced::futures::{SinkExt, Stream, StreamExt};
use iced::stream;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
use tokio::process::{Child, Command as Process};
use tokio::time::{Instant, sleep, timeout};

use super::CREATE_NO_WINDOW;
use super::tools::Tools;
use crate::error::{Error, Tool};
use crate::models::Video;

/// Espera máxima hasta que `mpv` abre su canal; suele tardar unos 0,3 s.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Tras cortar el canal, lo que se espera a que `mpv` termine por su cuenta.
const EXIT_TIMEOUT: Duration = Duration::from_secs(5);

/// Altura máxima de la imagen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quality(u16);

impl Quality {
    pub const ALL: [Self; 6] = [
        Self(2160),
        Self(1440),
        Self(1080),
        Self(720),
        Self(480),
        Self(360),
    ];

    fn format(self) -> String {
        format!("bv*[height<={0}]+ba/b[height<={0}]", self.0)
    }
}

impl Default for Quality {
    fn default() -> Self {
        Self(1080)
    }
}

impl fmt::Display for Quality {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}p", self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Load {
    /// Lo identifica en los [`Event`]; empieza en 1.
    number: u64,
    url: String,
    title: String,
    quality: Quality,
    /// Segundo en el que empieza.
    start: u32,
}

impl Load {
    pub fn new(number: u64, video: &Video, quality: Quality, start: u32) -> Self {
        Self {
            number,
            url: video.id.watch_url(),
            title: video.title.clone(),
            quality,
            start,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Sustituye a lo que se esté reproduciendo.
    Load(Load),
    Pause(bool),
    /// Salta a ese segundo.
    Seek(u32),
}

/// Lo que `mpv` está haciendo, en segundos enteros.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Status {
    pub position: u32,
    /// Falta en los directos.
    pub duration: Option<u32>,
    pub paused: bool,
    /// Parado a la espera de más datos.
    pub buffering: bool,
}

/// El número es el del [`Load`] al que se refiere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Playing(u64),
    Status(u64, Status),
    /// Llegó al final o no se pudo reproducir. `mpv` sigue abierto.
    Ended(u64, Result<(), Error>),
    /// `mpv` ya no está: el usuario lo cerró o hubo un error.
    Closed(Result<(), Error>),
}

/// Abre `mpv` y obedece las órdenes. Al descartar el flujo se cierra `mpv`.
pub fn open(commands: UnboundedReceiver<Command>) -> impl Stream<Item = Event> {
    stream::channel(16, async move |mut events: Sender<Event>| {
        let result = run(commands, &mut events).await;
        let _ = events.send(Event::Closed(result)).await;
    })
}

async fn run(
    mut commands: UnboundedReceiver<Command>,
    events: &mut Sender<Event>,
) -> Result<(), Error> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let pipe = format!(
        r"\\.\pipe\fastube-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let tools = Tools::detect();
    let mpv = tools.find(Tool::Mpv)?;
    tools.find(Tool::YtDlp)?;
    tools.find(Tool::Node)?;
    let mut child = Process::new(mpv)
        .args(arguments(&pipe))
        .env("PATH", tools.path_var())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .kill_on_drop(true)
        .spawn()?;

    let (read, mut write) = tokio::io::split(connect(&pipe, &mut child).await?);
    let mut lines = BufReader::new(read).split(b'\n');
    let mut session = Session::default();
    if write.write_all(&encode(&setup())).await.is_ok() {
        loop {
            tokio::select! {
                line = lines.next_segment() => {
                    // Al cerrarse `mpv`, Windows da un error en vez de un final.
                    let Ok(Some(line)) = line else { break };
                    if let Some(event) = session.hear(&line) {
                        let _ = events.send(event).await;
                    }
                }
                command = commands.next() => {
                    let Some(command) = command else { return Ok(()) };
                    if write.write_all(&encode(&session.tell(command))).await.is_err() {
                        break;
                    }
                }
            }
        }
    }
    let _ = timeout(EXIT_TIMEOUT, child.wait()).await;
    Ok(())
}

async fn connect(pipe: &str, child: &mut Child) -> Result<NamedPipeClient, Error> {
    const BUSY: i32 = 231;
    let start = Instant::now();
    loop {
        match ClientOptions::new().open(pipe) {
            Ok(client) => return Ok(client),
            Err(e) if e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(BUSY) => {}
            Err(e) => return Err(e.into()),
        }
        if child.try_wait()?.is_some() || start.elapsed() > CONNECT_TIMEOUT {
            return Err(Error::Player("mpv no responde".to_owned()));
        }
        sleep(Duration::from_millis(20)).await;
    }
}

fn arguments(pipe: &str) -> Vec<String> {
    vec![
        // Sigue abierto entre un vídeo y el siguiente.
        "--idle=yes".to_owned(),
        "--force-window=immediate".to_owned(),
        // Sin el cartel de «suelta aquí un archivo» mientras se abre el vídeo.
        "--script-opts-append=osc-idlescreen=no".to_owned(),
        "--hwdec=auto-safe".to_owned(),
        "--ytdl-raw-options=js-runtimes=node".to_owned(),
        format!("--input-ipc-server={pipe}"),
    ]
}

/// `mpv` lee un objeto JSON por línea.
fn encode(messages: &[Value]) -> Vec<u8> {
    messages
        .iter()
        .flat_map(|message| format!("{message}\n").into_bytes())
        .collect()
}

/// Avisos que se piden a `mpv` al abrirlo.
fn setup() -> Vec<Value> {
    let mut messages = vec![json!({"command": ["request_log_messages", "error"]})];
    for (id, name) in ["pause", "time-pos", "duration", "paused-for-cache"]
        .into_iter()
        .enumerate()
    {
        messages.push(json!({"command": ["observe_property", id + 1, name]}));
    }
    messages
}

/// Traduce entre Fastube y los mensajes de `mpv`.
#[derive(Default)]
struct Session {
    load: u64,
    /// Número que `mpv` le ha dado; así se ignora el final de los anteriores.
    entry: Option<u64>,
    /// Ya se ve la imagen o se oye el sonido.
    started: bool,
    problem: Option<String>,
    status: Status,
    sent: Option<Status>,
}

#[derive(Deserialize)]
struct Reply {
    event: Option<String>,
    request_id: Option<u64>,
    error: Option<String>,
    name: Option<String>,
    #[serde(default)]
    data: Value,
    reason: Option<String>,
    playlist_entry_id: Option<u64>,
    file_error: Option<String>,
    text: Option<String>,
}

impl Session {
    fn tell(&mut self, command: Command) -> Vec<Value> {
        match command {
            Command::Load(load) => {
                *self = Self {
                    load: load.number,
                    ..Self::default()
                };
                vec![
                    // La pausa se mantendría de un vídeo a otro.
                    json!({"command": ["set_property", "pause", false]}),
                    json!({
                        "command": {
                            "name": "loadfile",
                            "url": load.url,
                            "flags": "replace",
                            "options": {
                                "start": load.start.to_string(),
                                "ytdl-format": load.quality.format(),
                                "force-media-title": load.title,
                            },
                        },
                        "request_id": load.number,
                    }),
                ]
            }
            Command::Pause(paused) => {
                vec![json!({"command": ["set_property", "pause", paused]})]
            }
            Command::Seek(second) => vec![json!({"command": ["seek", second, "absolute"]})],
        }
    }

    fn hear(&mut self, line: &[u8]) -> Option<Event> {
        let reply: Reply = serde_json::from_slice(line).ok()?;
        let Some(event) = reply.event else {
            // Solo las cargas llevan un número distinto de 0.
            if self.load == 0 || reply.request_id != Some(self.load) {
                return None;
            }
            self.entry = reply.data["playlist_entry_id"].as_u64();
            return match reply.error.as_deref() {
                Some("success") => None,
                error => Some(self.ended(Err(error.unwrap_or("sin respuesta").to_owned()))),
            };
        };
        match event.as_str() {
            "property-change" => self.property(&reply.name?, &reply.data),
            "playback-restart" if self.entry.is_some() && !self.started => {
                self.started = true;
                Some(Event::Playing(self.load))
            }
            "log-message" => {
                if self.problem.is_none() {
                    self.problem = error_detail(&reply.text?);
                }
                None
            }
            "end-file" if self.entry.is_some() && self.entry == reply.playlist_entry_id => {
                match reply.reason.as_deref() {
                    Some("eof") => Some(self.ended(Ok(()))),
                    Some("error") => {
                        let detail = reply.file_error.unwrap_or("error de mpv".to_owned());
                        Some(self.ended(Err(detail)))
                    }
                    // Sustituido por otro, o `mpv` se está cerrando.
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn ended(&mut self, result: Result<(), String>) -> Event {
        self.started = false;
        self.entry = None;
        // El motivo de `yt-dlp` explica más que el de `mpv`.
        let result = result.map_err(|e| Error::Player(self.problem.take().unwrap_or(e)));
        Event::Ended(self.load, result)
    }

    /// `mpv` avisa en cada fotograma; solo interesa si cambia algo visible.
    fn property(&mut self, name: &str, data: &Value) -> Option<Event> {
        let seconds = data.as_f64().map(|seconds| seconds.max(0.0) as u32);
        match name {
            "pause" => self.status.paused = data.as_bool().unwrap_or(false),
            "paused-for-cache" => self.status.buffering = data.as_bool().unwrap_or(false),
            // Al terminar llegan vacías.
            "time-pos" => self.status.position = seconds.unwrap_or(self.status.position),
            "duration" => self.status.duration = seconds.filter(|seconds| *seconds > 0),
            _ => {}
        }
        if !self.started || self.sent == Some(self.status) {
            return None;
        }
        self.sent = Some(self.status);
        Some(Event::Status(self.load, self.status))
    }
}

/// `[ytdl_hook] ERROR: [youtube] ID: motivo` → `motivo`.
fn error_detail(line: &str) -> Option<String> {
    let (_, detail) = line.split_once("ERROR: ")?;
    let detail = match detail.strip_prefix("[youtube] ") {
        Some(rest) => rest.split_once(": ").map_or(rest, |(_, reason)| reason),
        None => detail,
    };
    Some(detail.trim().chars().take(300).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::futures::channel::mpsc::{UnboundedSender, unbounded};

    fn load(number: u64, url: &str) -> Load {
        Load {
            number,
            url: url.to_owned(),
            title: "Uno, «dos»: \"tres\"".to_owned(),
            quality: Quality(360),
            start: 0,
        }
    }

    #[test]
    fn extrae_el_motivo_del_fallo() {
        let line = "ERROR: [youtube] AAAAAAAAAAA: This video is unavailable\n";
        assert_eq!(
            error_detail(line).as_deref(),
            Some("This video is unavailable")
        );
        assert_eq!(error_detail("youtube-dl failed"), None);
    }

    /// Mensajes reales de `mpv` 0.42.
    #[test]
    fn traduce_los_avisos_de_mpv() {
        let mut session = Session::default();
        let mut hear = |line: &str| session.hear(line.as_bytes());
        assert_eq!(hear(r#"{"event":"idle"}"#), None);
        assert_eq!(hear("no es json"), None);

        let sent = session.tell(Command::Load(load(1, "a")));
        assert_eq!(sent[1]["command"]["options"]["start"], "0");
        let mut hear = |line: &str| session.hear(line.as_bytes());
        hear(r#"{"data":{"playlist_entry_id":7},"request_id":1,"error":"success"}"#);
        // El final del vídeo anterior no cuenta.
        assert_eq!(
            hear(r#"{"event":"end-file","reason":"eof","playlist_entry_id":6}"#),
            None
        );
        assert_eq!(
            hear(r#"{"event":"property-change","id":3,"name":"duration","data":149.7}"#),
            None
        );
        assert_eq!(
            hear(r#"{"event":"playback-restart"}"#),
            Some(Event::Playing(1))
        );
        let playing = |position, paused| {
            let status = Status {
                position,
                duration: Some(149),
                paused,
                buffering: false,
            };
            Some(Event::Status(1, status))
        };
        assert_eq!(
            hear(r#"{"event":"property-change","id":2,"name":"time-pos","data":3.1}"#),
            playing(3, false)
        );
        assert_eq!(
            hear(r#"{"event":"property-change","id":2,"name":"time-pos","data":3.9}"#),
            None
        );
        assert_eq!(
            hear(r#"{"event":"property-change","id":1,"name":"pause","data":true}"#),
            playing(3, true)
        );
        assert_eq!(
            hear(r#"{"event":"playback-restart"}"#),
            None,
            "también llega al saltar"
        );
        assert_eq!(
            hear(r#"{"event":"end-file","reason":"eof","playlist_entry_id":7}"#),
            Some(Event::Ended(1, Ok(())))
        );
        assert_eq!(
            hear(r#"{"event":"property-change","id":2,"name":"time-pos"}"#),
            None
        );
    }

    #[test]
    fn da_el_motivo_de_yt_dlp() {
        let mut session = Session::default();
        session.tell(Command::Load(load(2, "a")));
        let mut hear = |line: &str| session.hear(line.as_bytes());
        hear(r#"{"data":{"playlist_entry_id":2},"request_id":2,"error":"success"}"#);
        hear(
            r#"{"event":"log-message","prefix":"ytdl_hook","level":"error","text":"ERROR: [youtube] AAAAAAAAAAA: Private video\n"}"#,
        );
        let end = hear(
            r#"{"event":"end-file","reason":"error","playlist_entry_id":2,"file_error":"unrecognized file format"}"#,
        );
        assert_eq!(
            end,
            Some(Event::Ended(2, Err(Error::Player("Private video".into()))))
        );
    }

    fn start() -> (UnboundedSender<Command>, impl Stream<Item = Event> + Unpin) {
        let (sender, commands) = unbounded();
        (sender, Box::pin(open(commands)))
    }

    /// El primer aviso que cumple `wanted`.
    async fn until(
        events: &mut (impl Stream<Item = Event> + Unpin),
        wanted: impl Fn(&Event) -> bool,
    ) -> Event {
        let search = async {
            loop {
                let event = events.next().await.expect("mpv se cerró antes");
                if wanted(&event) {
                    return event;
                }
            }
        };
        timeout(Duration::from_secs(20), search)
            .await
            .expect("mpv no avisa")
    }

    #[tokio::test]
    #[ignore = "abre mpv"]
    async fn controla_mpv_sin_cerrarlo_entre_videos() {
        let (send, mut events) = start();
        let tell = |command| send.unbounded_send(command).unwrap();
        tell(Command::Load(load(1, "av://lavfi:testsrc=duration=60")));
        until(&mut events, |e| *e == Event::Playing(1)).await;
        tell(Command::Pause(true));
        until(
            &mut events,
            |e| matches!(e, Event::Status(1, s) if s.paused),
        )
        .await;

        // El siguiente empieza sin la pausa, salta y llega a su final.
        let mut second = load(2, "av://lavfi:testsrc=duration=8");
        second.start = 2;
        tell(Command::Load(second));
        let first = until(&mut events, |e| matches!(e, Event::Status(2, _))).await;
        assert!(
            matches!(first, Event::Status(2, s) if !s.paused && s.position >= 2),
            "{first:?}"
        );
        tell(Command::Seek(6));
        until(
            &mut events,
            |e| matches!(e, Event::Status(2, s) if s.position >= 6),
        )
        .await;
        until(&mut events, |e| *e == Event::Ended(2, Ok(()))).await;

        // Sigue abierto, y un fallo tampoco lo cierra.
        tell(Command::Load(load(3, "no-existe.mkv")));
        until(&mut events, |e| matches!(e, Event::Ended(3, Err(_)))).await;
        tell(Command::Load(load(4, "av://lavfi:testsrc=duration=60")));
        until(&mut events, |e| *e == Event::Playing(4)).await;
    }

    #[tokio::test]
    #[ignore = "usa la red y abre mpv"]
    async fn un_video_inexistente_da_un_error_claro() {
        let (send, mut events) = start();
        let url = "https://www.youtube.com/watch?v=AAAAAAAAAAA";
        send.unbounded_send(Command::Load(load(1, url))).unwrap();
        let end = until(&mut events, |e| matches!(e, Event::Ended(..))).await;
        assert!(
            matches!(&end, Event::Ended(1, Err(Error::Player(m))) if m.contains("unavailable")),
            "{end:?}"
        );
    }
}

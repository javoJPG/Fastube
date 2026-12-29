//! Reproduce vídeos en una ventana de `mpv` y la controla por su canal IPC.

use std::fmt;
use std::io;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use iced::futures::channel::mpsc::{Sender, UnboundedReceiver};
use iced::futures::future::{BoxFuture, pending, ready};
use iced::futures::{FutureExt, SinkExt, Stream, StreamExt};
use iced::stream;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
use tokio::process::{Child, Command as Process};
use tokio::time::{Instant, sleep, timeout};

use super::CREATE_NO_WINDOW;
use super::native::Host;
use super::resolver::{Media, Resolver, Subtitle};
use super::tools::Tools;
use crate::error::{Error, Tool};
use crate::models::{Video, VideoId};

/// Espera máxima hasta que `mpv` abre su canal; suele tardar unos 0,3 s.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Tras cortar el canal, lo que se espera a que `mpv` termine por su cuenta.
const EXIT_TIMEOUT: Duration = Duration::from_secs(5);

/// Altura máxima de la imagen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "u16", into = "u16")]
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

    /// Para `yt-dlp`.
    pub fn format(self) -> String {
        format!("bv*[height<={0}]+ba/b[height<={0}]", self.0)
    }
}

impl TryFrom<u16> for Quality {
    type Error = &'static str;

    fn try_from(height: u16) -> Result<Self, Self::Error> {
        let known = Self::ALL.contains(&Self(height));
        known.then_some(Self(height)).ok_or("calidad no válida")
    }
}

impl From<Quality> for u16 {
    fn from(quality: Quality) -> Self {
        quality.0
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
    /// Presente si se puede intentar la vía rápida.
    video: Option<VideoId>,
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
            // Los directos, sin duración, necesitan la vía lenta.
            video: video.duration_s.map(|_| video.id.clone()),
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
    /// De 0 a 100.
    Volume(u8),
    Mute(bool),
    /// En tanto por ciento.
    Speed(u16),
    /// El número de un [`Track`], o ninguno.
    Subtitles(Option<i64>),
    /// Muestra los controles propios de `mpv` al mover el ratón.
    Controls(bool),
    /// Sin imagen sigue el sonido, y no se descarga ni se dibuja el vídeo.
    Picture(bool),
}

/// Con qué se abre `mpv`.
#[derive(Debug, Clone, Copy)]
pub struct Setup {
    /// Dónde dibuja el vídeo; sin ella, en su propia ventana.
    pub host: Option<Host>,
    pub volume: u8,
    pub muted: bool,
}

/// Unos subtítulos disponibles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub id: i64,
    pub name: String,
    /// Código del idioma: `es`, `en-US`.
    pub language: String,
}

/// Lo que el usuario hace sobre el vídeo y decide Fastube.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Click,
    Fullscreen,
    Escape,
    Next,
    Subtitles,
    Close,
}

impl Input {
    /// Tecla de `mpv`, y nombre con el que avisa.
    const KEYS: [(&str, &str, Self); 6] = [
        ("MBTN_LEFT", "clic", Self::Click),
        ("f", "pantalla", Self::Fullscreen),
        ("ESC", "salir", Self::Escape),
        ("n", "siguiente", Self::Next),
        ("c", "subtitulos", Self::Subtitles),
        ("q", "cerrar", Self::Close),
    ];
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
    /// Volumen, y si está silenciado.
    Volume(u8, bool),
    /// Subtítulos que hay, y el elegido.
    Tracks(u64, Vec<Track>, Option<i64>),
    Input(Input),
    /// Llegó al final o no se pudo reproducir. `mpv` sigue abierto.
    Ended(u64, Result<(), Error>),
    /// `mpv` ya no está: el usuario lo cerró o hubo un error.
    Closed(Result<(), Error>),
}

/// Abre `mpv` y obedece las órdenes. Al descartar el flujo se cierra `mpv`.
pub fn open(
    commands: UnboundedReceiver<Command>,
    resolver: Resolver,
    setup: Setup,
) -> impl Stream<Item = Event> {
    stream::channel(16, async move |mut events: Sender<Event>| {
        let result = run(commands, &resolver, setup, &mut events).await;
        let _ = events.send(Event::Closed(result)).await;
    })
}

async fn run(
    mut commands: UnboundedReceiver<Command>,
    resolver: &Resolver,
    setup: Setup,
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
        .args(arguments(&pipe, setup))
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
    // Consulta de la vía rápida; cambiar de vídeo la sustituye.
    let mut resolving: BoxFuture<'static, Option<Arc<Media>>> = pending().boxed();
    let mut messages = greeting();
    while write.write_all(&encode(&messages)).await.is_ok() {
        messages = tokio::select! {
            line = lines.next_segment() => {
                // Al cerrarse `mpv`, Windows da un error en vez de un final.
                let Ok(Some(line)) = line else { break };
                let (event, answer) = session.hear(&line);
                if let Some(event) = event {
                    let _ = events.send(event).await;
                }
                if let Some((id, quality)) = session.rejected.take() {
                    resolver.forget(&id, quality);
                }
                answer
            }
            media = &mut resolving => {
                resolving = pending().boxed();
                session.open(media.as_deref())
            }
            command = commands.next() => {
                let Some(command) = command else { return Ok(()) };
                if let Command::Load(load) = &command {
                    resolving = match &load.video {
                        Some(id) => resolver.clone().resolve(id.clone(), load.quality).boxed(),
                        None => ready(None).boxed(),
                    };
                }
                session.tell(command)
            }
        };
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

fn arguments(pipe: &str, setup: Setup) -> Vec<String> {
    let mut arguments = vec![
        // Sigue abierto entre un vídeo y el siguiente.
        "--idle=yes".to_owned(),
        "--force-window=immediate".to_owned(),
        // Sin el cartel de «suelta aquí un archivo» mientras se abre el vídeo.
        "--script-opts-append=osc-idlescreen=no".to_owned(),
        "--hwdec=auto-safe".to_owned(),
        // Reescala de forma más simple: un tercio menos de procesador y 50 MB menos.
        "--profile=fast".to_owned(),
        // Por defecto guarda hasta 200 MB de vídeo en memoria.
        "--demuxer-max-bytes=64MiB".to_owned(),
        "--demuxer-max-back-bytes=16MiB".to_owned(),
        "--ytdl-raw-options=js-runtimes=node".to_owned(),
        format!("--input-ipc-server={pipe}"),
        "--volume-max=100".to_owned(),
        format!("--volume={}", setup.volume.min(100)),
        format!("--mute={}", if setup.muted { "yes" } else { "no" }),
    ];
    if let Some(host) = setup.host {
        arguments.push(format!("--wid={}", host.id()));
        // Fastube tiene los suyos debajo del vídeo.
        arguments.push("--script-opts-append=osc-visibility=never".to_owned());
        arguments.push("--window-dragging=no".to_owned());
    }
    arguments
}

/// `mpv` lee un objeto JSON por línea.
fn encode(messages: &[Value]) -> Vec<u8> {
    messages
        .iter()
        .flat_map(|message| format!("{message}\n").into_bytes())
        .collect()
}

/// Teclas y avisos que se piden a `mpv` al abrirlo.
fn greeting() -> Vec<Value> {
    let mut messages = vec![
        json!({"command": ["request_log_messages", "error"]}),
        // YouTube frena las descargas que se piden en trozos mayores.
        json!({"command": ["set_property", "curl-max-request-size", 10_485_760]}),
        json!({"command": ["set_property", "stream-lavf-o", {"request_size": "10485760"}]}),
    ];
    for (key, name, _) in Input::KEYS {
        let send = format!("script-message fastube {name}");
        messages.push(json!({"command": ["keybind", key, send]}));
    }
    for (key, action) in [
        // Dos clics seguidos ya los reconoce Fastube.
        ("MBTN_LEFT_DBL", "ignore"),
        ("UP", "add volume 5"),
        ("DOWN", "add volume -5"),
        ("k", "cycle pause"),
        ("j", "seek -10"),
        ("l", "seek 10"),
        // Guardaría una captura en cualquier carpeta.
        ("s", "ignore"),
    ] {
        messages.push(json!({"command": ["keybind", key, action]}));
    }
    let watched = [
        "pause",
        "time-pos",
        "duration",
        "paused-for-cache",
        "volume",
        "mute",
        "track-list",
    ];
    for (id, name) in watched.into_iter().enumerate() {
        messages.push(json!({"command": ["observe_property", id + 1, name]}));
    }
    messages
}

/// Direcciones para `mpv`, que las lee como un solo archivo.
fn edl(streams: &[String]) -> String {
    let streams: Vec<String> = streams
        .iter()
        .map(|url| format!("!new_stream;!no_clip;!no_chapters;{}", quote(url)))
        .collect();
    format!("edl://{}", streams.join(";"))
}

/// Se descargan solo si se eligen.
fn add_subtitle(subtitle: &Subtitle) -> Value {
    let codec = match subtitle.format.as_str() {
        "srt" => "subrip",
        "vtt" => "webvtt",
        other => other,
    };
    let url = format!(
        "edl://!no_clip;!delay_open,media_type=sub,codec={};{}",
        quote(codec),
        quote(&subtitle.url)
    );
    json!({"command": ["sub-add", url, "auto", subtitle.name, subtitle.language]})
}

/// `%longitud%texto`: así ningún carácter tiene un significado especial.
fn quote(text: &str) -> String {
    format!("%{}%{text}", text.len())
}

/// Traduce entre Fastube y los mensajes de `mpv`.
#[derive(Default)]
struct Session {
    load: Option<Load>,
    /// Abierto por la vía rápida: si falla, queda la lenta.
    fast: bool,
    /// Lo que se consultó y no sirvió.
    rejected: Option<(VideoId, Quality)>,
    /// Capítulos y subtítulos, para cuando se abra.
    extras: Vec<Value>,
    /// Número que `mpv` le ha dado; así se ignora el final de los anteriores.
    entry: Option<u64>,
    /// Ya se ve la imagen o se oye el sonido.
    started: bool,
    /// Ya se avisó de que empezó.
    announced: bool,
    problem: Option<String>,
    status: Status,
    sent: Option<Status>,
    tracks: (Vec<Track>, Option<i64>),
    volume: (u8, bool),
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
    #[serde(default)]
    args: Vec<String>,
}

impl Session {
    fn number(&self) -> u64 {
        self.load.as_ref().map_or(0, |load| load.number)
    }

    fn tell(&mut self, command: Command) -> Vec<Value> {
        match command {
            Command::Load(load) => {
                *self = Self {
                    load: Some(load),
                    volume: self.volume,
                    ..Self::default()
                };
                vec![
                    json!({"command": ["stop"]}),
                    // La pausa se mantendría de un vídeo a otro.
                    json!({"command": ["set_property", "pause", false]}),
                ]
            }
            Command::Pause(paused) => {
                vec![json!({"command": ["set_property", "pause", paused]})]
            }
            Command::Seek(second) => vec![json!({"command": ["seek", second, "absolute"]})],
            Command::Volume(volume) => {
                vec![json!({"command": ["set_property", "volume", volume]})]
            }
            Command::Mute(muted) => vec![json!({"command": ["set_property", "mute", muted]})],
            Command::Speed(percent) => {
                vec![json!({"command": ["set_property", "speed", f64::from(percent) / 100.0]})]
            }
            Command::Subtitles(track) => {
                let track = track.map_or(json!("no"), Value::from);
                vec![json!({"command": ["set_property", "sid", track]})]
            }
            Command::Picture(shown) => {
                let track = if shown { "auto" } else { "no" };
                vec![json!({"command": ["set_property", "vid", track]})]
            }
            Command::Controls(shown) => {
                let shown = if shown { "auto" } else { "never" };
                vec![
                    json!({"command": ["script-message-to", "osc", "osc-visibility", shown, "no-osd"]}),
                ]
            }
        }
    }

    /// Abre el vídeo con lo consultado o, si no hay nada, deja que `mpv` llame a
    /// `yt-dlp`.
    fn open(&mut self, media: Option<&Media>) -> Vec<Value> {
        let Some(load) = &self.load else {
            return Vec::new();
        };
        let mut options = json!({
            "start": load.start.to_string(),
            "force-media-title": load.title,
        });
        self.fast = media.is_some();
        self.extras.clear();
        let url = match media {
            Some(media) => {
                if let Some(agent) = &media.user_agent {
                    options["user-agent"] = json!(agent);
                }
                if !media.chapters.is_empty() {
                    let chapters: Vec<Value> = media
                        .chapters
                        .iter()
                        .map(|c| json!({"title": c.title.as_deref().unwrap_or(""), "time": c.start_time}))
                        .collect();
                    self.extras
                        .push(json!({"command": ["set_property", "chapter-list", chapters]}));
                }
                self.extras.extend(media.subtitles.iter().map(add_subtitle));
                edl(&media.streams)
            }
            None => {
                options["ytdl-format"] = json!(load.quality.format());
                load.url.clone()
            }
        };
        vec![json!({
            "command": {"name": "loadfile", "url": url, "flags": "replace", "options": options},
            "request_id": load.number,
        })]
    }

    /// Lo que hay que contar a Fastube y lo que hay que responder a `mpv`.
    fn hear(&mut self, line: &[u8]) -> (Option<Event>, Vec<Value>) {
        let Ok(reply) = serde_json::from_slice::<Reply>(line) else {
            return (None, Vec::new());
        };
        let number = self.number();
        let Some(event) = &reply.event else {
            // Solo las cargas llevan un número distinto de 0.
            if number == 0 || reply.request_id != Some(number) {
                return (None, Vec::new());
            }
            self.entry = reply.data["playlist_entry_id"].as_u64();
            return match reply.error.as_deref() {
                Some("success") => (None, Vec::new()),
                error => self.failed(error.unwrap_or("sin respuesta")),
            };
        };
        let current = self.entry.is_some() && self.entry == reply.playlist_entry_id;
        match (event.as_str(), reply.reason.as_deref()) {
            ("property-change", _) => {
                let name = reply.name.unwrap_or_default();
                (self.property(&name, &reply.data), Vec::new())
            }
            ("client-message", _) => {
                let input = match reply.args.as_slice() {
                    [app, name] if app == "fastube" => {
                        Input::KEYS.iter().find(|(_, known, _)| known == name)
                    }
                    _ => None,
                };
                (input.map(|(_, _, input)| Event::Input(*input)), Vec::new())
            }
            ("file-loaded", _) if self.entry.is_some() => (None, std::mem::take(&mut self.extras)),
            ("playback-restart", _) if self.entry.is_some() && !self.started => {
                self.started = true;
                let first = !std::mem::replace(&mut self.announced, true);
                (first.then_some(Event::Playing(number)), Vec::new())
            }
            ("log-message", _) => {
                if self.problem.is_none() {
                    self.problem = reply.text.as_deref().and_then(error_detail);
                }
                (None, Vec::new())
            }
            ("end-file", Some("eof")) if current => {
                self.stopped();
                (Some(Event::Ended(number, Ok(()))), Vec::new())
            }
            ("end-file", Some("error")) if current => {
                self.failed(reply.file_error.as_deref().unwrap_or("error de mpv"))
            }
            // Incluye los finales de los vídeos sustituidos y el cierre de `mpv`.
            _ => (None, Vec::new()),
        }
    }

    fn stopped(&mut self) {
        self.started = false;
        self.entry = None;
    }

    /// Si era la vía rápida, sigue por la lenta desde donde iba.
    fn failed(&mut self, detail: &str) -> (Option<Event>, Vec<Value>) {
        let started = self.started;
        self.stopped();
        if self.fast
            && let Some(load) = &mut self.load
        {
            if started {
                load.start = self.status.position;
            }
            self.rejected = load.video.clone().map(|id| (id, load.quality));
            self.problem = None;
            return (None, self.open(None));
        }
        // El motivo de `yt-dlp` explica más que el de `mpv`.
        let detail = self.problem.take().unwrap_or_else(|| detail.to_owned());
        let end = Event::Ended(self.number(), Err(Error::Player(detail)));
        (Some(end), Vec::new())
    }

    /// `mpv` avisa en cada fotograma; solo interesa si cambia algo visible.
    fn property(&mut self, name: &str, data: &Value) -> Option<Event> {
        match name {
            "volume" | "mute" => {
                let (volume, muted) = &mut self.volume;
                if let Some(value) = data.as_f64() {
                    *volume = value.clamp(0.0, 100.0).round() as u8;
                }
                *muted = data.as_bool().unwrap_or(*muted);
                return Some(Event::Volume(*volume, *muted));
            }
            "track-list" => {
                let tracks = subtitles(data);
                if self.entry.is_none() || self.tracks == tracks {
                    return None;
                }
                self.tracks = tracks.clone();
                return Some(Event::Tracks(self.number(), tracks.0, tracks.1));
            }
            _ => {}
        }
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
        Some(Event::Status(self.number(), self.status))
    }
}

/// Los subtítulos de `track-list`, y el que está puesto.
fn subtitles(tracks: &Value) -> (Vec<Track>, Option<i64>) {
    let mut found = Vec::new();
    let mut chosen = None;
    for track in tracks.as_array().into_iter().flatten() {
        let Some(id) = track["id"].as_i64().filter(|_| track["type"] == "sub") else {
            continue;
        };
        if track["selected"] == true {
            chosen = Some(id);
        }
        let text = |name: &str| track[name].as_str().unwrap_or_default().to_owned();
        let (title, language) = (text("title"), text("lang"));
        found.push(Track {
            id,
            name: if title.is_empty() {
                language.clone()
            } else {
                title
            },
            language,
        });
    }
    (found, chosen)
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

/// Las pruebas con `mpv` de verdad van de una en una.
#[cfg(test)]
pub static ONE_MPV: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[cfg(test)]
mod tests {
    use super::*;
    use iced::futures::channel::mpsc::{UnboundedSender, unbounded};

    const SETUP: Setup = Setup {
        host: None,
        volume: 0,
        muted: true,
    };

    /// Mensajes reales de `mpv` 0.42.
    #[test]
    fn cuenta_lo_que_se_hace_sobre_el_video() {
        let mut session = Session::default();
        let mut hear = |line: &str| session.hear(line.as_bytes()).0;
        assert_eq!(
            hear(r#"{"event":"client-message","args":["fastube","clic"]}"#),
            Some(Event::Input(Input::Click))
        );
        assert_eq!(hear(r#"{"event":"client-message","args":["osc-x"]}"#), None);
        assert_eq!(
            hear(r#"{"event":"property-change","name":"volume","data":64.6}"#),
            Some(Event::Volume(65, false))
        );
        assert_eq!(
            hear(r#"{"event":"property-change","name":"mute","data":true}"#),
            Some(Event::Volume(65, true))
        );

        let tracks = r#"{"event":"property-change","name":"track-list","data":[
            {"id":1,"type":"video","selected":true},
            {"id":1,"type":"sub","selected":false,"title":"Spanish","lang":"es"},
            {"id":2,"type":"sub","selected":true,"lang":"en"}]}"#;
        assert_eq!(hear(tracks), None, "aún no hay ningún vídeo");
        session.tell(Command::Load(load(1, "a")));
        let loaded = r#"{"data":{"playlist_entry_id":1},"request_id":1,"error":"success"}"#;
        session.hear(loaded.as_bytes());
        let Some(Event::Tracks(1, found, Some(2))) = session.hear(tracks.as_bytes()).0 else {
            panic!("no da los subtítulos");
        };
        assert_eq!((found.len(), found[0].name.as_str()), (2, "Spanish"));
        assert_eq!(session.hear(tracks.as_bytes()).0, None, "no se repite");
    }

    fn load(number: u64, url: &str) -> Load {
        Load {
            number,
            video: None,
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
        let mut hear = |line: &str| session.hear(line.as_bytes()).0;
        assert_eq!(hear(r#"{"event":"idle"}"#), None);
        assert_eq!(hear("no es json"), None);

        session.tell(Command::Load(load(1, "a")));
        let sent = session.open(None);
        assert_eq!(sent[0]["command"]["options"]["start"], "0");
        let mut hear = |line: &str| session.hear(line.as_bytes()).0;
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
        session.open(None);
        let mut hear = |line: &str| session.hear(line.as_bytes()).0;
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

    /// Si las direcciones no sirven, se recurre a `yt-dlp` una sola vez.
    #[test]
    fn la_via_rapida_tiene_repuesto() {
        let id = VideoId::try_from("5C_HPTJg5ek".to_owned()).unwrap();
        let mut session = Session::default();
        session.tell(Command::Load(Load {
            video: Some(id.clone()),
            ..load(1, "https://lenta")
        }));
        let media = Media::test(&["https://v;x", "https://a"]);
        let url = session.open(Some(&media))[0]["command"]["url"].clone();
        assert_eq!(
            url,
            "edl://!new_stream;!no_clip;!no_chapters;%11%https://v;x;!new_stream;!no_clip;!no_chapters;%9%https://a"
        );
        session.hear(br#"{"data":{"playlist_entry_id":1},"request_id":1,"error":"success"}"#);
        let (_, extras) = session.hear(br#"{"event":"file-loaded"}"#);
        assert_eq!(extras.len(), 2, "capítulos y un subtítulo");
        assert_eq!(
            session.hear(br#"{"event":"playback-restart"}"#).0,
            Some(Event::Playing(1))
        );
        session.hear(br#"{"event":"property-change","name":"time-pos","data":42.5}"#);

        let (event, retry) =
            session.hear(br#"{"event":"end-file","reason":"error","playlist_entry_id":1}"#);
        assert_eq!(event, None);
        assert_eq!(retry[0]["command"]["url"], "https://lenta");
        assert_eq!(retry[0]["command"]["options"]["start"], "42");
        assert_eq!(session.rejected, Some((id, Quality(360))));
        session.hear(br#"{"data":{"playlist_entry_id":2},"request_id":1,"error":"success"}"#);
        assert_eq!(
            session.hear(br#"{"event":"playback-restart"}"#).0,
            None,
            "ya se avisó"
        );
        let (event, retry) =
            session.hear(br#"{"event":"end-file","reason":"error","playlist_entry_id":2}"#);
        assert!(matches!(event, Some(Event::Ended(1, Err(_)))) && retry.is_empty());
    }

    fn start() -> (UnboundedSender<Command>, impl Stream<Item = Event> + Unpin) {
        let (sender, commands) = unbounded();
        (sender, Box::pin(open(commands, Resolver::default(), SETUP)))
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
        timeout(Duration::from_secs(30), search)
            .await
            .expect("mpv no avisa")
    }

    #[tokio::test]
    #[ignore = "abre mpv"]
    async fn controla_mpv_sin_cerrarlo_entre_videos() {
        let _turn = ONE_MPV.lock().await;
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
    async fn la_via_rapida_abre_antes() {
        let _turn = ONE_MPV.lock().await;
        let video = |number, id: &str| {
            let id = VideoId::try_from(id.to_owned()).unwrap();
            Load {
                // Si se recurriera a la vía lenta, fallaría.
                url: "no-existe.mkv".to_owned(),
                video: Some(id),
                ..load(number, "")
            }
        };
        let resolver = Resolver::default();
        resolver.clone().warm(Quality(360)).await;
        sleep(Duration::from_secs(6)).await;
        let (send, commands) = unbounded();
        let mut events = Box::pin(open(commands, resolver.clone(), SETUP));
        let tell = |command| send.unbounded_send(command).unwrap();

        let time = Instant::now();
        tell(Command::Load(video(1, "aircAruvnKk")));
        until(&mut events, |e| *e == Event::Playing(1)).await;
        println!("con yt-dlp listo: {:.1?}", time.elapsed());
        assert!(time.elapsed() < Duration::from_secs(12));
        tell(Command::Seek(900));
        until(
            &mut events,
            |e| matches!(e, Event::Status(1, s) if s.position >= 902),
        )
        .await;

        let next = VideoId::try_from("5C_HPTJg5ek".to_owned()).unwrap();
        // Puede tocar dos veces una dirección limitada.
        while resolver
            .clone()
            .resolve(next.clone(), Quality(360))
            .await
            .is_none()
        {}
        let time = Instant::now();
        tell(Command::Load(video(2, "5C_HPTJg5ek")));
        until(&mut events, |e| *e == Event::Playing(2)).await;
        println!("ya consultado: {:.1?}", time.elapsed());
        assert!(time.elapsed() < Duration::from_secs(4));
    }

    /// No tienen duración, y solo se abren por la vía lenta.
    #[tokio::test]
    #[ignore = "usa la red y abre mpv"]
    async fn abre_un_directo() {
        let _turn = ONE_MPV.lock().await;
        let page = crate::services::youtube::search("live news stream 24/7".into()).await;
        let videos = page.unwrap().videos;
        let live = videos.iter().find(|video| video.duration_s.is_none());
        let (send, mut events) = start();
        let load = Load::new(1, live.expect("ningún directo"), Quality(360), 0);
        send.unbounded_send(Command::Load(load)).unwrap();
        until(&mut events, |e| *e == Event::Playing(1)).await;
        until(
            &mut events,
            |e| matches!(e, Event::Status(1, s) if !s.buffering),
        )
        .await;
    }

    #[tokio::test]
    #[ignore = "usa la red y abre mpv"]
    async fn un_video_inexistente_da_un_error_claro() {
        let _turn = ONE_MPV.lock().await;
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

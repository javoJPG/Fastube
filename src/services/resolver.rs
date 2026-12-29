//! Obtiene con `yt-dlp` las direcciones que necesita `mpv`, lo antes posible.
//!
//! `yt-dlp.exe` tarda unos 4 s solo en arrancar, así que se tiene uno abierto que
//! espera la dirección del vídeo. Es la vía rápida: si no sirve para un vídeo,
//! `mpv` lo abre por su cuenta con `yt-dlp`, más despacio.

use std::collections::BTreeMap;
use std::num::NonZeroUsize;
use std::process::Stdio;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use iced::futures::FutureExt;
use iced::futures::future::{BoxFuture, Shared, join_all};
use lru::LruCache;
use reqwest::header::{RANGE, USER_AGENT};
use reqwest::{Client, StatusCode, Url};
use serde::Deserialize;
use tokio::io::AsyncWriteExt;
use tokio::process::{Child, Command};
use tokio::time::{sleep, timeout};

use super::CREATE_NO_WINDOW;
use super::player::Quality;
use super::tools::Tools;
use crate::error::Tool;
use crate::models::VideoId;

const TIMEOUT: Duration = Duration::from_secs(20);
/// YouTube da direcciones que caducan a las 6 horas.
const FRESH: Duration = Duration::from_secs(3 * 3600);
const MAX_CACHED: NonZeroUsize = NonZeroUsize::new(20).unwrap();
/// Una de cada cuatro consultas da direcciones limitadas; repetirla suele bastar.
const ATTEMPTS: usize = 3;
/// Espera máxima razonable hasta que YouTube permite descargar.
const MAX_WAIT: f64 = 10.0;
const CHECK_TIMEOUT: Duration = Duration::from_secs(5);

/// Lo que `mpv` necesita para abrir un vídeo sin preguntar a `yt-dlp`.
#[derive(Debug, Clone, PartialEq)]
pub struct Media {
    /// Imagen y sonido, o uno solo con ambos.
    pub streams: Vec<String>,
    pub user_agent: Option<String>,
    pub subtitles: Vec<Subtitle>,
    pub chapters: Vec<Chapter>,
    /// Momento desde el que se puede descargar, en segundos desde 1970.
    available_at: f64,
}

impl Media {
    /// YouTube pide a veces una pausa antes de empezar a descargar.
    async fn wait(&self) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let wait = (self.available_at - now.as_secs_f64()).clamp(0.0, MAX_WAIT);
        sleep(Duration::from_secs_f64(wait)).await;
    }
}

#[cfg(test)]
impl Media {
    pub fn test(streams: &[&str]) -> Self {
        Self {
            streams: streams.iter().map(|url| (*url).to_owned()).collect(),
            user_agent: None,
            subtitles: vec![Subtitle {
                language: "es".into(),
                name: "Spanish".into(),
                format: "srt".into(),
                url: "https://s".into(),
            }],
            chapters: vec![Chapter {
                title: None,
                start_time: 0.0,
            }],
            available_at: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subtitle {
    pub language: String,
    pub name: String,
    pub format: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Chapter {
    pub title: Option<String>,
    pub start_time: f64,
}

type Key = (VideoId, Quality);
type Answer = Shared<BoxFuture<'static, Option<Arc<Media>>>>;

/// Las copias comparten el proceso en espera y lo ya consultado.
#[derive(Clone, Default)]
pub struct Resolver(Arc<Mutex<Inner>>);

struct Inner {
    spare: Option<(Quality, Child)>,
    answers: LruCache<Key, (Instant, Answer)>,
}

impl Default for Inner {
    fn default() -> Self {
        Self {
            spare: None,
            answers: LruCache::new(MAX_CACHED),
        }
    }
}

impl Resolver {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Deja un `yt-dlp` listo para el próximo vídeo, si no lo hay ya.
    pub async fn warm(self, quality: Quality) {
        self.prepare(quality);
    }

    fn prepare(&self, quality: Quality) {
        let mut inner = self.lock();
        let ready = inner.spare.as_mut().is_some_and(|(prepared, child)| {
            *prepared == quality && matches!(child.try_wait(), Ok(None))
        });
        if !ready {
            // El anterior termina solo al cerrarse su entrada.
            inner.spare = start(quality).map(|child| (quality, child));
        }
    }

    /// Pregunta con el que esté listo y deja arrancando el siguiente.
    async fn ask(&self, url: &str, quality: Quality) -> Option<Media> {
        self.prepare(quality);
        let (_, child) = self.lock().spare.take()?;
        self.prepare(quality);
        let output = timeout(TIMEOUT, ask(child, url)).await.ok()??;
        parse(&output)
    }

    /// `None` si hay que recurrir a la vía lenta.
    pub async fn resolve(self, id: VideoId, quality: Quality) -> Option<Arc<Media>> {
        self.answer(id, quality).await
    }

    /// Empieza de cero, porque ha cambiado algún programa.
    pub fn reset(&self) {
        let mut inner = self.lock();
        inner.spare = None;
        inner.answers.clear();
    }

    /// Olvida lo consultado, porque no sirvió.
    pub fn forget(&self, id: &VideoId, quality: Quality) {
        self.lock().answers.pop(&(id.clone(), quality));
    }

    /// La consulta ya hecha o en curso, o una nueva.
    fn answer(&self, id: VideoId, quality: Quality) -> Answer {
        let key = (id, quality);
        let mut inner = self.lock();
        if let Some((at, answer)) = inner.answers.get(&key)
            && at.elapsed() < FRESH
        {
            return answer.clone();
        }
        let resolver = self.clone();
        let url = key.0.watch_url();
        let asked = key.clone();
        // En su propia tarea, para que termine aunque ya nadie la espere: matar a
        // `yt-dlp` a medias dejaría sus archivos temporales en el disco.
        let task = tokio::spawn(async move {
            let mut media = None;
            for _ in 0..ATTEMPTS {
                // Sin respuesta, preguntar otra vez no cambiaría nada.
                let Some(answer) = resolver.ask(&url, quality).await else {
                    break;
                };
                if complete(&answer).await {
                    media = Some(Arc::new(answer));
                    break;
                }
            }
            if media.is_none() {
                resolver.forget(&asked.0, quality);
            }
            media
        });
        let answer = task.map(|result| result.ok().flatten()).boxed().shared();
        inner.answers.put(key, (Instant::now(), answer.clone()));
        answer
    }
}

/// Abre `yt-dlp`, que se queda esperando una dirección.
fn start(quality: Quality) -> Option<Child> {
    let tools = Tools::detect();
    Command::new(tools.find(Tool::YtDlp).ok()?)
        .args(arguments(quality))
        .env("PATH", tools.path_var())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()
}

fn arguments(quality: Quality) -> [String; 13] {
    [
        "--no-warnings",
        "--dump-single-json",
        "--no-playlist",
        "--js-runtimes=node",
        // Este cliente no necesita resolver los acertijos de JavaScript ni la
        // espera del de televisión. HLS solo hace falta en los directos.
        "--extractor-args=youtube:player_client=visionos;skip=hls",
        "--write-subs",
        "--sub-langs=all,-live_chat",
        "--sub-format=ass/srt/best",
        "--format",
        &quality.format(),
        "--retries=1",
        "--batch-file",
        "-",
    ]
    .map(str::to_owned)
}

/// A veces YouTube solo deja descargar el principio: se comprueba pidiendo el final.
async fn complete(media: &Media) -> bool {
    static CLIENT: LazyLock<Option<Client>> =
        LazyLock::new(|| Client::builder().timeout(CHECK_TIMEOUT).build().ok());
    let Some(client) = &*CLIENT else { return false };
    media.wait().await;
    let checks = media.streams.iter().map(|url| async move {
        let end = Url::parse(url).ok().and_then(|url| {
            let (_, size) = url.query_pairs().find(|(name, _)| name == "clen")?;
            size.parse::<u64>().ok()?.checked_sub(1)
        });
        // Sin tamaño conocido, más allá de lo que se permite a las limitadas.
        let byte = end.unwrap_or(2_000_000);
        let mut request = client
            .get(url)
            .header(RANGE, format!("bytes={byte}-{byte}"));
        if let Some(agent) = &media.user_agent {
            request = request.header(USER_AGENT, agent);
        }
        request.send().await.is_ok_and(|response| {
            matches!(
                response.status(),
                StatusCode::PARTIAL_CONTENT | StatusCode::RANGE_NOT_SATISFIABLE
            )
        })
    });
    join_all(checks).await.into_iter().all(|complete| complete)
}

async fn ask(mut child: Child, url: &str) -> Option<Vec<u8>> {
    let mut stdin = child.stdin.take()?;
    stdin.write_all(format!("{url}\n").as_bytes()).await.ok()?;
    // No empieza hasta que se cierra la entrada.
    drop(stdin);
    Some(child.wait_with_output().await.ok()?.stdout)
}

#[derive(Deserialize)]
struct Info {
    #[serde(default)]
    is_live: Option<bool>,
    requested_formats: Option<Vec<Format>>,
    chapters: Option<Vec<Chapter>>,
    requested_subtitles: Option<BTreeMap<String, RawSubtitle>>,
    /// Por idioma, en varios formatos.
    automatic_captions: Option<BTreeMap<String, Vec<RawSubtitle>>>,
    /// Si imagen y sonido van juntos, los datos están aquí mismo.
    #[serde(flatten)]
    single: Option<Format>,
}

#[derive(Deserialize)]
struct Format {
    url: String,
    protocol: String,
    #[serde(default)]
    http_headers: BTreeMap<String, String>,
    available_at: Option<f64>,
}

#[derive(Deserialize)]
struct RawSubtitle {
    ext: String,
    url: Option<String>,
    name: Option<String>,
}

/// Final del código del idioma en el que se habla.
const ORIGINAL: &str = "-orig";

/// `Spanish (Latin America)` → `Español (Latin America)`.
fn in_spanish(name: &str) -> String {
    const NAMES: [(&str, &str); 12] = [
        ("Spanish", "Español"),
        ("English", "Inglés"),
        ("Portuguese", "Portugués"),
        ("French", "Francés"),
        ("German", "Alemán"),
        ("Italian", "Italiano"),
        ("Japanese", "Japonés"),
        ("Korean", "Coreano"),
        ("Chinese", "Chino"),
        ("Russian", "Ruso"),
        ("Arabic", "Árabe"),
        ("Hindi", "Hindi"),
    ];
    NAMES
        .iter()
        .find_map(|(english, spanish)| Some(format!("{spanish}{}", name.strip_prefix(english)?)))
        .unwrap_or_else(|| name.to_owned())
}

fn parse(json: &[u8]) -> Option<Media> {
    let info: Info = serde_json::from_slice(json).ok()?;
    let formats = match info.requested_formats {
        Some(formats) if !formats.is_empty() => formats,
        _ => vec![info.single?],
    };
    let direct = |format: &Format| format.protocol == "https" && format.url.starts_with("https://");
    if info.is_live == Some(true) || !formats.iter().all(direct) {
        return None;
    }
    let subtitle = |language: &str, raw: RawSubtitle| {
        Some(Subtitle {
            url: raw.url.filter(|url| url.starts_with("https://"))?,
            name: in_spanish(raw.name.as_deref().unwrap_or(language)),
            format: raw.ext,
            language: language.to_owned(),
        })
    };
    let mut subtitles: Vec<Subtitle> = info
        .requested_subtitles
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(language, raw)| subtitle(&language, raw))
        .collect();
    // De los automáticos solo sirve el del idioma en el que se habla: YouTube
    // rechaza las descargas de las traducciones (error 429).
    let automatic = info.automatic_captions.unwrap_or_default();
    let original = automatic.into_iter().find_map(|(language, formats)| {
        Some((language.strip_suffix(ORIGINAL)?.to_owned(), formats))
    });
    if let Some((language, formats)) = original
        && !subtitles
            .iter()
            .any(|known| known.language.split('-').next() == Some(&language))
        && let Some(raw) = formats.into_iter().find(|raw| raw.ext == "srt")
        && let Some(mut found) = subtitle(&language, raw)
    {
        found.name = format!("{} (automáticos)", found.name.replace(" (Original)", ""));
        subtitles.push(found);
    }
    Some(Media {
        user_agent: formats[0].http_headers.get("User-Agent").cloned(),
        available_at: formats
            .iter()
            .filter_map(|format| format.available_at)
            .fold(0.0, f64::max),
        streams: formats.into_iter().map(|format| format.url).collect(),
        subtitles,
        chapters: info.chapters.unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(id: &str) -> VideoId {
        VideoId::try_from(id.to_owned()).unwrap()
    }

    #[test]
    fn lee_las_direcciones() {
        let media = parse(
            br#"{"title":"t","is_live":false,"requested_formats":[
                {"url":"https://v","protocol":"https","available_at":5,"http_headers":{"User-Agent":"UA"},"vcodec":"av01"},
                {"url":"https://a","protocol":"https","available_at":7.5}],
              "chapters":[{"title":"Uno","start_time":0.0,"end_time":9.0},{"title":null,"start_time":9}],
              "requested_subtitles":{"es":{"ext":"srt","url":"https://s","name":"Spanish"},"x":{"ext":"json"}}}"#,
        )
        .unwrap();
        assert_eq!(media.streams, ["https://v", "https://a"]);
        assert_eq!(media.user_agent.as_deref(), Some("UA"));
        assert_eq!(media.available_at, 7.5);
        assert_eq!(media.chapters.len(), 2);
        assert_eq!(media.subtitles.len(), 1);

        let single = br#"{"url":"https://v","protocol":"https","requested_subtitles":null}"#;
        assert_eq!(parse(single).unwrap().streams, ["https://v"]);
    }

    #[test]
    fn completa_con_subtitulos_automaticos() {
        let names = |requested: &str| {
            let auto = |code: &str, name: &str| {
                format!(
                    r#""{code}":[{{"ext":"vtt","url":"https://v"}},{{"ext":"srt","url":"https://{code}","name":"{name}"}}]"#
                )
            };
            let json = format!(
                r#"{{"url":"https://v","protocol":"https","requested_subtitles":{requested},
                "automatic_captions":{{{},{},{},{}}}}}"#,
                auto("en", "English"),
                auto("en-orig", "English (Original)"),
                auto("es", "Spanish"),
                auto("fr", "French"),
            );
            let subtitles = parse(json.as_bytes()).unwrap().subtitles;
            subtitles.into_iter().map(|s| s.name).collect::<Vec<_>>()
        };
        assert_eq!(
            names("null"),
            ["Inglés (automáticos)"],
            "las traducciones no se pueden descargar"
        );
        assert_eq!(
            names(r#"{"es-419":{"ext":"srt","url":"https://m","name":"Spanish (Latin America)"}}"#),
            ["Español (Latin America)", "Inglés (automáticos)"]
        );
        let english = r#"{"en-GB":{"ext":"srt","url":"https://m","name":"English"}}"#;
        assert_eq!(names(english), ["Inglés"]);
    }

    #[test]
    fn deja_a_mpv_lo_que_no_es_directo() {
        for json in [
            "null",
            "",
            "{}",
            r#"{"url":"https://v","protocol":"m3u8_native"}"#,
            r#"{"url":"https://v","protocol":"https","is_live":true}"#,
            r#"{"url":"file:///c:/x","protocol":"https"}"#,
        ] {
            assert_eq!(parse(json.as_bytes()), None, "{json}");
        }
    }

    /// Servidor que responde a cada petición con el código dado.
    async fn server(status: &'static str) -> String {
        use tokio::io::AsyncReadExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = [0; 2048];
                let read = socket.read(&mut request).await.unwrap();
                let request = String::from_utf8_lossy(&request[..read]).to_lowercase();
                assert!(request.contains("range: bytes=99-99"), "{request}");
                let answer = format!("HTTP/1.1 {status}\r\ncontent-length: 0\r\n\r\n");
                socket.write_all(answer.as_bytes()).await.unwrap();
            }
        });
        format!("http://{address}/v?a=1&clen=100")
    }

    #[tokio::test]
    async fn detecta_las_direcciones_limitadas() {
        let good = server("206 Partial Content").await;
        let limited = server("403 Forbidden").await;
        assert!(complete(&Media::test(&[&good, &good])).await);
        assert!(!complete(&Media::test(&[&good, &limited])).await);
    }

    #[tokio::test]
    #[ignore = "usa la red"]
    async fn consulta_una_vez_y_deja_otro_listo() {
        let resolver = Resolver::default();
        let quality = Quality::default();
        resolver.clone().warm(quality).await;
        let first = resolver.clone().resolve(id("5C_HPTJg5ek"), quality);
        // Dos a la vez comparten la misma consulta.
        let second = resolver.clone().resolve(id("5C_HPTJg5ek"), quality);
        let (first, second) = tokio::join!(first, second);
        let first = first.unwrap();
        assert!(Arc::ptr_eq(&first, &second.unwrap()));
        assert_eq!(first.streams.len(), 2);
        assert!(!first.chapters.is_empty());
        assert!(resolver.lock().spare.is_some());

        let start = Instant::now();
        let again = resolver.clone().resolve(id("5C_HPTJg5ek"), quality).await;
        assert!(again.is_some() && start.elapsed() < Duration::from_millis(100));

        assert!(
            resolver
                .clone()
                .resolve(id("AAAAAAAAAAA"), quality)
                .await
                .is_none()
        );
        assert_eq!(
            resolver.lock().answers.len(),
            1,
            "los fallos no se recuerdan"
        );
    }
}

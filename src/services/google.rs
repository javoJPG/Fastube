//! La cuenta de Google, solo para leer: suscripciones, listas y «me gusta».
//!
//! Se entra en el navegador, con la aplicación que el usuario crea en su propio
//! proyecto de Google Cloud. Google devuelve el permiso a una dirección de este
//! equipo, y Fastube nunca ve la contraseña.

use std::fmt;
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};
use reqwest::{RequestBuilder, StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use tokio::time::timeout;

use super::youtube::Page;
use crate::error::Error;
use crate::models::{Channel, Subscription, Video, VideoId};
use crate::storage::now;

/// Permiso para leer la cuenta de YouTube, sin poder cambiar nada.
const SCOPE: &str = "https://www.googleapis.com/auth/youtube.readonly";
/// Lista con los «me gusta».
pub const LIKES: &str = "LL";
/// Tiempo para terminar de entrar en el navegador.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// El navegador puede abrir conexiones que no llega a usar.
const READ_TIMEOUT: Duration = Duration::from_secs(2);
/// Páginas de 50: de sobra para cualquier cuenta, y evita un bucle sin fin.
const MAX_PAGES: usize = 40;

/// Con qué se identifica la aplicación del usuario ante Google.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct App {
    pub id: String,
    pub secret: String,
}

/// Lo que se guarda, cifrado, para no volver a entrar cada vez.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Keys {
    pub app: App,
    refresh: String,
}

// Estos datos no deben acabar en ningún registro.
impl fmt::Debug for App {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("App(…)")
    }
}

impl fmt::Debug for Keys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Keys(…)")
    }
}

/// Direcciones de Google; las pruebas usan las suyas.
#[derive(Debug, Clone)]
pub struct Server {
    sign_in: String,
    token: String,
    revoke: String,
    api: String,
}

impl Default for Server {
    fn default() -> Self {
        Self {
            sign_in: "https://accounts.google.com/o/oauth2/v2/auth".to_owned(),
            token: "https://oauth2.googleapis.com/token".to_owned(),
            revoke: "https://oauth2.googleapis.com/revoke".to_owned(),
            api: "https://www.googleapis.com/youtube/v3".to_owned(),
        }
    }
}

/// Lo que hay en la cuenta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Library {
    /// `None` si la cuenta no tiene YouTube.
    pub subscriptions: Option<Vec<Subscription>>,
    pub playlists: Vec<Listed>,
    /// Los últimos «me gusta».
    pub likes: Vec<Video>,
}

/// Una lista de reproducción de la cuenta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub id: String,
    pub title: String,
    pub total: u32,
    /// Su miniatura es la de uno de sus vídeos.
    pub cover: Option<(VideoId, String)>,
}

/// Abre el navegador con `open` y espera a que el usuario dé permiso.
pub async fn sign_in(server: Server, app: App, open: impl FnOnce(&str)) -> Result<Keys, Error> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let redirect = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
    // `state` prueba que la respuesta es a esta petición, y `verifier`, que quien
    // canjea el código es quien lo pidió.
    let (state, verifier) = (random()?, random()?);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier));
    let mut url = parse_url(&server.sign_in)?;
    url.query_pairs_mut().extend_pairs([
        ("client_id", app.id.as_str()),
        ("redirect_uri", &redirect),
        ("response_type", "code"),
        ("scope", SCOPE),
        ("state", &state),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        ("access_type", "offline"),
        // Sin esto, Google no repite el permiso duradero al volver a entrar.
        ("prompt", "consent"),
    ]);
    open(url.as_str());
    let code = timeout(SIGN_IN_TIMEOUT, wait_for_code(&listener, &state))
        .await
        .map_err(|_| Error::Google("Se ha agotado el tiempo para iniciar sesión.".to_owned()))??;
    let token = ask_token(
        &server,
        &[
            ("client_id", &app.id),
            ("client_secret", &app.secret),
            ("code", &code),
            ("code_verifier", &verifier),
            ("grant_type", "authorization_code"),
            ("redirect_uri", &redirect),
        ],
    )
    .await?;
    if !token
        .scope
        .unwrap_or_default()
        .split(' ')
        .any(|s| s == SCOPE)
    {
        return Err(Error::Google(
            "Falta el permiso para ver tu cuenta de YouTube. Vuelve a entrar y márcalo.".to_owned(),
        ));
    }
    let refresh = token
        .refresh_token
        .ok_or_else(|| Error::Google("Google no ha dado un permiso duradero.".to_owned()))?;
    Ok(Keys { app, refresh })
}

/// Atiende al navegador hasta que trae el código.
async fn wait_for_code(listener: &TcpListener, state: &str) -> Result<String, Error> {
    loop {
        let (mut stream, _) = listener.accept().await?;
        let Ok(Some(url)) = timeout(READ_TIMEOUT, read_request(&mut stream)).await else {
            continue;
        };
        let value = |name: &str| {
            let mut pairs = url.query_pairs();
            pairs.find_map(|(key, value)| (key == name).then(|| value.into_owned()))
        };
        if value("state").as_deref() != Some(state) {
            // El icono de la página, u otro programa que no es Google.
            answer(&mut stream, "404 Not Found", "Aquí no hay nada.").await;
            continue;
        }
        if let Some(code) = value("code") {
            let done = "Listo. Ya puedes cerrar esta pestaña y volver a Fastube.";
            answer(&mut stream, "200 OK", done).await;
            return Ok(code);
        }
        let end = "No se ha iniciado sesión. Vuelve a Fastube para intentarlo de nuevo.";
        answer(&mut stream, "200 OK", end).await;
        return Err(Error::Google(match value("error").as_deref() {
            Some("access_denied") => "No se ha dado permiso a Fastube.".to_owned(),
            error => format!(
                "Google no ha dado permiso: {}",
                error.unwrap_or("sin motivo")
            ),
        }));
    }
}

/// Dirección que pide el navegador.
async fn read_request(stream: &mut TcpStream) -> Option<Url> {
    const MAX: usize = 16 * 1024;
    let mut request = Vec::new();
    let mut chunk = [0; 2048];
    while !request.windows(4).any(|end| end == b"\r\n\r\n") {
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 || request.len() > MAX {
            return None;
        }
        request.extend_from_slice(&chunk[..read]);
    }
    let request = String::from_utf8_lossy(&request);
    let path = request.strip_prefix("GET ")?.split(' ').next()?;
    Url::parse("http://127.0.0.1").ok()?.join(path).ok()
}

async fn answer(stream: &mut TcpStream, status: &str, message: &str) {
    let page = format!(
        "<!doctype html><html lang=es><meta charset=utf-8><title>Fastube</title>\
         <body style=\"font:20px 'Segoe UI';display:grid;place-items:center;height:90vh\
         ;background:#171b26;color:#eef0f6\"><p>{message}"
    );
    let reply = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{page}",
        page.len()
    );
    // Si el navegador ya no escucha, el código ha llegado igual.
    let _ = stream.write_all(reply.as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// 256 bits al azar, con letras que valen en una dirección.
fn random() -> Result<String, Error> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|e| Error::Io(e.to_string()))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
    expires_in: u64,
    refresh_token: Option<String>,
    scope: Option<String>,
}

async fn ask_token(server: &Server, fields: &[(&str, &str)]) -> Result<Token, Error> {
    let (status, body) = send(form(&server.token, fields)?).await?;
    if status.is_success() {
        return serde_json::from_value(body).map_err(|e| Error::Google(e.to_string()));
    }
    Err(match body["error"].as_str().unwrap_or_default() {
        // Retirado desde la cuenta de Google, o caducado.
        "invalid_grant" => Error::SignedOut,
        "invalid_client" | "unauthorized_client" => Error::Google(
            "Google no reconoce el ID o el secreto de cliente. Revisa que estén bien copiados."
                .to_owned(),
        ),
        error => Error::Google(format!("Google ha rechazado la petición: {error}")),
    })
}

fn form(url: &str, fields: &[(&str, &str)]) -> Result<RequestBuilder, Error> {
    let mut encoded = parse_url(url)?;
    encoded.query_pairs_mut().clear().extend_pairs(fields);
    let body = encoded.query().unwrap_or_default().to_owned();
    Ok(client()?
        .post(url)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(body))
}

fn client() -> Result<reqwest::Client, Error> {
    reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .build()
        .map_err(|e| Error::Io(e.to_string()))
}

fn parse_url(url: &str) -> Result<Url, Error> {
    Url::parse(url).map_err(|e| Error::Google(e.to_string()))
}

async fn send(request: RequestBuilder) -> Result<(StatusCode, Value), Error> {
    let failed = |e: reqwest::Error| {
        if e.is_timeout() {
            Error::Timeout
        } else {
            Error::Network
        }
    };
    let response = request.send().await.map_err(failed)?;
    let status = response.status();
    let body = response.bytes().await.map_err(failed)?;
    Ok((status, serde_json::from_slice(&body).unwrap_or_default()))
}

/// La sesión iniciada. Las copias comparten el permiso temporal.
#[derive(Clone)]
pub struct Account(Arc<Inner>);

struct Inner {
    server: Server,
    keys: Keys,
    /// Permiso temporal, y hasta cuándo vale.
    access: Mutex<Option<(String, Instant)>>,
}

impl fmt::Debug for Account {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Account(…)")
    }
}

impl Account {
    pub fn new(server: Server, keys: Keys) -> Self {
        Self(Arc::new(Inner {
            server,
            keys,
            access: Mutex::default(),
        }))
    }

    pub fn app(&self) -> &App {
        &self.0.keys.app
    }

    /// Le dice a Google que Fastube ya no necesita el permiso.
    pub async fn revoke(self) {
        let keys = &self.0.keys;
        if let Ok(request) = form(&self.0.server.revoke, &[("token", &keys.refresh)]) {
            let _ = send(request).await;
        }
    }

    pub async fn library(self) -> Result<Library, Error> {
        const FOLLOWED: [(&str, &str); 3] = [
            ("part", "snippet"),
            ("mine", "true"),
            ("order", "alphabetical"),
        ];
        const LISTS: [(&str, &str); 2] = [("part", "snippet,contentDetails"), ("mine", "true")];
        let subscriptions = self.all("subscriptions", &FOLLOWED);
        let playlists = self.all("playlists", &LISTS);
        let likes = self.playlist(LIKES, None);
        // La primera consulta pide el permiso temporal, y las demás lo aprovechan.
        let (subscriptions, playlists, likes) = tokio::join!(subscriptions, playlists, likes);
        let mut lists: Vec<Listed> = Vec::new();
        let mut liked = Vec::new();
        if let Some((page, total)) = likes?
            && total > 0
        {
            let cover = page.videos.first();
            lists.push(Listed {
                id: LIKES.to_owned(),
                title: "Vídeos que me gustan".to_owned(),
                total,
                cover: cover.and_then(|video| Some((video.id.clone(), video.thumbnail.clone()?))),
            });
            liked = page.videos;
        }
        lists.extend(playlists?.unwrap_or_default().iter().filter_map(listed));
        Ok(Library {
            subscriptions: subscriptions?.map(|items| {
                let at = now();
                items
                    .iter()
                    .filter_map(|item| subscription(item, at))
                    .collect()
            }),
            playlists: lists,
            likes: liked,
        })
    }

    /// Una página de una lista.
    pub async fn page(self, id: String, token: Option<String>) -> Result<Page, Error> {
        let page = self.playlist(&id, token.as_deref()).await?;
        page.map(|(page, _)| page)
            .ok_or_else(|| Error::Google("Esta lista ya no está disponible.".to_owned()))
    }

    /// Los vídeos de una página, y cuántos tiene la lista en total.
    async fn playlist(&self, id: &str, token: Option<&str>) -> Result<Option<(Page, u32)>, Error> {
        let mut query = vec![
            ("part", "contentDetails"),
            ("maxResults", "50"),
            ("playlistId", id),
        ];
        query.extend(token.map(|token| ("pageToken", token)));
        let Some(items) = self.get("playlistItems", &query).await? else {
            return Ok(None);
        };
        let ids: Vec<&str> = list(&items)
            .iter()
            .filter_map(|item| item["contentDetails"]["videoId"].as_str())
            .collect();
        let videos = if ids.is_empty() {
            Vec::new()
        } else {
            // La lista no dice cuánto duran. Los borrados y los privados no vienen.
            let query = [
                ("part", "snippet,contentDetails,statistics"),
                ("maxResults", "50"),
                ("id", &ids.join(",")),
            ];
            let found = self.get("videos", &query).await?.unwrap_or_default();
            let now = now();
            list(&found).iter().filter_map(|v| video(v, now)).collect()
        };
        let total = items["pageInfo"]["totalResults"].as_u64().unwrap_or(0);
        let next = items["nextPageToken"].as_str().map(str::to_owned);
        let total = total.try_into().unwrap_or(u32::MAX);
        let page = Page {
            videos,
            next,
            avatar: None,
        };
        Ok(Some((page, total)))
    }

    /// Todas las páginas seguidas.
    async fn all(&self, what: &str, query: &[(&str, &str)]) -> Result<Option<Vec<Value>>, Error> {
        let mut found = Vec::new();
        let mut token = String::new();
        for _ in 0..MAX_PAGES {
            let mut query = query.to_vec();
            query.push(("maxResults", "50"));
            if !token.is_empty() {
                query.push(("pageToken", &token));
            }
            let Some(mut page) = self.get(what, &query).await? else {
                return Ok(None);
            };
            if let Value::Array(items) = page["items"].take() {
                found.extend(items);
            }
            match page["nextPageToken"].as_str() {
                Some(next) => token = next.to_owned(),
                None => break,
            }
        }
        Ok(Some(found))
    }

    /// `None` si no existe: la cuenta no tiene canal, o se ha borrado la lista.
    async fn get(&self, what: &str, query: &[(&str, &str)]) -> Result<Option<Value>, Error> {
        let mut url = parse_url(&format!("{}/{what}", self.0.server.api))?;
        url.query_pairs_mut().extend_pairs(query);
        for renew in [false, true] {
            let access = self.access(renew).await?;
            let request = client()?
                .get(url.clone())
                .header(AUTHORIZATION, format!("Bearer {access}"));
            let (status, body) = send(request).await?;
            match status {
                StatusCode::OK => return Ok(Some(body)),
                StatusCode::NOT_FOUND => return Ok(None),
                // Puede haber caducado antes de lo previsto.
                StatusCode::UNAUTHORIZED if !renew => {}
                StatusCode::UNAUTHORIZED => return Err(Error::SignedOut),
                _ => return Err(refused(status, &body)),
            }
        }
        Err(Error::SignedOut)
    }

    async fn access(&self, renew: bool) -> Result<String, Error> {
        let Inner { server, keys, .. } = &*self.0;
        let mut access = self.0.access.lock().await;
        if let Some((token, until)) = &*access
            && !renew
            && Instant::now() < *until
        {
            return Ok(token.clone());
        }
        let token = ask_token(
            server,
            &[
                ("client_id", &keys.app.id),
                ("client_secret", &keys.app.secret),
                ("grant_type", "refresh_token"),
                ("refresh_token", &keys.refresh),
            ],
        )
        .await?;
        let lasts = Duration::from_secs(token.expires_in.saturating_sub(60));
        *access = Some((token.access_token.clone(), Instant::now() + lasts));
        Ok(token.access_token)
    }
}

fn refused(status: StatusCode, body: &Value) -> Error {
    let error = &body["error"];
    let reason = error["errors"][0]["reason"].as_str().unwrap_or_default();
    Error::Google(match reason {
        "accessNotConfigured" => {
            "Falta activar «YouTube Data API v3» en tu proyecto de Google Cloud. Tarda unos minutos en notarse.".to_owned()
        }
        "quotaExceeded" | "rateLimitExceeded" => {
            "Se ha gastado el límite diario de consultas de tu proyecto de Google. Mañana volverá a funcionar.".to_owned()
        }
        _ => {
            let detail = error["message"].as_str().unwrap_or("sin motivo");
            let detail: String = detail.chars().take(200).collect();
            format!("Google ha respondido {}: {detail}", status.as_u16())
        }
    })
}

fn list(page: &Value) -> &[Value] {
    page["items"].as_array().map_or(&[], Vec::as_slice)
}

fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

fn subscription(item: &Value, at: u64) -> Option<Subscription> {
    let snippet = &item["snippet"];
    let channel = Channel {
        id: text(&snippet["resourceId"]["channelId"])?.try_into().ok()?,
        name: text(&snippet["title"])?,
    };
    Some(Subscription {
        channel,
        at,
        avatar: text(&snippet["thumbnails"]["default"]["url"]),
    })
}

fn listed(item: &Value) -> Option<Listed> {
    // Va a una dirección: solo se admite lo que usa YouTube.
    let id = text(&item["id"]).filter(|id| {
        let valid = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
        !id.is_empty() && id.bytes().all(valid)
    })?;
    let thumbnail = picture(&item["snippet"]);
    Some(Listed {
        id,
        title: text(&item["snippet"]["title"])?,
        total: item["contentDetails"]["itemCount"]
            .as_u64()
            .and_then(|total| total.try_into().ok())
            .unwrap_or(0),
        cover: thumbnail.and_then(|url| Some((pictured(&url)?, url))),
    })
}

fn picture(snippet: &Value) -> Option<String> {
    ["medium", "high", "default"]
        .iter()
        .find_map(|size| text(&snippet["thumbnails"][size]["url"]))
}

/// El vídeo de `https://i.ytimg.com/vi/ID/mqdefault.jpg`.
fn pictured(url: &str) -> Option<VideoId> {
    let (_, rest) = url.split_once("/vi/")?;
    rest.split('/').next()?.to_owned().try_into().ok()
}

fn video(item: &Value, now: u64) -> Option<Video> {
    let snippet = &item["snippet"];
    let published = snippet["publishedAt"].as_str().and_then(epoch);
    Some(Video {
        id: text(&item["id"])?.try_into().ok()?,
        title: text(&snippet["title"])?,
        channel_id: text(&snippet["channelId"]).and_then(|id| id.try_into().ok()),
        channel_name: text(&snippet["channelTitle"]),
        channel_avatar: None,
        duration_s: item["contentDetails"]["duration"]
            .as_str()
            .and_then(seconds),
        published_text: published.map(|at| age(now.saturating_sub(at))),
        views_text: text(&item["statistics"]["viewCount"]).map(|views| format!("{views} views")),
        thumbnail: picture(snippet),
    })
}

/// `PT1H2M3S` → 3723. En los directos es cero, y no se sabe.
fn seconds(duration: &str) -> Option<u32> {
    let (mut total, mut number) = (0_u32, 0_u32);
    for c in duration.chars() {
        let unit = match c {
            'P' | 'T' => continue,
            '0'..='9' => {
                number = number.checked_mul(10)?.checked_add(c.to_digit(10)?)?;
                continue;
            }
            'D' => 86_400,
            'H' => 3_600,
            'M' => 60,
            'S' => 1,
            _ => return None,
        };
        total = total.checked_add(number.checked_mul(unit)?)?;
        number = 0;
    }
    (total > 0).then_some(total)
}

/// `2020-01-02T03:04:05Z` → segundos desde 1970.
fn epoch(date: &str) -> Option<u64> {
    let number = |range: Range<usize>| date.get(range)?.parse::<u64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    if year < 1970 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Días hasta esa fecha, con el año empezando en marzo para que el día de más
    // de los bisiestos sea el último.
    let (y, m) = if month > 2 {
        (year, month - 3)
    } else {
        (year - 1, month + 9)
    };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + day - 1;
    Some((days - 719_468) * 86_400 + hour * 3600 + minute * 60 + second)
}

/// En el formato de la búsqueda, para que todos los vídeos se lean igual.
fn age(seconds: u64) -> String {
    const UNITS: [(u64, &str); 6] = [
        (365 * 86_400, "year"),
        (30 * 86_400, "month"),
        (7 * 86_400, "week"),
        (86_400, "day"),
        (3_600, "hour"),
        (60, "minute"),
    ];
    let (size, name) = UNITS
        .into_iter()
        .find(|(size, _)| seconds >= *size)
        .unwrap_or((1, "second"));
    format!("{} {name} ago", seconds / size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn entiende_duraciones_y_fechas() {
        assert_eq!(seconds("PT1H2M3S"), Some(3723));
        assert_eq!(seconds("P1DT1S"), Some(86_401));
        assert_eq!(seconds("P0D"), None);
        assert_eq!(seconds("PT99999999999H"), None);
        assert_eq!(epoch("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(epoch("2000-03-01T00:00:00Z"), Some(951_868_800));
        assert_eq!(epoch("2024-02-29T12:30:15.5Z"), Some(1_709_209_815));
        assert_eq!(epoch("ayer"), None);
        assert_eq!(epoch("2024-13-01T00:00:00Z"), None);
        assert_eq!(age(3 * 86_400), "3 day ago");
    }

    #[test]
    fn no_escribe_los_secretos() {
        let app = App {
            id: "id".into(),
            secret: "GOCSPX".into(),
        };
        let keys = Keys {
            app,
            refresh: "1//0".into(),
        };
        let written = format!("{keys:?} {:?}", keys.app);
        assert!(!written.contains("GOCSPX") && !written.contains("1//0"));
    }

    /// Imita a Google. Contesta a cada petición con lo que diga `reply`.
    async fn fake(reply: impl Fn(&str, &str) -> (u16, Value) + Send + 'static) -> Server {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                let mut chunk = [0; 4096];
                loop {
                    let read = stream.read(&mut chunk).await.unwrap();
                    request.extend_from_slice(&chunk[..read]);
                    let text = String::from_utf8_lossy(&request).to_lowercase();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let size = head.split("content-length: ").nth(1);
                        let size = size.and_then(|s| s.lines().next()?.parse().ok());
                        if read == 0 || body.len() >= size.unwrap_or(0) {
                            break;
                        }
                    }
                }
                let text = String::from_utf8_lossy(&request).into_owned();
                let path = text.split(' ').nth(1).unwrap();
                let (status, body) = reply(path, &text);
                let body = body.to_string();
                let answer = format!(
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(answer.as_bytes()).await.unwrap();
            }
        });
        Server {
            sign_in: format!("{base}/auth"),
            token: format!("{base}/token"),
            revoke: format!("{base}/revoke"),
            api: base,
        }
    }

    fn app() -> App {
        App {
            id: "id".into(),
            secret: "secreto".into(),
        }
    }

    fn param(url: &Url, name: &str) -> String {
        let mut pairs = url.query_pairs();
        pairs.find(|(key, _)| key == name).unwrap().1.into_owned()
    }

    /// Hace de navegador: vuelve a Fastube con esos datos.
    async fn come_back(url: Url, query: String) -> String {
        let to = param(&url, "redirect_uri");
        let get = |path: String| reqwest::get(format!("{to}/{path}"));
        // Lo que no lleva el `state` correcto no cuenta.
        let other = get("?state=otro&code=robado".into()).await.unwrap();
        assert_eq!(other.status(), 404);
        let page = get(format!("?state={}&{query}", param(&url, "state")));
        page.await.unwrap().text().await.unwrap()
    }

    #[tokio::test]
    async fn inicia_sesion_en_el_navegador() {
        let server = fake(|path, request| {
            assert_eq!(path, "/token");
            assert!(request.contains("code=bueno&code_verifier="));
            let scope = format!("openid {SCOPE}");
            let token = json!({"access_token": "a", "expires_in": 3600, "refresh_token": "r", "scope": scope});
            (200, token)
        })
        .await;
        let (sent, page) = tokio::sync::oneshot::channel();
        let open = |url: &str| {
            let url = Url::parse(url).unwrap();
            assert_eq!(param(&url, "code_challenge_method"), "S256");
            assert_eq!(param(&url, "scope"), SCOPE);
            tokio::spawn(async move {
                let _ = sent.send(come_back(url, "code=bueno".into()).await);
            });
        };
        let keys = sign_in(server, app(), open).await.unwrap();
        assert_eq!((keys.refresh.as_str(), keys.app), ("r", app()));
        assert!(page.await.unwrap().contains("volver a Fastube"));
    }

    #[tokio::test]
    async fn explica_por_que_no_entra() {
        let attempt = async |query: &'static str, reply: (u16, Value)| {
            let server = fake(move |_, _| reply.clone()).await;
            let open = |url: &str| {
                tokio::spawn(come_back(Url::parse(url).unwrap(), query.into()));
            };
            sign_in(server, app(), open).await.unwrap_err().to_string()
        };
        let denied = attempt("error=access_denied", (200, json!({})));
        let client = attempt("code=x", (401, json!({"error": "invalid_client"})));
        let token =
            json!({"access_token": "a", "expires_in": 1, "refresh_token": "r", "scope": "openid"});
        let scope = attempt("code=x", (200, token));
        let (denied, client, scope) = tokio::join!(denied, client, scope);
        assert!(denied.contains("No se ha dado permiso"), "{denied}");
        assert!(client.contains("ID o el secreto"), "{client}");
        assert!(scope.contains("Falta el permiso"), "{scope}");
    }

    fn account(server: Server) -> Account {
        let keys = Keys {
            app: app(),
            refresh: "r".into(),
        };
        Account::new(server, keys)
    }

    #[tokio::test]
    async fn lee_la_cuenta_entera() {
        let server = fake(|path, request| {
            let id = |n: u32| format!("UC{n:022}");
            let subscription = |n| json!({"snippet": {"title": format!("Canal {n}"), "resourceId": {"channelId": id(n)}}});
            let body = if path == "/token" {
                assert!(request.contains("grant_type=refresh_token&refresh_token=r"));
                json!({"access_token": "a", "expires_in": 3600})
            } else if path.starts_with("/subscriptions") {
                assert!(request.to_lowercase().contains("authorization: bearer a"));
                if path.contains("pageToken=2") {
                    json!({"items": [subscription(2)]})
                } else {
                    json!({"items": [subscription(1)], "nextPageToken": "2"})
                }
            } else if path.starts_with("/playlists?") {
                let picture = json!({"medium": {"url": "https://i.ytimg.com/vi/5C_HPTJg5ek/mqdefault.jpg"}});
                json!({"items": [
                    {"id": "PL1", "snippet": {"title": "Música", "thumbnails": picture}, "contentDetails": {"itemCount": 3}},
                    {"id": "../malo", "snippet": {"title": "x"}},
                ]})
            } else if path.starts_with("/playlistItems") {
                assert!(path.contains("playlistId=LL"));
                let item = |id| json!({"contentDetails": {"videoId": id}});
                json!({"items": [item("5C_HPTJg5ek"), item("aaaaaaaaaaa")], "pageInfo": {"totalResults": 2}})
            } else {
                assert!(path.contains("id=5C_HPTJg5ek%2Caaaaaaaaaaa"), "{path}");
                json!({"items": [{
                    "id": "5C_HPTJg5ek",
                    "snippet": {"title": "Rust", "channelTitle": "Fireship", "channelId": id(1), "publishedAt": "2020-01-01T00:00:00Z"},
                    "contentDetails": {"duration": "PT2M29S"},
                    "statistics": {"viewCount": "2797946"},
                }]})
            };
            (200, body)
        })
        .await;
        let library = account(server).library().await.unwrap();
        let names: Vec<_> = library
            .subscriptions
            .iter()
            .flatten()
            .map(|s| &s.channel.name)
            .collect();
        assert_eq!(names, ["Canal 1", "Canal 2"]);
        let lists: Vec<_> = library
            .playlists
            .iter()
            .map(|l| (l.id.as_str(), l.total))
            .collect();
        assert_eq!(lists, [("LL", 2), ("PL1", 3)]);
        assert!(library.playlists[1].cover.is_some());
        let [liked] = library.likes.as_slice() else {
            panic!("el vídeo borrado no cuenta");
        };
        assert_eq!(liked.duration_s, Some(149));
        assert!(
            liked.details().starts_with("2,7 M de vistas · hace "),
            "{}",
            liked.details()
        );
    }

    #[tokio::test]
    async fn distingue_los_fallos_de_google() {
        let answer = async |status: u16, body: Value| {
            let server = fake(move |path, _| match path {
                "/token" => (200, json!({"access_token": "a", "expires_in": 3600})),
                _ => (status, body.clone()),
            })
            .await;
            account(server).library().await
        };
        let off = json!({"error": {"errors": [{"reason": "accessNotConfigured"}]}});
        assert!(
            answer(403, off)
                .await
                .unwrap_err()
                .to_string()
                .contains("Falta activar")
        );
        assert_eq!(answer(401, json!({})).await, Err(Error::SignedOut));
        // Una cuenta sin canal de YouTube.
        let empty = answer(404, json!({})).await.unwrap();
        assert_eq!((empty.subscriptions, empty.playlists.len()), (None, 0));

        let server = fake(|_, _| (400, json!({"error": "invalid_grant"}))).await;
        assert_eq!(account(server).library().await, Err(Error::SignedOut));
    }
}

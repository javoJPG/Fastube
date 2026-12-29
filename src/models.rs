use std::collections::VecDeque;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};

use crate::services::player::Quality;
use crate::services::tools::Paths;
use crate::storage::Entry;
use crate::ui::theme::Style;

/// Lo que se elige en Ajustes, en Estilos y en el reproductor. Lo que falte en el
/// archivo queda por defecto.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub quality: Quality,
    pub programs: Paths,
    pub style: Style,
    /// De 0 a 100.
    pub volume: u8,
    pub muted: bool,
    /// Sigue con otro vídeo de la misma lista al acabar la cola.
    pub autoplay: bool,
    /// Idioma de los últimos subtítulos elegidos.
    pub subtitles: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            quality: Quality::default(),
            programs: Paths::default(),
            style: Style::default(),
            volume: 100,
            muted: false,
            autoplay: false,
            subtitles: None,
        }
    }
}

/// Un valor que no se entiende cuenta como si faltara.
pub fn or_default<'de, D, T>(value: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    let value = serde_json::Value::deserialize(value)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

/// Cómo se dejó Fastube al cerrarlo.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub queue: VecDeque<Video>,
    /// Últimas búsquedas, la más reciente primero.
    pub searches: Vec<String>,
    /// Ancho y alto de la ventana.
    pub size: Option<(f32, f32)>,
    pub maximized: bool,
}

impl Entry for Session {
    type Id = ();

    fn id(&self) -> &() {
        &()
    }
}

/// Solo hay una, así que no necesita nada que la distinga.
impl Entry for Config {
    type Id = ();

    fn id(&self) -> &() {
        &()
    }
}

/// Identificador de YouTube ya validado: se puede usar para construir una URL.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct VideoId(String);

impl VideoId {
    pub fn watch_url(&self) -> String {
        format!("https://www.youtube.com/watch?v={}", self.0)
    }

    /// Nombre de archivo único. Windows no distingue mayúsculas en los nombres
    /// y YouTube sí en los ids, así que no sirve el id tal cual.
    pub fn file_stem(&self) -> String {
        self.0.bytes().map(|b| format!("{b:02x}")).collect()
    }
}

impl From<VideoId> for String {
    fn from(id: VideoId) -> Self {
        id.0
    }
}

/// El vídeo de un enlace de YouTube.
pub fn linked_video(text: &str) -> Option<VideoId> {
    let text = text.trim();
    let rest = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))
        .unwrap_or(text);
    let (host, path) = rest.split_once('/')?;
    let host = ["www.", "m.", "music."]
        .iter()
        .find_map(|prefix| host.strip_prefix(prefix))
        .unwrap_or(host);
    let id = match host {
        "youtu.be" => path,
        "youtube.com" => match path.split_once('/') {
            Some(("shorts" | "live" | "embed", id)) => id,
            _ => path
                .strip_prefix("watch?")?
                .split('&')
                .find_map(|part| part.strip_prefix("v="))?,
        },
        _ => return None,
    };
    let id = id.split(['?', '&', '#', '/']).next()?;
    VideoId::try_from(id.to_owned()).ok()
}

impl TryFrom<String> for VideoId {
    type Error = &'static str;

    fn try_from(id: String) -> Result<Self, Self::Error> {
        let valid = id.len() == 11
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        valid.then_some(Self(id)).ok_or("id de vídeo no válido")
    }
}

/// Identificador de un canal ya validado.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ChannelId(String);

impl From<ChannelId> for String {
    fn from(id: ChannelId) -> Self {
        id.0
    }
}

impl TryFrom<String> for ChannelId {
    type Error = &'static str;

    fn try_from(id: String) -> Result<Self, Self::Error> {
        let valid = id.len() == 24
            && id.starts_with("UC")
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        valid.then_some(Self(id)).ok_or("id de canal no válido")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Channel {
    pub id: ChannelId,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscription {
    pub channel: Channel,
    /// Cuándo se creó, en segundos desde 1970.
    pub at: u64,
    /// Dirección de su foto, si se sabe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
}

impl Entry for Subscription {
    type Id = ChannelId;

    fn id(&self) -> &ChannelId {
        &self.channel.id
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Video {
    pub id: VideoId,
    pub title: String,
    /// Si llega uno no válido solo se pierde el enlace al canal, no el vídeo.
    #[serde(default, deserialize_with = "valid_or_none")]
    pub channel_id: Option<ChannelId>,
    pub channel_name: Option<String>,
    /// Dirección de la foto del canal, si se sabe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_avatar: Option<String>,
    pub duration_s: Option<u32>,
    pub published_text: Option<String>,
    pub views_text: Option<String>,
    pub thumbnail: Option<String>,
}

fn valid_or_none<'de, D: Deserializer<'de>>(value: D) -> Result<Option<ChannelId>, D::Error> {
    let id = Option::<String>::deserialize(value)?;
    Ok(id.and_then(|id| id.try_into().ok()))
}

impl Video {
    pub fn channel(&self) -> Option<Channel> {
        Some(Channel {
            id: self.channel_id.clone()?,
            name: self.channel_name.clone()?,
        })
    }

    /// Segundos aproximados desde que se publicó.
    pub fn age(&self) -> Option<u64> {
        let (amount, unit) = parse_age(self.published_text.as_deref()?)?;
        Some(amount.saturating_mul(unit.0))
    }

    /// `1,2 M de vistas · hace 5 años`, con lo que se sepa.
    pub fn details(&self) -> String {
        let views = self.views_text.as_deref().and_then(translate_views);
        let published = self.published_text.as_deref().and_then(translate_age);
        [views, published]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// Un vídeo del historial o de favoritos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saved {
    pub video: Video,
    /// Cuándo se vio o se guardó, en segundos desde 1970.
    pub at: u64,
    /// Segundo en el que se dejó.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<u32>,
}

impl Entry for Saved {
    type Id = VideoId;

    fn id(&self) -> &VideoId {
        &self.video.id
    }
}

impl Saved {
    /// Las vistas y la fecha relativa se quedarían anticuadas, así que se omiten.
    pub fn new(video: &Video, at: u64) -> Self {
        Self {
            video: Video {
                published_text: None,
                views_text: None,
                ..video.clone()
            },
            at,
            position: None,
        }
    }

    /// Parte ya vista, entre 0 y 1.
    pub fn progress(&self) -> Option<f32> {
        let duration = self.video.duration_s.filter(|duration| *duration > 0)?;
        Some((self.position? as f32 / duration as f32).min(1.0))
    }

    /// Dónde seguir. Lo recién empezado o casi acabado se ve desde el principio.
    pub fn resume(&self) -> Option<u32> {
        let position = self.position.filter(|position| *position >= 10)?;
        (self.progress()? < 0.95).then_some(position)
    }
}

/// Segundos que dura, singular y plural.
type Unit = (u64, &'static str, &'static str);

const YEAR: Unit = (365 * 86_400, "año", "años");
const MONTH: Unit = (30 * 86_400, "mes", "meses");
const WEEK: Unit = (7 * 86_400, "semana", "semanas");
const DAY: Unit = (86_400, "día", "días");
const HOUR: Unit = (3_600, "hora", "horas");
const MINUTE: Unit = (60, "minuto", "minutos");
const SECOND: Unit = (1, "segundo", "segundos");

fn ago(amount: u64, (_, one, many): Unit) -> String {
    format!("hace {amount} {}", if amount == 1 { one } else { many })
}

/// Tiempo transcurrido: `hace 3 horas`.
pub fn time_ago(seconds: u64) -> String {
    [YEAR, MONTH, WEEK, DAY, HOUR, MINUTE]
        .into_iter()
        .find(|unit| seconds >= unit.0)
        .map_or("hace un momento".to_owned(), |unit| {
            ago(seconds / unit.0, unit)
        })
}

/// `2,797,946 views` o `2.7M views` → `2,7 M de vistas`. Lo que no se reconoce
/// se omite.
fn translate_views(text: &str) -> Option<String> {
    let number = text
        .strip_suffix(" views")
        .or_else(|| text.strip_suffix(" view"))?;
    let views = match number.find(['K', 'M', 'B']) {
        Some(end) => {
            let unit = match &number[end..] {
                "K" => 1e3,
                "M" => 1e6,
                "B" => 1e9,
                _ => return None,
            };
            (number[..end].parse::<f64>().ok()? * unit).round() as u64
        }
        None => number.replace(',', "").parse().ok()?,
    };
    Some(match views {
        1 => "1 vista".to_owned(),
        0..1_000 => format!("{views} vistas"),
        1_000..1_000_000 => format!("{} mil vistas", short(views, 1_000)),
        _ => format!("{} M de vistas", short(views, 1_000_000)),
    })
}

/// Redondea hacia abajo, con un decimal si el resultado es menor que 10.
fn short(value: u64, unit: u64) -> String {
    let tenths = value / (unit / 10);
    if tenths < 100 && !tenths.is_multiple_of(10) {
        format!("{},{}", tenths / 10, tenths % 10)
    } else {
        (tenths / 10).to_string()
    }
}

/// `5y ago`, `Streamed 5 years ago` → `hace 5 años`. Lo desconocido se omite.
fn translate_age(text: &str) -> Option<String> {
    let (amount, unit) = parse_age(text)?;
    Some(ago(amount, unit))
}

fn parse_age(text: &str) -> Option<(u64, Unit)> {
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let age = text[start..].strip_suffix(" ago")?;
    let end = age.find(|c: char| !c.is_ascii_digit())?;
    let unit = match age[end..].trim().trim_end_matches('s') {
        "y" | "yr" | "year" => YEAR,
        "mo" | "month" => MONTH,
        "w" | "wk" | "week" => WEEK,
        "d" | "day" => DAY,
        "h" | "hr" | "hour" => HOUR,
        "m" | "min" | "minute" => MINUTE,
        "" | "sec" | "second" => SECOND,
        _ => return None,
    };
    Some((age[..end].parse().ok()?, unit))
}

/// `149` → `2:29`, `4000` → `1:06:40`.
pub fn format_duration(seconds: u32) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valida_ids() {
        for good in ["5C_HPTJg5ek", "-abcdefghi_"] {
            assert!(VideoId::try_from(good.to_owned()).is_ok());
        }
        for bad in ["", "corto", "5C_HPTJg5ekk", "5C_HPTJg5e&", "ñandúñandú"] {
            assert!(VideoId::try_from(bad.to_owned()).is_err(), "{bad}");
        }
    }

    #[test]
    fn valida_canales() {
        let valid = |id: &str| ChannelId::try_from(id.to_owned()).is_ok();
        assert!(valid("UCsBjURrPoezykLs9EqgamOA"));
        for bad in [
            "",
            "N/A",
            "@fireship",
            "XXsBjURrPoezykLs9EqgamOA",
            "UCsBjURr/oezykLs9EqgamOA",
        ] {
            assert!(!valid(bad), "{bad}");
        }
    }

    #[test]
    fn lee_videos_con_y_sin_canal() {
        let read = |channel: &str| {
            let json = format!(r#"{{"id":"5C_HPTJg5ek","title":"t","channel_name":"c"{channel}}}"#);
            serde_json::from_str::<Video>(&json).unwrap().channel()
        };
        assert!(read(r#","channel_id":"UCsBjURrPoezykLs9EqgamOA""#).is_some());
        // Así se guardaban antes de las suscripciones.
        assert_eq!(read(""), None);
        assert_eq!(read(r#","channel_id":"N/A""#), None);
    }

    #[test]
    fn los_archivos_distinguen_mayusculas() {
        let stem = |id: &str| VideoId::try_from(id.to_owned()).unwrap().file_stem();
        assert_eq!(stem("abcdefghijk"), "6162636465666768696a6b");
        assert_ne!(
            stem("abcdefghijk").to_lowercase(),
            stem("Abcdefghijk").to_lowercase()
        );
    }

    #[test]
    fn traduce_vistas() {
        for (text, expected) in [
            ("1 view", "1 vista"),
            ("950 views", "950 vistas"),
            ("1,000 views", "1 mil vistas"),
            ("1,960 views", "1,9 mil vistas"),
            ("77,300 views", "77 mil vistas"),
            ("2,797,946 views", "2,7 M de vistas"),
            ("1,234,567,890 views", "1234 M de vistas"),
            ("259 views", "259 vistas"),
            ("45K views", "45 mil vistas"),
            ("2.7M views", "2,7 M de vistas"),
            ("1.1B views", "1100 M de vistas"),
        ] {
            assert_eq!(translate_views(text).as_deref(), Some(expected));
        }
        for unknown in ["", "No views", "1.2K watching", "K views", "1.2KM views"] {
            assert_eq!(translate_views(unknown), None);
        }
    }

    #[test]
    fn traduce_fechas() {
        for (text, expected) in [
            ("5y ago", "hace 5 años"),
            ("1mo ago", "hace 1 mes"),
            ("2w ago", "hace 2 semanas"),
            ("6d ago", "hace 6 días"),
            ("30m ago", "hace 30 minutos"),
            ("25 min ago", "hace 25 minutos"),
            ("Streamed 1 year ago", "hace 1 año"),
            ("45s ago", "hace 45 segundos"),
        ] {
            assert_eq!(translate_age(text).as_deref(), Some(expected));
        }
        for unknown in ["", "ago", "5 ago ago", "Premieres 12/30/26", "3 eons ago"] {
            assert_eq!(translate_age(unknown), None, "{unknown}");
        }
    }

    #[test]
    fn cuenta_el_tiempo_pasado() {
        for (seconds, expected) in [
            (0, "hace un momento"),
            (60, "hace 1 minuto"),
            (7_200, "hace 2 horas"),
            (86_400, "hace 1 día"),
            (15 * 86_400, "hace 2 semanas"),
            (800 * 86_400, "hace 2 años"),
        ] {
            assert_eq!(time_ago(seconds), expected);
        }
    }

    #[test]
    fn reconoce_los_enlaces() {
        for link in [
            "https://www.youtube.com/watch?v=5C_HPTJg5ek",
            " https://m.youtube.com/watch?list=x&v=5C_HPTJg5ek&t=3s ",
            "youtu.be/5C_HPTJg5ek?si=abc",
            "https://youtube.com/shorts/5C_HPTJg5ek",
        ] {
            let id = linked_video(link).map(String::from);
            assert_eq!(id.as_deref(), Some("5C_HPTJg5ek"), "{link}");
        }
        for other in [
            "rust",
            "5C_HPTJg5ek",
            "ac/dc",
            "https://example.org/watch?v=5C_HPTJg5ek",
            "https://youtube.com/watch?v=corto",
            "https://youtube.com/@fireship",
        ] {
            assert_eq!(linked_video(other), None, "{other}");
        }
    }

    #[test]
    fn sigue_por_donde_se_dejo() {
        let video = r#"{"id":"5C_HPTJg5ek","title":"t","channel_name":null,"duration_s":200}"#;
        let video = serde_json::from_str(video).unwrap();
        let mut saved = Saved::new(&video, 1);
        for (position, resume) in [
            (None, None),
            (Some(5), None),
            (Some(100), Some(100)),
            (Some(195), None),
        ] {
            saved.position = position;
            assert_eq!(saved.resume(), resume);
        }
    }

    #[test]
    fn formatea_duraciones() {
        assert_eq!(format_duration(5), "0:05");
        assert_eq!(format_duration(149), "2:29");
        assert_eq!(format_duration(4000), "1:06:40");
    }
}

use serde::{Deserialize, Serialize};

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Video {
    pub id: VideoId,
    pub title: String,
    pub channel_name: Option<String>,
    pub duration_s: Option<u32>,
    pub published_text: Option<String>,
    pub views_text: Option<String>,
    pub thumbnail: Option<String>,
}

impl Video {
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
        }
    }
}

/// Tiempo transcurrido: `hace 3 horas`.
pub fn time_ago(seconds: u64) -> String {
    const UNITS: [(u64, &str, &str); 6] = [
        (365 * 86_400, "año", "años"),
        (30 * 86_400, "mes", "meses"),
        (7 * 86_400, "semana", "semanas"),
        (86_400, "día", "días"),
        (3_600, "hora", "horas"),
        (60, "minuto", "minutos"),
    ];
    UNITS.iter().find(|(size, ..)| seconds >= *size).map_or(
        "hace un momento".to_owned(),
        |(size, one, many)| {
            let amount = seconds / size;
            format!("hace {amount} {}", if amount == 1 { one } else { many })
        },
    )
}

/// `2,797,946 views` → `2,7 M de vistas`. Lo que no se reconoce se omite.
fn translate_views(text: &str) -> Option<String> {
    let number = text
        .strip_suffix(" views")
        .or_else(|| text.strip_suffix(" view"))?;
    let views: u64 = number.replace(',', "").parse().ok()?;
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
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let age = text[start..].strip_suffix(" ago")?;
    let end = age.find(|c: char| !c.is_ascii_digit())?;
    let amount: u32 = age[..end].parse().ok()?;
    let (one, many) = match age[end..].trim().trim_end_matches('s') {
        "y" | "yr" | "year" => ("año", "años"),
        "mo" | "month" => ("mes", "meses"),
        "w" | "wk" | "week" => ("semana", "semanas"),
        "d" | "day" => ("día", "días"),
        "h" | "hr" | "hour" => ("hora", "horas"),
        "m" | "min" | "minute" => ("minuto", "minutos"),
        "" | "sec" | "second" => ("segundo", "segundos"),
        _ => return None,
    };
    Some(format!(
        "hace {amount} {}",
        if amount == 1 { one } else { many }
    ))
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
        ] {
            assert_eq!(translate_views(text).as_deref(), Some(expected));
        }
        for unknown in ["", "No views", "1.2K watching"] {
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
    fn formatea_duraciones() {
        assert_eq!(format_duration(5), "0:05");
        assert_eq!(format_duration(149), "2:29");
        assert_eq!(format_duration(4000), "1:06:40");
    }
}

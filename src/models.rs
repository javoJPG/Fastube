use serde::Deserialize;

/// Identificador de YouTube ya validado: se puede usar para construir una URL.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct VideoId(String);

impl VideoId {
    pub fn watch_url(&self) -> String {
        format!("https://www.youtube.com/watch?v={}", self.0)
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

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Video {
    pub id: VideoId,
    pub title: String,
    pub channel_name: Option<String>,
    pub duration_s: Option<u32>,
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
    fn formatea_duraciones() {
        assert_eq!(format_duration(5), "0:05");
        assert_eq!(format_duration(149), "2:29");
        assert_eq!(format_duration(4000), "1:06:40");
    }
}

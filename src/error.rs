use std::fmt;

/// Programa externo que Fastube necesita.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Node,
    Mpv,
    YtDlp,
}

impl Tool {
    pub const ALL: [Self; 3] = [Self::Mpv, Self::YtDlp, Self::Node];

    pub fn name(self) -> &'static str {
        self.exe().trim_end_matches(".exe")
    }

    pub fn exe(self) -> &'static str {
        match self {
            Self::Node => "node.exe",
            Self::Mpv => "mpv.exe",
            Self::YtDlp => "yt-dlp.exe",
        }
    }

    pub fn install_command(self) -> &'static str {
        match self {
            Self::Node => "winget install --id OpenJS.NodeJS.LTS -e",
            Self::Mpv => "winget install --id mpv-player.mpv -e",
            Self::YtDlp => "winget install --id yt-dlp.yt-dlp -e --skip-dependencies",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    MissingTool(Tool),
    OldNode,
    Network,
    Blocked,
    ChannelNotFound,
    Timeout,
    /// El extractor falló o respondió algo que no se entiende.
    Extractor(String),
    Player(String),
    /// Lo que ha dicho Google sobre la cuenta, ya explicado.
    Google(String),
    /// Google ya no acepta el permiso guardado.
    SignedOut,
    Io(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingTool(tool) => write!(
                f,
                "Falta {}. Instálalo con:\n{}\ny vuelve a abrir Fastube. Si ya lo tienes, indica dónde está en Ajustes.",
                tool.name(),
                tool.install_command()
            ),
            Self::OldNode => write!(f, "Fastube necesita Node 22 o superior. Actualízalo."),
            Self::Network => write!(f, "No se pudo conectar con YouTube. Revisa tu conexión."),
            Self::Blocked => write!(
                f,
                "YouTube ha rechazado la petición. Espera unos minutos y reinténtalo."
            ),
            Self::ChannelNotFound => write!(f, "Este canal ya no está disponible."),
            Self::Timeout => write!(f, "YouTube tarda demasiado en responder."),
            Self::Extractor(detail) => {
                write!(f, "No se pudo leer la respuesta de YouTube.\n{detail}")
            }
            Self::Player(detail) => write!(f, "No se pudo reproducir: {detail}"),
            Self::Google(detail) => write!(f, "{detail}"),
            Self::SignedOut => write!(
                f,
                "El permiso de Google ha caducado. Vuelve a iniciar sesión en Ajustes."
            ),
            Self::Io(detail) => write!(f, "Error del sistema: {detail}"),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

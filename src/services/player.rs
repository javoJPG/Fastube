//! Reproduce un vídeo en una ventana de `mpv`.

use std::process::Stdio;

use iced::futures::channel::mpsc::Sender;
use iced::futures::{SinkExt, Stream};
use iced::stream;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use super::CREATE_NO_WINDOW;
use super::tools::Tools;
use crate::error::{Error, Tool};
use crate::models::VideoId;

/// Texto que `mpv` escribe cuando el vídeo está listo.
const PLAYING_MARK: &str = "FASTUBE_PLAYING";
/// `mpv` termina con este código cuando no puede abrir el vídeo.
const EXIT_NOT_PLAYED: i32 = 2;

#[derive(Debug, Clone)]
pub enum Event {
    Playing,
    /// El usuario cerró `mpv`, el vídeo terminó o hubo un error.
    Closed(Result<(), Error>),
}

/// Al descartar el flujo se cierra `mpv`.
pub fn play(id: VideoId) -> impl Stream<Item = Event> {
    stream::channel(4, async move |mut events: Sender<Event>| {
        let result = run(&id, &mut events).await;
        let _ = events.send(Event::Closed(result)).await;
    })
}

async fn run(id: &VideoId, events: &mut Sender<Event>) -> Result<(), Error> {
    let tools = Tools::detect();
    let mpv = tools.find(Tool::Mpv)?;
    tools.find(Tool::YtDlp)?;
    tools.find(Tool::Node)?;

    let mut child = Command::new(mpv)
        .args(arguments(id))
        .env("PATH", tools.path_var())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .kill_on_drop(true)
        .spawn()?;

    let mut problem = None;
    if let Some(stdout) = child.stdout.take() {
        let mut reader = BufReader::new(stdout);
        let mut line = Vec::new();
        while reader.read_until(b'\n', &mut line).await? > 0 {
            let text = String::from_utf8_lossy(&line);
            if text.contains(PLAYING_MARK) {
                let _ = events.send(Event::Playing).await;
            } else if problem.is_none() {
                problem = error_detail(&text);
            }
            line.clear();
        }
    }
    let status = child.wait().await?;
    if status.code() == Some(EXIT_NOT_PLAYED) {
        return Err(Error::Player(
            problem.unwrap_or_else(|| "mpv no pudo abrir el vídeo".to_owned()),
        ));
    }
    Ok(())
}

fn arguments(id: &VideoId) -> Vec<String> {
    let playing = format!("--term-playing-msg={PLAYING_MARK}");
    [
        "--hwdec=auto-safe",
        "--force-window=immediate",
        "--ytdl-raw-options=js-runtimes=node",
        "--ytdl-format=bv*[height<=1080]+ba/b[height<=1080]",
        // Solo errores y la marca, que `mpv` emite en el módulo `term-msg`.
        "--msg-level=all=error,term-msg=info",
        "--term-status-msg=",
        &playing,
        "--",
        &id.watch_url(),
    ]
    .map(str::to_owned)
    .to_vec()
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
    use iced::futures::StreamExt;

    fn id(id: &str) -> VideoId {
        VideoId::try_from(id.to_owned()).unwrap()
    }

    #[test]
    fn la_url_va_al_final_y_separada_de_las_opciones() {
        let args = arguments(&id("-abcdefghi_"));
        assert_eq!(
            args[args.len() - 2..],
            ["--", "https://www.youtube.com/watch?v=-abcdefghi_"]
        );
    }

    #[test]
    fn extrae_el_motivo_del_fallo() {
        let line = "[ytdl_hook] ERROR: [youtube] AAAAAAAAAAA: This video is unavailable\r\n";
        assert_eq!(
            error_detail(line).as_deref(),
            Some("This video is unavailable")
        );
        assert_eq!(error_detail("● Video --vid=1"), None);
    }

    #[tokio::test]
    #[ignore = "usa la red y abre mpv"]
    async fn un_video_inexistente_da_un_error_claro() {
        let events: Vec<Event> = play(id("AAAAAAAAAAA")).collect().await;
        assert!(
            matches!(&events[..], [Event::Closed(Err(Error::Player(m)))] if m.contains("unavailable")),
            "{events:?}"
        );
    }
}

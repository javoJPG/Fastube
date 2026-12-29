//! Consulta YouTube abriendo el extractor de Node, que se cierra al responder.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use std::{fs, io};

use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::time::timeout;

use super::tools::Tools;
use super::{CREATE_NO_WINDOW, cache_dir};
use crate::error::{Error, Tool};
use crate::models::Video;
use crate::storage::write_atomic;

const EXTRACTOR: &[u8] = include_bytes!("../../extractor/dist/extractor.mjs");
const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Serialize)]
struct Request<'a> {
    v: u8,
    #[serde(flatten)]
    operation: Operation<'a>,
}

#[derive(Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Operation<'a> {
    Search { query: &'a str },
    SearchMore { token: &'a str },
    Suggest { query: &'a str },
}

#[derive(Deserialize)]
struct Reply {
    ok: bool,
    #[serde(default)]
    videos: Vec<serde_json::Value>,
    next: Option<String>,
    #[serde(default)]
    suggestions: Vec<String>,
    error: Option<ReplyError>,
}

#[derive(Deserialize)]
struct ReplyError {
    kind: String,
    message: String,
}

/// Una página de resultados.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub videos: Vec<Video>,
    /// Lo que hay que pasar a [`search_more`] para seguir; `None` si no hay más.
    pub next: Option<String>,
}

// Al descartar cualquiera de estos futuros se cierra su proceso de Node.

pub async fn search(query: String) -> Result<Page, Error> {
    ask(Operation::Search { query: &query }).await.map(page)
}

pub async fn search_more(token: String) -> Result<Page, Error> {
    ask(Operation::SearchMore { token: &token }).await.map(page)
}

pub async fn suggest(query: String) -> Result<Vec<String>, Error> {
    let reply = ask(Operation::Suggest { query: &query }).await?;
    Ok(reply.suggestions)
}

fn page(reply: Reply) -> Page {
    Page {
        // Un vídeo incompleto no debe estropear el resto de la lista.
        videos: reply
            .videos
            .into_iter()
            .filter_map(|video| serde_json::from_value(video).ok())
            .collect(),
        next: reply.next,
    }
}

async fn ask(operation: Operation<'_>) -> Result<Reply, Error> {
    let request = serde_json::to_vec(&Request { v: 1, operation })
        .map_err(|e| Error::Extractor(e.to_string()))?;
    let output = timeout(TIMEOUT, run_extractor(&request))
        .await
        .map_err(|_| Error::Timeout)??;
    parse_reply(&output)
}

async fn run_extractor(request: &[u8]) -> Result<Vec<u8>, Error> {
    let node = Tools::detect().find(Tool::Node)?;
    let script = tokio::task::spawn_blocking(installed_extractor)
        .await
        .map_err(|e| Error::Io(e.to_string()))??;

    let mut child = Command::new(node)
        .arg(script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .kill_on_drop(true)
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        // Si Node muere antes de leer, el motivo está en su salida de errores.
        let _ = stdin.write_all(request).await;
    }
    let output = child.wait_with_output().await?;
    if output.stdout.is_empty() {
        let detail = String::from_utf8_lossy(&output.stderr);
        let detail = detail.lines().find(|l| l.contains("Error")).unwrap_or("");
        return Err(Error::Extractor(detail.chars().take(300).collect()));
    }
    Ok(output.stdout)
}

fn parse_reply(output: &[u8]) -> Result<Reply, Error> {
    let reply: Reply =
        serde_json::from_slice(output).map_err(|e| Error::Extractor(e.to_string()))?;
    if reply.ok {
        return Ok(reply);
    }
    let error = reply.error.unwrap_or(ReplyError {
        kind: String::new(),
        message: "error sin detalles".to_owned(),
    });
    Err(match error.kind.as_str() {
        "network" => Error::Network,
        "blocked" => Error::Blocked,
        "old_node" => Error::OldNode,
        _ => Error::Extractor(error.message),
    })
}

fn installed_extractor() -> io::Result<PathBuf> {
    install_extractor(&cache_dir()?)
}

/// Copia el extractor incrustado si falta o es distinto.
fn install_extractor(dir: &Path) -> io::Result<PathBuf> {
    let path = dir.join("extractor.mjs");
    if !fs::read(&path).is_ok_and(|current| current == EXTRACTOR) {
        write_atomic(&path, EXTRACTOR)?;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lee_videos_y_descarta_los_danados() {
        let reply = parse_reply(
            br#"{"ok":true,"videos":[
                {"id":"5C_HPTJg5ek","title":"Rust","channel_name":"Fireship","duration_s":149,"nuevo":1},
                {"id":"-abcdefghi_","title":"Directo","channel_name":null,"duration_s":null},
                {"id":"../malo","title":"x"},
                {"title":"sin id"}
            ],"next":"abc"}"#,
        )
        .unwrap();
        let Page { videos, next } = page(reply);
        assert_eq!(next.as_deref(), Some("abc"));
        assert_eq!(videos.len(), 2);
        assert_eq!(videos[0].duration_s, Some(149));
        assert_eq!(videos[1].channel_name, None);
    }

    #[test]
    fn traduce_los_errores() {
        let error = |kind: &str| {
            let json = format!(r#"{{"ok":false,"error":{{"kind":"{kind}","message":"m"}}}}"#);
            parse_reply(json.as_bytes()).err().unwrap()
        };
        assert_eq!(error("network"), Error::Network);
        assert_eq!(error("blocked"), Error::Blocked);
        assert_eq!(error("parse"), Error::Extractor("m".into()));
        for damaged in [&b""[..], b"{", b"{\"ok\":false}", b"[]"] {
            assert!(matches!(parse_reply(damaged), Err(Error::Extractor(_))));
        }
    }

    #[test]
    fn reemplaza_un_extractor_danado() {
        let dir = std::env::temp_dir().join(format!("fastube-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("extractor.mjs"), "roto").unwrap();
        let path = install_extractor(&dir).unwrap();
        assert!(fs::read(&path).unwrap() == EXTRACTOR);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn escribe_las_peticiones() {
        let json = serde_json::to_string(&Request {
            v: 1,
            operation: Operation::SearchMore { token: "t" },
        });
        assert_eq!(json.unwrap(), r#"{"v":1,"op":"search_more","token":"t"}"#);
    }

    #[tokio::test]
    #[ignore = "usa la red"]
    async fn busca_sigue_y_sugiere() {
        let first = search("canción en español".into()).await.unwrap();
        assert!(first.videos.len() >= 10);
        let more = search_more(first.next.unwrap());
        let (second, suggestions) = tokio::join!(more, suggest("canci".into()));
        assert!(second.unwrap().videos.len() >= 10);
        assert!(!suggestions.unwrap().is_empty());
    }
}

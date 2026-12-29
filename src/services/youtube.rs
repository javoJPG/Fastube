//! Consulta YouTube abriendo el extractor de Node, que se cierra al responder.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use std::{fs, io};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::time::timeout;

use super::CREATE_NO_WINDOW;
use super::tools::Tools;
use crate::error::{Error, Tool};
use crate::models::Video;

const EXTRACTOR: &[u8] = include_bytes!("../../extractor/dist/extractor.mjs");
const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Serialize)]
struct Request<'a> {
    v: u8,
    op: &'a str,
    query: &'a str,
}

#[derive(Deserialize)]
struct Reply {
    ok: bool,
    #[serde(default)]
    videos: Vec<serde_json::Value>,
    error: Option<ReplyError>,
}

#[derive(Deserialize)]
struct ReplyError {
    kind: String,
    message: String,
}

/// Si se descarta el futuro, el proceso de Node se cierra con él.
pub async fn search(query: String) -> Result<Vec<Video>, Error> {
    let request = serde_json::to_vec(&Request {
        v: 1,
        op: "search",
        query: &query,
    })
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

fn parse_reply(output: &[u8]) -> Result<Vec<Video>, Error> {
    let reply: Reply =
        serde_json::from_slice(output).map_err(|e| Error::Extractor(e.to_string()))?;
    if reply.ok {
        // Un vídeo incompleto no debe estropear el resto de la lista.
        return Ok(reply
            .videos
            .into_iter()
            .filter_map(|video| serde_json::from_value(video).ok())
            .collect());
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
    let dirs = ProjectDirs::from("", "", "Fastube")
        .ok_or_else(|| io::Error::other("no se encuentra la carpeta del usuario"))?;
    install_extractor(dirs.cache_dir())
}

/// Copia el extractor incrustado si falta o es distinto.
fn install_extractor(dir: &Path) -> io::Result<PathBuf> {
    let path = dir.join("extractor.mjs");
    if fs::read(&path).is_ok_and(|current| current == EXTRACTOR) {
        return Ok(path);
    }
    fs::create_dir_all(dir)?;
    let temporary = dir.join(format!("extractor.{}.tmp", std::process::id()));
    fs::write(&temporary, EXTRACTOR)?;
    fs::rename(&temporary, &path)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lee_videos_y_descarta_los_danados() {
        let videos = parse_reply(
            br#"{"ok":true,"videos":[
                {"id":"5C_HPTJg5ek","title":"Rust","channel_name":"Fireship","duration_s":149,"nuevo":1},
                {"id":"-abcdefghi_","title":"Directo","channel_name":null,"duration_s":null},
                {"id":"../malo","title":"x"},
                {"title":"sin id"}
            ]}"#,
        )
        .unwrap();
        assert_eq!(videos.len(), 2);
        assert_eq!(videos[0].duration_s, Some(149));
        assert_eq!(videos[1].channel_name, None);
    }

    #[test]
    fn traduce_los_errores() {
        let error = |kind: &str| {
            let json = format!(r#"{{"ok":false,"error":{{"kind":"{kind}","message":"m"}}}}"#);
            parse_reply(json.as_bytes()).unwrap_err()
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

    #[tokio::test]
    #[ignore = "usa la red"]
    async fn busca_en_youtube() {
        let videos = search("canción en español".into()).await.unwrap();
        assert!(videos.len() >= 10);
    }
}

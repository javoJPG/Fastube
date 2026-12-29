//! Consulta YouTube abriendo el extractor de Node, que se cierra al responder.

use std::collections::HashMap;
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use std::{fs, io};

use iced::futures::future::join;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::time::timeout;

use super::tools::Tools;
use super::{CREATE_NO_WINDOW, cache_dir};
use crate::error::{Error, Tool};
use crate::models::{Channel, ChannelId, Video, VideoId};
use crate::storage::write_atomic;

const EXTRACTOR: &[u8] = include_bytes!("../../extractor/dist/extractor.mjs");
/// Espera máxima por cada línea de respuesta.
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
    SearchMany { queries: &'a [String] },
    Mixes { seeds: &'a [VideoId] },
    MixMore { token: &'a str },
    Suggest { query: &'a str },
    Channel { ids: Vec<&'a ChannelId> },
    ChannelMore { token: &'a str },
}

#[derive(Deserialize)]
struct Reply {
    ok: bool,
    /// Canal al que corresponde.
    id: Option<ChannelId>,
    /// Búsqueda a la que corresponde.
    query: Option<String>,
    /// Vídeo del que sale el mix.
    seed: Option<VideoId>,
    #[serde(default)]
    videos: Vec<serde_json::Value>,
    next: Option<String>,
    avatar: Option<String>,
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
    /// Token para pedir la siguiente; `None` si no hay más.
    pub next: Option<String>,
    /// Dirección de la foto del canal, en las páginas de canal.
    pub avatar: Option<String>,
}

// Al descartar cualquiera de estos futuros se cierra su proceso de Node.

pub async fn search(query: String) -> Result<Page, Error> {
    ask(Operation::Search { query: &query }).await.map(page)
}

pub async fn search_more(token: String) -> Result<Page, Error> {
    ask(Operation::SearchMore { token: &token }).await.map(page)
}

/// Hace varias búsquedas con un solo proceso, cada una con su resultado.
pub async fn search_many(queries: Vec<String>) -> Vec<(String, Result<Page, Error>)> {
    let operation = Operation::SearchMany { queries: &queries };
    let mut lines = Vec::new();
    let end = exchange(operation, |line| lines.push(line)).await;
    match_replies(
        queries,
        &lines,
        end,
        |reply| reply.query.take(),
        Clone::clone,
    )
    .into_iter()
    .map(|(query, result)| (query, result.map(page)))
    .collect()
}

/// Los mixes que hace YouTube a partir de esos vídeos, con un solo proceso. Los
/// que no son de música suelen quedarse sin mix, y su página llega vacía.
pub async fn mixes(seeds: Vec<VideoId>) -> Vec<(VideoId, Result<Page, Error>)> {
    let mut lines = Vec::new();
    let end = exchange(Operation::Mixes { seeds: &seeds }, |line| lines.push(line)).await;
    match_replies(seeds, &lines, end, |reply| reply.seed.take(), Clone::clone)
        .into_iter()
        .map(|(seed, result)| (seed, result.map(page)))
        .collect()
}

pub async fn mix_more(token: String) -> Result<Page, Error> {
    ask(Operation::MixMore { token: &token }).await.map(page)
}

pub async fn suggest(query: String) -> Result<Vec<String>, Error> {
    let reply = ask(Operation::Suggest { query: &query }).await?;
    Ok(reply.suggestions)
}

/// Vídeos de un canal, los más recientes primero.
pub async fn channel(channel: Channel) -> Result<Page, Error> {
    let mut results = channels(vec![channel]).await;
    results.remove(0).1
}

pub async fn channel_more(channel: Channel, token: String) -> Result<Page, Error> {
    let reply = ask(Operation::ChannelMore { token: &token }).await?;
    Ok(channel_page(&channel, reply))
}

/// Consulta varios canales con un solo proceso. Cada uno tiene su resultado: si
/// uno falla, o si el proceso se corta, los demás se conservan.
pub async fn channels(channels: Vec<Channel>) -> Vec<(ChannelId, Result<Page, Error>)> {
    let operation = Operation::Channel {
        ids: channels.iter().map(|channel| &channel.id).collect(),
    };
    let mut lines = Vec::new();
    let end = exchange(operation, |line| lines.push(line)).await;
    match_channels(channels, &lines, end)
}

fn match_channels(
    channels: Vec<Channel>,
    lines: &[Vec<u8>],
    end: Result<(), Error>,
) -> Vec<(ChannelId, Result<Page, Error>)> {
    match_replies(
        channels,
        lines,
        end,
        |reply| reply.id.take(),
        |c| c.id.clone(),
    )
    .into_iter()
    .map(|(channel, result)| {
        let result = result.map(|reply| channel_page(&channel, reply));
        (channel.id, result)
    })
    .collect()
}

/// Da a cada cosa pedida la línea que lleva su clave.
fn match_replies<T, K: Eq + Hash>(
    asked: Vec<T>,
    lines: &[Vec<u8>],
    end: Result<(), Error>,
    take_key: impl Fn(&mut Reply) -> Option<K>,
    key: impl Fn(&T) -> K,
) -> Vec<(T, Result<Reply, Error>)> {
    let mut replies = HashMap::new();
    // Motivo para lo que se quede sin respuesta propia.
    let mut missing = end.err();
    for line in lines {
        match serde_json::from_slice::<Reply>(line) {
            Ok(mut reply) => match take_key(&mut reply) {
                Some(id) => {
                    replies.insert(id, check(reply));
                }
                None => missing = missing.or(check(reply).err()),
            },
            Err(e) => missing = missing.or(Some(Error::Extractor(e.to_string()))),
        }
    }
    let missing = missing.unwrap_or(Error::Extractor("falta una respuesta".to_owned()));
    asked
        .into_iter()
        .map(|asked| {
            let result = replies.remove(&key(&asked));
            (asked, result.unwrap_or_else(|| Err(missing.clone())))
        })
        .collect()
}

/// En la página de un canal, YouTube no repite en cada vídeo de quién es.
fn channel_page(channel: &Channel, reply: Reply) -> Page {
    let mut page = page(reply);
    for video in &mut page.videos {
        video.channel_id = Some(channel.id.clone());
        video.channel_name = Some(channel.name.clone());
        video.channel_avatar.clone_from(&page.avatar);
    }
    page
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
        avatar: reply.avatar,
    }
}

/// Para las operaciones que responden con una sola línea.
async fn ask(operation: Operation<'_>) -> Result<Reply, Error> {
    let mut reply = Vec::new();
    exchange(operation, |line| reply = line).await?;
    parse_reply(&reply)
}

/// Abre el extractor, le pasa la petición y entrega cada línea de la respuesta.
async fn exchange(operation: Operation<'_>, on_line: impl FnMut(Vec<u8>)) -> Result<(), Error> {
    let request = serde_json::to_vec(&Request { v: 1, operation })
        .map_err(|e| Error::Extractor(e.to_string()))?;
    let node = Tools::detect().find(Tool::Node)?;
    let script = tokio::task::spawn_blocking(installed_extractor)
        .await
        .map_err(|e| Error::Io(e.to_string()))??;
    let mut command = Command::new(node);
    command.arg(script);
    run(command, &request, TIMEOUT, on_line).await
}

async fn run(
    mut command: Command,
    request: &[u8],
    wait: Duration,
    mut on_line: impl FnMut(Vec<u8>),
) -> Result<(), Error> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .kill_on_drop(true)
        .spawn()?;
    let (Some(mut stdin), Some(stdout), Some(mut stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err(Error::Extractor("sin tuberías".to_owned()));
    };

    let read = async {
        // Si Node muere antes de leer, el motivo está en su salida de errores.
        let _ = stdin.write_all(request).await;
        drop(stdin);
        let mut lines = BufReader::new(stdout).split(b'\n');
        let mut answered = false;
        loop {
            match timeout(wait, lines.next_segment()).await {
                Ok(Ok(Some(line))) => {
                    answered = true;
                    on_line(line);
                }
                Ok(Ok(None)) => return Ok(answered),
                Ok(Err(e)) => return Err(e.into()),
                Err(_) => {
                    // Así termina también la lectura de los errores.
                    let _ = child.start_kill();
                    return Err(Error::Timeout);
                }
            }
        }
    };
    // Se lee a la vez: si se llenara, el proceso se quedaría esperando.
    let errors = async {
        let mut errors = Vec::new();
        let _ = stderr.read_to_end(&mut errors).await;
        errors
    };
    let (answered, errors) = join(read, errors).await;
    if answered? {
        return Ok(());
    }
    let detail = String::from_utf8_lossy(&errors);
    let detail = detail.lines().find(|l| l.contains("Error")).unwrap_or("");
    Err(Error::Extractor(detail.chars().take(300).collect()))
}

fn parse_reply(line: &[u8]) -> Result<Reply, Error> {
    check(serde_json::from_slice(line).map_err(|e| Error::Extractor(e.to_string()))?)
}

fn check(reply: Reply) -> Result<Reply, Error> {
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
        "not_found" => Error::ChannelNotFound,
        "old_node" => Error::OldNode,
        _ => Error::Extractor(error.message),
    })
}

fn installed_extractor() -> io::Result<PathBuf> {
    install_extractor(&cache_dir()?)
}

/// Copia el extractor incrustado si falta o es distinto. Las consultas que
/// coinciden esperan a que termine la primera.
fn install_extractor(dir: &Path) -> io::Result<PathBuf> {
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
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
        let Page { videos, next, .. } = page(reply);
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

    fn channel(n: u8) -> Channel {
        Channel {
            id: ChannelId::try_from(format!("UC{n:022}")).unwrap(),
            name: format!("Canal {n}"),
        }
    }

    #[test]
    fn el_fallo_de_un_canal_no_afecta_a_los_demas() {
        let lines = [
            br#"{"ok":true,"id":"UC0000000000000000000001","videos":[{"id":"5C_HPTJg5ek","title":"t"}],"next":null}"#.to_vec(),
            br#"{"ok":false,"id":"UC0000000000000000000002","error":{"kind":"not_found","message":"m"}}"#.to_vec(),
        ];
        let ask = |lines: &[Vec<u8>], end| {
            match_channels(vec![channel(3), channel(2), channel(1)], lines, end)
        };
        let results = ask(&lines, Err(Error::Timeout));
        assert_eq!(results[0], (channel(3).id, Err(Error::Timeout)));
        assert_eq!(results[1], (channel(2).id, Err(Error::ChannelNotFound)));
        let video = &results[2].1.as_ref().unwrap().videos[0];
        assert_eq!(video.channel(), Some(channel(1)));

        // Un fallo general, sin canal, vale para todos.
        let general = br#"{"ok":false,"error":{"kind":"network","message":"m"}}"#.to_vec();
        let results = ask(&[general], Ok(()));
        assert!(results.iter().all(|(_, r)| *r == Err(Error::Network)));
    }

    #[tokio::test]
    async fn entrega_lo_que_llego_antes_de_cortarse() {
        let node = |script: &str| {
            let mut command = Command::new(Tools::detect().find(Tool::Node).unwrap());
            command.args(["-e", script]);
            command
        };
        let fails = node("throw new Error('roto')");
        let end = run(fails, b"{}", TIMEOUT, |_| {}).aTIMEOUT;
        assert!(matches!(end, Err(Error::Extractor(e)) if e.contains("roto")));

        // Node ya ha arrancado una vez: la primera puede tardar varios segundos.
        let wait = Duration::from_secs(5);
        let mut lines = Vec::new();
        let hangs =
            node("console.log('uno'); console.error('x'.repeat(1e6)); setInterval(()=>{}, 1e3)");
        let end = run(hangs, b"{}", wait, |line| lines.push(line)).await;
        assert_eq!((end, lines), (Err(Error::Timeout), vec![b"uno".to_vec()]));
    }

    #[test]
    fn reemplaza_un_extractor_danado() {
        let dir = std::env::temp_dir().join(format!("fastube-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("extractor.mjs"), "roto").unwrap();
        // Al abrir una versión nueva pueden coincidir varias consultas.
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    let path = install_extractor(&dir).unwrap();
                    assert!(fs::read(path).unwrap() == EXTRACTOR);
                });
            }
        });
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

    #[tokio::test]
    #[ignore = "usa la red"]
    async fn hace_varias_busquedas_a_la_vez() {
        let queries = vec!["rust programming".to_owned(), "canción".to_owned()];
        let results = search_many(queries.clone()).await;
        for (query, (asked, result)) in queries.iter().zip(results) {
            assert_eq!(*query, asked);
            assert!(result.unwrap().videos.len() >= 10);
        }
    }

    #[tokio::test]
    #[ignore = "usa la red"]
    async fn hace_mixes_y_los_sigue() {
        let seed = |id: &str| VideoId::try_from(id.to_owned()).unwrap();
        let mut results = mixes(vec![seed("5C_HPTJg5ek"), seed("dQw4w9WgXcQ")]).await;
        assert!(
            results.remove(0).1.unwrap().videos.is_empty(),
            "no es música"
        );
        let mix = results.remove(0).1.unwrap();
        assert!(mix.videos.len() >= 20);
        assert!(mix_more(mix.next.unwrap()).await.unwrap().videos.len() >= 20);
    }

    #[tokio::test]
    #[ignore = "usa la red"]
    async fn lee_canales_aunque_uno_falle() {
        let fireship = Channel {
            id: ChannelId::try_from("UCsBjURrPoezykLs9EqgamOA".to_owned()).unwrap(),
            name: "Fireship".into(),
        };
        let results = channels(vec![channel(0), fireship.clone()]).await;
        assert_eq!(results[0].1, Err(Error::ChannelNotFound));
        let first = results[1].1.clone().unwrap();
        assert!(first.videos.iter().filter(|v| v.age().is_some()).count() >= 20);
        let more = channel_more(fireship, first.next.unwrap()).await.unwrap();
        assert!(more.videos.len() >= 20);
    }
}

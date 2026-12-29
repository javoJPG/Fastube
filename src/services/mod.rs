pub mod player;
pub mod thumbnails;
pub mod tools;
pub mod youtube;

use std::path::PathBuf;
use std::{fs, io, path::Path};

use directories::ProjectDirs;

/// `%LOCALAPPDATA%\Fastube\cache`
fn cache_dir() -> io::Result<PathBuf> {
    ProjectDirs::from("", "", "Fastube")
        .map(|dirs| dirs.cache_dir().to_owned())
        .ok_or_else(|| io::Error::other("no se encuentra la carpeta del usuario"))
}

/// Escribe en un temporal y lo renombra, para no dejar nunca un archivo a medias.
fn write_atomic(path: &Path, contents: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&temporary, contents)?;
    fs::rename(&temporary, path)
}

/// Evita que Windows abra una consola por cada proceso auxiliar.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

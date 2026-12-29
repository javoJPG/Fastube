pub mod google;
pub mod native;
pub mod player;
pub mod resolver;
pub mod thumbnails;
pub mod tools;
pub mod youtube;

use std::io;
use std::path::PathBuf;

use directories::ProjectDirs;

/// `%LOCALAPPDATA%\Fastube\cache`
fn cache_dir() -> io::Result<PathBuf> {
    ProjectDirs::from("", "", "Fastube")
        .map(|dirs| dirs.cache_dir().to_owned())
        .ok_or_else(|| io::Error::other("no se encuentra la carpeta del usuario"))
}

/// Evita que Windows abra una consola por cada proceso auxiliar.
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

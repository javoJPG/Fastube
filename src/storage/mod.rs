//! Datos del usuario y archivos en disco.

mod repository;

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{env, fs};

use directories::BaseDirs;

pub use repository::{Collection, Entry, now};

/// `%APPDATA%\Fastube`, o la carpeta de `FASTUBE_DATA_DIR` si está definida.
pub fn data_dir() -> Option<PathBuf> {
    if let Some(dir) = env::var_os("FASTUBE_DATA_DIR").filter(|dir| !dir.is_empty()) {
        return Some(dir.into());
    }
    BaseDirs::new().map(|dirs| dirs.data_dir().join("Fastube"))
}

/// Escribe en un temporal y lo renombra, para no dejar nunca un archivo a medias.
pub fn write_atomic(path: &Path, contents: &[u8]) -> io::Result<()> {
    write(path, contents, false)
}

/// Como [`write_atomic`], y espera a que esté en el disco antes de reemplazar:
/// un corte de luz deja el archivo anterior o el nuevo, nunca uno vacío.
fn write_durable(path: &Path, contents: &[u8]) -> io::Result<()> {
    write(path, contents, true)
}

fn write(path: &Path, contents: &[u8], durable: bool) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    // Con un nombre distinto cada vez, dos escrituras a la vez no se estorban.
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let temporary = path.with_extension(format!("{}-{number}.tmp", std::process::id()));
    let mut file = fs::File::create(&temporary)?;
    file.write_all(contents)?;
    if durable {
        file.sync_all()?;
    }
    drop(file);
    fs::rename(&temporary, path)
}

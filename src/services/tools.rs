//! Localiza los programas externos.

use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::error::{Error, Tool};

/// PATH del usuario más las carpetas donde winget deja `mpv` y `yt-dlp`.
///
/// Un programa recién instalado no aparece en el PATH de los procesos que ya
/// estaban abiertos, así que se busca también en su carpeta.
pub struct Tools {
    dirs: Vec<PathBuf>,
}

impl Tools {
    pub fn detect() -> Self {
        let mut dirs: Vec<PathBuf> = env::var_os("PATH")
            .map(|path| env::split_paths(&path).collect())
            .unwrap_or_default();
        if let Some(local) = env::var_os("LOCALAPPDATA") {
            dirs.extend(winget_dirs(
                &Path::new(&local).join(r"Microsoft\WinGet\Packages"),
            ));
        }
        Self { dirs }
    }

    pub fn find(&self, tool: Tool) -> Result<PathBuf, Error> {
        self.dirs
            .iter()
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(tool.exe()))
            .find(|path| path.is_file())
            .ok_or(Error::MissingTool(tool))
    }

    /// PATH para los procesos hijos: `mpv` necesita encontrar `yt-dlp` y Node.
    pub fn path_var(&self) -> OsString {
        env::join_paths(&self.dirs).unwrap_or_else(|_| env::var_os("PATH").unwrap_or_default())
    }
}

fn winget_dirs(packages: &Path) -> Vec<PathBuf> {
    let Ok(entries) = packages.read_dir() else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with("mpv-player.mpv_") || name.starts_with("yt-dlp.yt-dlp_")
        })
        .map(|entry| entry.path())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avisa_de_lo_que_falta() {
        let tools = Tools { dirs: Vec::new() };
        let error = tools.find(Tool::Mpv).unwrap_err();
        assert_eq!(error, Error::MissingTool(Tool::Mpv));
        assert!(error.to_string().contains("mpv-player.mpv"));
    }
}

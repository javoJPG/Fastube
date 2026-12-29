//! Localiza los programas externos.

use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{PoisonError, RwLock};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Tool};

/// Rutas elegidas en Ajustes. Sin ruta, el programa se busca solo.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Paths {
    mpv: Option<PathBuf>,
    yt_dlp: Option<PathBuf>,
    node: Option<PathBuf>,
}

impl Paths {
    pub fn get(&self, tool: Tool) -> Option<&Path> {
        match tool {
            Tool::Mpv => &self.mpv,
            Tool::YtDlp => &self.yt_dlp,
            Tool::Node => &self.node,
        }
        .as_deref()
    }

    pub fn set(&mut self, tool: Tool, path: Option<PathBuf>) {
        match tool {
            Tool::Mpv => self.mpv = path,
            Tool::YtDlp => self.yt_dlp = path,
            Tool::Node => self.node = path,
        }
    }
}

/// Las que usa [`Tools::detect`].
static CHOSEN: RwLock<Paths> = RwLock::new(Paths {
    mpv: None,
    yt_dlp: None,
    node: None,
});

/// Se aplican a los programas que se abran a partir de ahora.
pub fn use_paths(paths: Paths) {
    *CHOSEN.write().unwrap_or_else(PoisonError::into_inner) = paths;
}

/// Comprueba lo escrito en Ajustes: el programa o la carpeta donde está.
/// `None` es volver a buscarlo solo.
pub fn check_path(tool: Tool, written: &str) -> Result<Option<PathBuf>, String> {
    // «Copiar como ruta de acceso» del Explorador la pone entre comillas.
    let written = written.trim().trim_matches('"').trim();
    if written.is_empty() {
        return Ok(None);
    }
    let mut path = PathBuf::from(written);
    if !path.is_absolute() {
        return Err(r"Escribe la ruta completa, desde C:\.".to_owned());
    }
    if path.is_dir() {
        path.push(tool.exe());
    }
    // Con otro nombre, `mpv` no encontraría a los demás.
    if !path
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case(tool.exe()))
    {
        return Err(format!("El archivo tiene que ser {}.", tool.exe()));
    }
    if !path.is_file() {
        return Err(format!("No existe {}.", path.display()));
    }
    Ok(Some(path))
}

/// PATH del usuario más las carpetas donde winget deja `mpv` y `yt-dlp`.
///
/// Un programa recién instalado no aparece en el PATH de los procesos que ya
/// estaban abiertos, así que se busca también en su carpeta.
pub struct Tools {
    chosen: Paths,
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
        let chosen = CHOSEN
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        Self { chosen, dirs }
    }

    /// Si la ruta elegida ya no existe, se busca como si no la hubiera.
    pub fn find(&self, tool: Tool) -> Result<PathBuf, Error> {
        if let Some(path) = self.chosen.get(tool)
            && path.is_absolute()
            && path.is_file()
        {
            return Ok(path.to_owned());
        }
        self.dirs
            .iter()
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(tool.exe()))
            .find(|path| path.is_file())
            .ok_or(Error::MissingTool(tool))
    }

    /// PATH para los procesos hijos: `mpv` necesita encontrar `yt-dlp` y Node.
    pub fn path_var(&self) -> OsString {
        let chosen = [Tool::YtDlp, Tool::Node]
            .into_iter()
            .filter_map(|tool| self.chosen.get(tool)?.parent());
        let dirs = chosen.chain(self.dirs.iter().map(PathBuf::as_path));
        env::join_paths(dirs).unwrap_or_else(|_| env::var_os("PATH").unwrap_or_default())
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
        let tools = Tools {
            chosen: Paths::default(),
            dirs: Vec::new(),
        };
        let error = tools.find(Tool::Mpv).unwrap_err();
        assert_eq!(error, Error::MissingTool(Tool::Mpv));
        assert!(error.to_string().contains("mpv-player.mpv"));
    }

    #[test]
    fn la_ruta_elegida_va_primero() {
        let root = env::temp_dir().join(format!("fastube-rutas-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        for dir in [&a, &b] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("yt-dlp.exe"), "").unwrap();
        }
        let find = |written: &str| check_path(Tool::YtDlp, written);
        let file = b.join("yt-dlp.exe");
        assert_eq!(find("  "), Ok(None));
        assert_eq!(
            find(&format!("\"{}\"", file.display())),
            Ok(Some(file.clone()))
        );
        assert_eq!(
            find(b.to_str().unwrap()),
            Ok(Some(file.clone())),
            "la carpeta vale"
        );
        assert!(find("yt-dlp.exe").is_err());
        assert!(
            find(root.to_str().unwrap())
                .unwrap_err()
                .contains("No existe")
        );
        assert!(
            check_path(Tool::Mpv, file.to_str().unwrap())
                .unwrap_err()
                .contains("mpv.exe")
        );

        let mut tools = Tools {
            chosen: Paths::default(),
            dirs: vec![a.clone()],
        };
        assert_eq!(tools.find(Tool::YtDlp), Ok(a.join("yt-dlp.exe")));
        tools.chosen.set(Tool::YtDlp, Some(file.clone()));
        assert_eq!(tools.find(Tool::YtDlp), Ok(file.clone()));
        let path = tools.path_var();
        assert_eq!(env::split_paths(&path).collect::<Vec<_>>(), [b, a.clone()]);
        std::fs::remove_file(file).unwrap();
        assert_eq!(tools.find(Tool::YtDlp), Ok(a.join("yt-dlp.exe")));
        std::fs::remove_dir_all(root).unwrap();
    }
}

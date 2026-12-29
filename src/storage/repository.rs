//! Listas guardadas en JSON: historial, favoritos y suscripciones.

use std::collections::HashSet;
use std::hash::Hash;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{fs, mem};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::write_durable;

const VERSION: u32 = 1;

/// Lo que se puede guardar en una [`Collection`].
pub trait Entry: Clone + Serialize + DeserializeOwned {
    type Id: Clone + Eq + Hash;

    fn id(&self) -> &Self::Id;
}

#[derive(Serialize)]
struct Document<'a, T> {
    version: u32,
    items: &'a [T],
}

#[derive(Deserialize)]
struct RawDocument {
    version: u32,
    items: Vec<serde_json::Value>,
}

/// Elementos sin repetir, del más reciente al más antiguo.
pub struct Collection<T: Entry> {
    items: Vec<T>,
    ids: HashSet<T::Id>,
    limit: usize,
    /// Aumenta con cada cambio.
    revision: u64,
    /// `None` si no se puede guardar: los cambios duran hasta cerrar.
    file: Option<File>,
}

#[derive(Debug, Clone)]
struct File {
    path: PathBuf,
    /// Última revisión escrita. Bloquearlo da el turno para escribir.
    written: Arc<Mutex<u64>>,
}

/// Una escritura pendiente. Si ya se escribió algo más nuevo, no hace nada.
pub struct Save<T> {
    items: Vec<T>,
    revision: u64,
    file: File,
}

impl<T: Entry> Default for Collection<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            ids: HashSet::new(),
            limit: 0,
            revision: 0,
            file: None,
        }
    }
}

impl<T: Entry> Collection<T> {
    /// Abre `dir/name.json`. Si hubo algún problema devuelve también un aviso
    /// para el usuario. Nunca se pierde un archivo que no se entiende: antes de
    /// sustituirlo se aparta una copia.
    pub fn open(dir: &Path, name: &str, limit: usize) -> (Self, Option<String>) {
        let path = dir.join(format!("{name}.json"));
        let mut collection = Self {
            limit,
            file: Some(File {
                path: path.clone(),
                written: Arc::default(),
            }),
            ..Self::default()
        };
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return (collection, None),
            Err(e) => {
                collection.file = None;
                let notice = format!(
                    "No se pudo leer {}: {e}. Los cambios no se guardarán hasta que vuelvas a abrir Fastube.",
                    path.display()
                );
                return (collection, Some(notice));
            }
        };

        let (items, damaged) = parse(&bytes);
        for item in items {
            if collection.ids.insert(T::id(&item).clone()) {
                collection.items.push(item);
            }
        }
        if !damaged {
            return (collection, None);
        }
        let backup = path.with_extension(format!("{}.bak", now()));
        let notice = match fs::copy(&path, &backup) {
            Ok(_) => {
                // Se escribirá lo recuperado, para no repetir el aviso.
                collection.revision = 1;
                format!(
                    "Parte de {} no se pudo leer. Hay una copia del original en {}.",
                    path.display(),
                    backup.display()
                )
            }
            Err(e) => {
                collection.file = None;
                format!(
                    "{} está dañado y no se pudo copiar: {e}. Los cambios no se guardarán.",
                    path.display()
                )
            }
        };
        (collection, Some(notice))
    }

    #[cfg(any(test, feature = "medir"))]
    pub fn in_memory(limit: usize) -> Self {
        Self {
            limit,
            ..Self::default()
        }
    }

    pub fn items(&self) -> &[T] {
        &self.items
    }

    pub fn contains(&self, id: &T::Id) -> bool {
        self.ids.contains(id)
    }

    /// Lo pone el primero, y lo quita de donde estuviera.
    pub fn put(&mut self, item: T) {
        self.remove(item.id());
        self.ids.insert(item.id().clone());
        self.items.insert(0, item);
        for old in self.items.drain(self.limit.min(self.items.len())..) {
            self.ids.remove(old.id());
        }
        self.revision += 1;
    }

    pub fn get(&self, id: &T::Id) -> Option<&T> {
        let known = self.ids.contains(id);
        self.items.iter().find(|item| known && item.id() == id)
    }

    /// Lo cambia sin moverlo de sitio, si está.
    pub fn edit(&mut self, id: &T::Id, change: impl FnOnce(&mut T)) {
        if self.ids.contains(id)
            && let Some(item) = self.items.iter_mut().find(|item| item.id() == id)
        {
            change(item);
            self.revision += 1;
        }
    }

    pub fn remove(&mut self, id: &T::Id) {
        if self.ids.remove(id) {
            self.items.retain(|item| item.id() != id);
            self.revision += 1;
        }
    }

    pub fn clear(&mut self) {
        self.ids.clear();
        if !mem::take(&mut self.items).is_empty() {
            self.revision += 1;
        }
    }

    /// Lo que falta por escribir, si falta algo.
    pub fn pending(&self) -> Option<Save<T>> {
        let file = self.file.as_ref()?;
        (self.revision > *lock(&file.written)).then(|| Save {
            items: self.items.clone(),
            revision: self.revision,
            file: file.clone(),
        })
    }
}

impl<T: Serialize> Save<T> {
    /// Escribe en disco. Las escrituras de un mismo archivo se hacen por turnos
    /// y una antigua nunca pisa a otra más nueva.
    pub fn run(self) -> Result<(), String> {
        let mut written = lock(&self.file.written);
        if self.revision <= *written {
            return Ok(());
        }
        let document = Document {
            version: VERSION,
            items: &self.items,
        };
        let path = &self.file.path;
        serde_json::to_vec(&document)
            .map_err(io::Error::from)
            .and_then(|json| write_durable(path, &json))
            .map_err(|e| format!("No se pudo guardar {}: {e}", path.display()))?;
        *written = self.revision;
        Ok(())
    }
}

fn lock(written: &Mutex<u64>) -> std::sync::MutexGuard<'_, u64> {
    written.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Lo que se pudo leer, y si algo se quedó fuera.
fn parse<T: DeserializeOwned>(bytes: &[u8]) -> (Vec<T>, bool) {
    match serde_json::from_slice::<RawDocument>(bytes) {
        Ok(document) if document.version == VERSION => {
            let total = document.items.len();
            let items: Vec<T> = document
                .items
                .into_iter()
                .filter_map(|item| serde_json::from_value(item).ok())
                .collect();
            let damaged = items.len() < total;
            (items, damaged)
        }
        _ => (Vec::new(), true),
    }
}

/// Segundos desde 1970.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Saved, Video, VideoId};

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("fastube-datos-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            Self(dir)
        }

        fn open(&self) -> (Collection<Saved>, Option<String>) {
            Collection::open(&self.0, "history", 3)
        }

        fn backups(&self) -> Vec<PathBuf> {
            fs::read_dir(&self.0)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .filter(|path| path.extension().is_some_and(|e| e == "bak"))
                .collect()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn video(id: &str) -> Video {
        Video {
            id: VideoId::try_from(id.to_owned()).unwrap(),
            title: format!("Título {id} 🎵"),
            channel_id: None,
            channel_name: None,
            channel_avatar: None,
            duration_s: Some(1),
            published_text: Some("5y ago".into()),
            views_text: Some("1 view".into()),
            thumbnail: None,
        }
    }

    fn ids(collection: &Collection<Saved>) -> Vec<String> {
        let first = |saved: &Saved| saved.video.title.chars().nth(7).unwrap().to_string();
        collection.items().iter().map(first).collect()
    }

    const A: &str = "aaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbb";
    const C: &str = "ccccccccccc";
    const D: &str = "ddddddddddd";

    #[test]
    fn ordena_sin_repetir_y_respeta_el_limite() {
        let (mut history, _) = Folder::new("orden").open();
        for id in [A, B, C, A, D] {
            history.put(Saved::new(&video(id), 1));
        }
        assert_eq!(ids(&history), ["d", "a", "c"]);
        assert!(!history.contains(&video(B).id));
    }

    #[test]
    fn sobrevive_al_cierre() {
        let folder = Folder::new("cierre");
        let (mut history, notice) = folder.open();
        assert_eq!(notice, None);
        assert!(history.pending().is_none(), "sin cambios no se escribe");
        history.put(Saved::new(&video(A), 100));
        history.put(Saved::new(&video(B), 200));
        history.pending().unwrap().run().unwrap();
        assert!(history.pending().is_none());

        let (history, notice) = folder.open();
        assert_eq!(notice, None);
        assert_eq!(ids(&history), ["b", "a"]);
        assert_eq!(history.items()[0].at, 200);
        assert_eq!(history.items()[0].video.published_text, None, "caduca");
    }

    #[test]
    fn una_escritura_antigua_no_pisa_a_la_nueva() {
        let folder = Folder::new("turnos");
        let (mut history, _) = folder.open();
        history.put(Saved::new(&video(A), 1));
        let old = history.pending().unwrap();
        history.put(Saved::new(&video(B), 2));
        history.pending().unwrap().run().unwrap();
        old.run().unwrap();
        assert_eq!(ids(&folder.open().0), ["b", "a"]);
    }

    #[test]
    fn un_archivo_danado_se_aparta_y_no_se_pierde() {
        for damaged in ["", "{", "[]", r#"{"version":2,"items":[]}"#] {
            let folder = Folder::new("roto");
            fs::create_dir_all(&folder.0).unwrap();
            fs::write(folder.0.join("history.json"), damaged).unwrap();
            let (mut history, notice) = folder.open();
            assert!(notice.unwrap().contains(".bak"));
            history.put(Saved::new(&video(A), 1));
            history.pending().unwrap().run().unwrap();
            assert_eq!(fs::read_to_string(&folder.backups()[0]).unwrap(), damaged);
            assert_eq!(ids(&folder.open().0), ["a"]);
        }
    }

    #[test]
    fn conserva_lo_que_se_entiende() {
        let folder = Folder::new("parcial");
        let (mut history, _) = folder.open();
        history.put(Saved::new(&video(A), 1));
        history.pending().unwrap().run().unwrap();
        let path = folder.0.join("history.json");
        let json = fs::read_to_string(&path).unwrap();
        fs::write(&path, json.replace("[{", r#"[{"at":1},{"#)).unwrap();
        let (history, notice) = folder.open();
        assert_eq!(ids(&history), ["a"]);
        assert!(notice.is_some());
        assert_eq!(folder.backups().len(), 1);
    }

    #[test]
    fn si_no_se_puede_leer_no_se_sobrescribe() {
        let folder = Folder::new("ilegible");
        // Una carpeta con ese nombre da un error que no es «no existe».
        fs::create_dir_all(folder.0.join("history.json")).unwrap();
        let (mut history, notice) = folder.open();
        assert!(notice.is_some());
        history.put(Saved::new(&video(A), 1));
        assert!(history.pending().is_none());
    }
}

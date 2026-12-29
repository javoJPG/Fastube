//! Recomendaciones de Inicio: vídeos de lo último que se ha buscado, mezclados.

use std::collections::HashMap;

use iced::task;

use super::without_repeated;
use crate::error::Error;
use crate::models::Video;

/// Búsquedas que se tienen en cuenta, las más recientes.
const SEARCHES: usize = 4;
/// Segundos durante los que no se vuelve a pedir lo mismo.
const FRESH: u64 = 60 * 60;
/// Espera antes de repetir una búsqueda que ha fallado.
const RETRY: u64 = 60;

#[derive(Default)]
pub struct Recommended {
    found: HashMap<String, Found>,
    videos: Vec<Video>,
    /// Consulta en curso.
    pub task: Option<task::Handle>,
}

struct Found {
    /// Momento a partir del cual se vuelve a pedir.
    until: u64,
    videos: Vec<Video>,
}

impl Recommended {
    /// Uno de cada búsqueda por turnos, empezando por la más reciente.
    pub fn videos(&self) -> &[Video] {
        &self.videos
    }

    /// Búsquedas que faltan por pedir.
    pub fn stale(&self, searches: &[String], now: u64) -> Vec<String> {
        let stale = |query: &&String| self.found.get(*query).is_none_or(|f| now >= f.until);
        let recent = searches.iter().take(SEARCHES);
        recent.filter(stale).cloned().collect()
    }

    /// Una búsqueda que falla conserva lo que ya se tenía de ella.
    pub fn receive(&mut self, query: String, result: Result<Vec<Video>, Error>, now: u64) {
        let found = self.found.entry(query).or_insert(Found {
            until: 0,
            videos: Vec::new(),
        });
        match result {
            Ok(videos) => {
                found.until = now + FRESH;
                found.videos = videos;
            }
            Err(_) => found.until = now + RETRY,
        }
    }

    /// Rehace la lista con las búsquedas que se recuerdan.
    pub fn merge(&mut self, searches: &[String]) {
        self.found.retain(|query, _| searches.contains(query));
        let recent = searches.iter().take(SEARCHES);
        let mut turns: Vec<_> = recent
            .filter_map(|query| self.found.get(query))
            .map(|found| found.videos.iter())
            .collect();
        let mut mixed = Vec::new();
        while !turns.is_empty() {
            turns.retain_mut(|videos| match videos.next() {
                Some(video) => {
                    mixed.push(video.clone());
                    true
                }
                None => false,
            });
        }
        self.videos = without_repeated(&[], mixed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn videos(ids: &[&str]) -> Vec<Video> {
        let video = |id: &&str| {
            let json = format!(r#"{{"id":"{id:a>11}","title":"t"}}"#);
            serde_json::from_str(&json).unwrap()
        };
        ids.iter().map(video).collect()
    }

    fn ids(recommended: &Recommended) -> Vec<String> {
        let id = |video: &Video| String::from(video.id.clone());
        let short = |id: String| id.trim_start_matches('a').to_owned();
        recommended.videos().iter().map(id).map(short).collect()
    }

    #[test]
    fn mezcla_por_turnos_sin_repetir() {
        let searches = ["x".to_owned(), "y".to_owned()];
        let mut recommended = Recommended::default();
        recommended.receive("y".into(), Ok(videos(&["4", "2", "5", "6"])), 0);
        recommended.receive("x".into(), Ok(videos(&["1", "2"])), 0);
        recommended.merge(&searches);
        assert_eq!(ids(&recommended), ["1", "4", "2", "5", "6"]);
        // Al olvidar una búsqueda se va lo que trajo.
        recommended.merge(&searches[..1]);
        assert_eq!(ids(&recommended), ["1", "2"]);
        recommended.merge(&[]);
        assert!(recommended.videos().is_empty());
        assert_eq!(recommended.stale(&searches, 0).len(), 2);
    }

    #[test]
    fn pide_solo_lo_que_falta() {
        let searches: Vec<String> = (0..9).map(|n| n.to_string()).collect();
        let mut recommended = Recommended::default();
        assert_eq!(recommended.stale(&searches, 0), ["0", "1", "2", "3"]);
        recommended.receive("0".into(), Ok(videos(&["1"])), 0);
        recommended.receive("1".into(), Err(Error::Network), 0);
        assert_eq!(recommended.stale(&searches, 0), ["2", "3"]);
        assert_eq!(recommended.stale(&searches, RETRY), ["1", "2", "3"]);
        // Un fallo posterior no quita lo que ya había.
        recommended.receive("0".into(), Err(Error::Network), FRESH);
        recommended.merge(&searches);
        assert_eq!(ids(&recommended), ["1"]);
    }
}

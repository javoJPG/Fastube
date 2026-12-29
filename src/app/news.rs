//! Novedades: los vídeos recientes de todas las suscripciones, mezclados.

use std::cmp::Reverse;
use std::collections::HashMap;

use iced::task;

use super::without_repeated;
use crate::error::Error;
use crate::models::{Channel, ChannelId, Subscription, Video};
use crate::services::youtube::Page;

/// Segundos durante los que no se vuelve a preguntar por un canal.
const FRESH: u64 = 15 * 60;

#[derive(Default)]
pub struct News {
    channels: HashMap<ChannelId, Fetched>,
    failed: HashMap<ChannelId, Error>,
    videos: Vec<Video>,
    /// Consulta en curso, y su número para ignorar las anteriores.
    pub task: Option<task::Handle>,
    pub request: u64,
}

struct Fetched {
    at: u64,
    /// Se ha pedido actualizarlo antes de tiempo.
    expired: bool,
    videos: Vec<Video>,
}

impl News {
    /// Los más recientes primero.
    pub fn videos(&self) -> &[Video] {
        &self.videos
    }

    /// Canales por los que hay que preguntar. Los que acaban de fallar esperan a
    /// que se reintente con [`News::retry`].
    pub fn stale(&self, subscriptions: &[Subscription], now: u64) -> Vec<Channel> {
        subscriptions
            .iter()
            .map(|subscription| &subscription.channel)
            .filter(|channel| !self.failed.contains_key(&channel.id))
            .filter(|channel| {
                self.channels.get(&channel.id).is_none_or(|fetched| {
                    fetched.expired || now.saturating_sub(fetched.at) >= FRESH
                })
            })
            .cloned()
            .collect()
    }

    pub fn retry(&mut self) {
        self.failed.clear();
    }

    /// Lo que ya se tenía sigue a la vista, pero se volverá a pedir todo.
    pub fn expire(&mut self) {
        self.failed.clear();
        for fetched in self.channels.values_mut() {
            fetched.expired = true;
        }
    }

    /// Un canal que falla conserva los vídeos que ya se tenían de él.
    pub fn receive(
        &mut self,
        results: Vec<(ChannelId, Result<Page, Error>)>,
        subscriptions: &[Subscription],
        now: u64,
    ) {
        for (id, result) in results {
            match result {
                Ok(page) => {
                    self.failed.remove(&id);
                    let fetched = Fetched {
                        at: now,
                        expired: false,
                        videos: page.videos,
                    };
                    self.channels.insert(id, fetched);
                }
                Err(error) => {
                    self.failed.insert(id, error);
                }
            }
        }
        self.merge(subscriptions);
    }

    /// Rehace la lista con los canales a los que se sigue suscrito.
    pub fn merge(&mut self, subscriptions: &[Subscription]) {
        let subscribed = |id: &ChannelId| subscriptions.iter().any(|s| s.channel.id == *id);
        self.channels.retain(|id, _| subscribed(id));
        self.failed.retain(|id, _| subscribed(id));

        let mut dated: Vec<(u64, &Video)> = subscriptions
            .iter()
            .filter_map(|subscription| self.channels.get(&subscription.channel.id))
            .flat_map(Fetched::dated)
            .collect();
        // Es estable: a igual fecha se respeta el orden de cada canal.
        dated.sort_by_key(|(published, _)| Reverse(*published));
        let videos = dated.into_iter().map(|(_, video)| video.clone()).collect();
        self.videos = without_repeated(&[], videos);
    }

    /// Resumen de los canales que fallaron.
    pub fn problem(&self, subscriptions: &[Subscription]) -> Option<String> {
        const SHOWN: usize = 3;
        let failed: Vec<&Channel> = subscriptions
            .iter()
            .map(|subscription| &subscription.channel)
            .filter(|channel| self.failed.contains_key(&channel.id))
            .collect();
        let first = self.failed.get(&failed.first()?.id)?.to_string();
        let mut names = failed
            .iter()
            .take(SHOWN)
            .map(|channel| format!("«{}»", channel.name))
            .collect::<Vec<_>>()
            .join(", ");
        if failed.len() > SHOWN {
            names += &format!(" y {} más", failed.len() - SHOWN);
        }
        Some(format!("No se pudo cargar {names}. {first}"))
    }
}

impl Fetched {
    /// Cada vídeo con su fecha aproximada. Sin fecha (un estreno, por ejemplo)
    /// toma la del siguiente del canal, que es algo más antiguo.
    fn dated(&self) -> Vec<(u64, &Video)> {
        let mut published = 0;
        let mut videos: Vec<_> = self
            .videos
            .iter()
            .rev()
            .map(|video| {
                if let Some(age) = video.age() {
                    published = self.at.saturating_sub(age);
                }
                (published, video)
            })
            .collect();
        videos.reverse();
        videos
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(n: u8) -> ChannelId {
        ChannelId::try_from(format!("UC{n:022}")).unwrap()
    }

    fn subscriptions(channels: &[u8]) -> Vec<Subscription> {
        channels
            .iter()
            .map(|n| Subscription {
                channel: Channel {
                    id: channel(*n),
                    name: format!("Canal {n}"),
                },
                at: 0,
                avatar: None,
            })
            .collect()
    }

    /// Vídeos con su título y su antigüedad.
    fn page(videos: &[(&str, Option<&str>)]) -> Page {
        let videos = videos
            .iter()
            .map(|(title, age)| Video {
                id: format!("{title:_<11}").try_into().unwrap(),
                title: (*title).to_owned(),
                channel_id: None,
                channel_name: None,
                channel_avatar: None,
                duration_s: None,
                published_text: age.map(str::to_owned),
                views_text: None,
                thumbnail: None,
            })
            .collect();
        Page {
            videos,
            next: None,
            avatar: None,
        }
    }

    fn titles(news: &News) -> String {
        news.videos().iter().map(|v| v.title.as_str()).collect()
    }

    const NOW: u64 = 1_800_000_000;

    #[test]
    fn mezcla_los_canales_por_fecha() {
        let subs = subscriptions(&[1, 2]);
        let mut news = News::default();
        let one = page(&[
            ("a", Some("2h ago")),
            ("b", Some("3d ago")),
            ("c", Some("3d ago")),
        ]);
        let two = page(&[
            ("d", Some("25 min ago")),
            ("e", None),
            ("f", Some("1d ago")),
            ("a", Some("2d ago")),
        ]);
        news.receive(
            vec![(channel(1), Ok(one)), (channel(2), Ok(two))],
            &subs,
            NOW,
        );
        // `e` no tiene fecha y se queda junto a `f`; `a` no se repite.
        assert_eq!(titles(&news), "daefbc");
        news.merge(&subs[..1]);
        assert_eq!(titles(&news), "abc", "sin la suscripción desaparecen");
    }

    #[test]
    fn un_fallo_conserva_lo_que_ya_se_tenia() {
        let subs = subscriptions(&[1, 2]);
        let mut news = News::default();
        let ok = |title| Ok(page(&[(title, Some("1h ago"))]));
        news.receive(
            vec![(channel(1), ok("a")), (channel(2), Err(Error::Network))],
            &subs,
            NOW,
        );
        assert_eq!(titles(&news), "a");
        assert!(news.problem(&subs).unwrap().contains("Canal 2"));
        assert!(news.stale(&subs, NOW).is_empty(), "no insiste solo");
        news.retry();
        assert_eq!(news.stale(&subs, NOW).len(), 1);

        news.expire();
        assert_eq!(news.stale(&subs, NOW).len(), 2);
        news.receive(
            vec![(channel(1), Err(Error::Timeout)), (channel(2), ok("b"))],
            &subs,
            NOW + 60,
        );
        assert_eq!(titles(&news), "ba", "conserva también su fecha");
    }

    #[test]
    fn vuelve_a_preguntar_a_los_15_minutos() {
        let subs = subscriptions(&[1]);
        let mut news = News::default();
        assert_eq!(news.stale(&subs, NOW).len(), 1);
        news.receive(vec![(channel(1), Ok(page(&[])))], &subs, NOW);
        assert!(news.stale(&subs, NOW + FRESH - 1).is_empty());
        assert_eq!(news.stale(&subs, NOW + FRESH).len(), 1);
    }

    #[test]
    fn resume_muchos_fallos() {
        let subs = subscriptions(&[1, 2, 3, 4, 5]);
        let mut news = News::default();
        let failed = (1..=5).map(|n| (channel(n), Err(Error::Blocked))).collect();
        news.receive(failed, &subs, NOW);
        let problem = news.problem(&subs).unwrap();
        assert!(
            problem
                .starts_with("No se pudo cargar «Canal 1», «Canal 2», «Canal 3» y 2 más. YouTube")
        );
        assert_eq!(news.problem(&[]), None);
    }
}

use std::collections::VecDeque;

use iced::widget::{button, column, container, row, scrollable, slider, space, text, toggler};
use iced::{Center, Element, Fill, Shrink};

use super::icon::{icon, icon_button};
use super::{chip, icon as symbols, one_line, theme, tip};
use crate::app::{Message, Playback, PlaybackState, Screen};
use crate::models::{Config, Video, format_duration};
use crate::services::player::Quality;

/// Velocidades, en tanto por ciento.
const SPEEDS: [u16; 7] = [50, 75, 100, 125, 150, 175, 200];
/// Alto máximo de la lista de subtítulos: algunos vídeos tienen decenas.
const TRACKS_HEIGHT: f32 = 112.0;

/// Lo que se está viendo y sus controles, al pie de la ventana.
pub fn player_bar<'a>(
    playback: &'a Playback,
    screen: Screen,
    config: &Config,
    has_next: bool,
    options: bool,
) -> Element<'a, Message> {
    let status = match &playback.state {
        PlaybackState::Playing(status) => Some(status),
        _ => None,
    };
    let position = playback
        .seeking
        .or(status.map(|status| status.position))
        .unwrap_or(playback.start);
    let duration = status.and_then(|status| status.duration);

    let paused = status.is_some_and(|status| status.paused);
    let main = match &playback.state {
        PlaybackState::Failed(_) => button(icon(symbols::REFRESH, 18.0).center())
            .on_press_with(|| Message::Play(playback.video.clone())),
        _ => button(
            icon(
                if paused {
                    symbols::PLAY
                } else {
                    symbols::PAUSE
                },
                18.0,
            )
            .center(),
        )
        .on_press_maybe(status.is_some().then_some(Message::TogglePause)),
    }
    .style(theme::round)
    .padding(0)
    .width(40)
    .height(40);
    let next = button(icon(symbols::NEXT, 16.0).center())
        .style(|theme, status| theme::icon(theme, status, false))
        .padding(0)
        .width(34)
        .height(34)
        .on_press_maybe(has_next.then_some(Message::PlayNext));

    let time = match (&playback.state, duration) {
        (PlaybackState::Opening, _) => "Abriendo…".to_owned(),
        (PlaybackState::Failed(_), _) => "No se ha podido abrir".to_owned(),
        (PlaybackState::Playing(status), _) if status.buffering => "Cargando…".to_owned(),
        (_, Some(duration)) => {
            let (position, duration) = (format_duration(position), format_duration(duration));
            format!("{position} / {duration}")
        }
        (_, None) => format!("En directo, {}", format_duration(position)),
    };

    let name = one_line(&playback.video.title, 14.0).font(theme::STRONG);
    let name: Element<'_, Message> = if screen == Screen::Watch {
        name.into()
    } else {
        button(name)
            .style(theme::title_link)
            .padding(0)
            .on_press(Message::Show(Screen::Watch))
            .into()
    };
    let info = column![name, text(time).size(12.5).style(theme::muted)].spacing(2);

    let silent = config.muted || config.volume == 0;
    let speaker = if silent {
        symbols::MUTED
    } else {
        symbols::VOLUME
    };
    let volume = if config.muted { 0 } else { config.volume };
    let mut right = row![
        tip(
            icon_button(speaker, 34.0, false, Message::ToggleMute),
            "Silenciar (M)"
        ),
        slider(0..=100, volume, Message::VolumeChosen)
            .style(theme::rail)
            .width(90),
        space().width(6),
    ]
    .spacing(2)
    .align_y(Center);
    if !playback.tracks.is_empty() {
        let on = playback.track.is_some();
        right = right.push(tip(
            icon_button(symbols::SUBTITLES, 34.0, on, Message::ToggleSubtitles),
            "Subtítulos (C)",
        ));
    }
    right = right
        .push(tip(
            icon_button(
                symbols::OPTIONS,
                34.0,
                options,
                Message::ShowOptions(!options),
            ),
            "Calidad, velocidad y subtítulos",
        ))
        .push(tip(
            icon_button(symbols::FULLSCREEN, 34.0, false, Message::ToggleFullscreen),
            "Pantalla completa (F)",
        ))
        .push(tip(
            icon_button(symbols::CLOSE, 34.0, false, Message::ClosePlayer),
            "Cerrar el vídeo",
        ));

    let controls = row![main, next, info.width(Fill), right]
        .spacing(10)
        .align_y(Center);
    // Sin duración (un directo) no hay a dónde saltar.
    let progress: Element<'_, Message> = match duration {
        Some(duration) => slider(0..=duration, position.min(duration), Message::Seeking)
            .on_release(Message::SeekReleased)
            .style(theme::rail)
            .height(14)
            .into(),
        None => space().height(14).into(),
    };
    container(column![progress, controls].spacing(4))
        .style(theme::sidebar)
        .padding(iced::Padding {
            top: 2.0,
            right: 16.0,
            bottom: 10.0,
            left: 16.0,
        })
        .width(Fill)
        .into()
}

/// Calidad, velocidad y subtítulos.
pub fn options<'a>(playback: &'a Playback, config: &Config, speed: u16) -> Element<'a, Message> {
    let line = |name: &'static str, content: Element<'a, Message>| {
        row![text(name).size(14).style(theme::muted).width(90), content].align_y(Center)
    };
    let qualities = Quality::ALL.map(|quality| {
        let chosen = quality == config.quality;
        chip(quality.to_string(), chosen, Message::QualityChosen(quality))
    });
    let speeds = SPEEDS.map(|percent| {
        let name = format!("{}x", f32::from(percent) / 100.0).replace('.', ",");
        chip(name, percent == speed, Message::SpeedChosen(percent))
    });
    let mut content = column![
        line("Calidad", row(qualities).spacing(6).wrap().into()),
        line("Velocidad", row(speeds).spacing(6).wrap().into()),
    ]
    .spacing(12);
    if !playback.tracks.is_empty() {
        let none = chip(
            "Ninguno".to_owned(),
            playback.track.is_none(),
            Message::SubtitlesChosen(None),
        );
        let tracks = playback.tracks.iter().map(|track| {
            let chosen = playback.track == Some(track.id);
            let choose = Message::SubtitlesChosen(Some(track.id));
            chip(track.name.clone(), chosen, choose)
        });
        let tracks = row(std::iter::once(none).chain(tracks)).spacing(6).wrap();
        let tracks = scrollable(tracks)
            .style(theme::scroll)
            .width(Fill)
            .height(Shrink);
        let tracks = container(tracks).max_height(TRACKS_HEIGHT);
        content = content.push(line("Subtítulos", tracks.into()));
    }
    container(content)
        .style(theme::panel)
        .padding(16)
        .width(Fill)
        .into()
}

/// La cola que quedó de otra vez, sin ningún vídeo abierto.
pub fn queue_bar(queue: &VecDeque<Video>) -> Element<'_, Message> {
    let next = queue.front().map_or("", |video| video.title.as_str());
    let waiting = match queue.len() {
        1 => "Un vídeo en la cola".to_owned(),
        total => format!("{total} vídeos en la cola"),
    };
    let info = column![
        one_line(next, 14.0).font(theme::STRONG),
        text(waiting).size(12.5).style(theme::muted)
    ];
    let content = row![
        info.spacing(2).width(Fill),
        button(text("Vaciar la cola").size(14))
            .style(theme::soft)
            .padding([8, 16])
            .on_press(Message::ClearQueue),
        button(text("Reproducir").size(14))
            .style(theme::primary)
            .padding([8, 16])
            .on_press(Message::PlayNext),
    ];
    container(content.spacing(10).align_y(Center))
        .style(theme::sidebar)
        .padding([12, 16])
        .width(Fill)
        .into()
}

/// Interruptor de la reproducción seguida.
pub fn autoplay<'a>(on: bool) -> Element<'a, Message> {
    toggler(on)
        .label("Seguir solo")
        .text_size(13)
        .size(18)
        .spacing(8)
        .style(theme::switch)
        .on_toggle(Message::ToggleAutoplay)
        .into()
}

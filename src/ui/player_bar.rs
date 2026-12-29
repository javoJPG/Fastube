use std::collections::VecDeque;

use iced::widget::{button, column, pick_list, row, scrollable, slider, space, text};
use iced::{Center, Element, Fill, Shrink};

use super::theme;
use crate::app::{Message, Playback, PlaybackState};
use crate::models::{Video, format_duration};
use crate::services::player::{Quality, Status};

/// Alto máximo de la lista de la cola.
const QUEUE_HEIGHT: f32 = 180.0;

/// Lo que se está viendo, sus controles y la cola.
pub fn player_bar<'a>(
    playback: Option<&'a Playback>,
    queue: &'a VecDeque<Video>,
    show_queue: bool,
    quality: Quality,
) -> Element<'a, Message> {
    let info = match playback {
        Some(playback) => column![one_line(&playback.video.title), state(playback)],
        None => column![text("Hay vídeos en la cola.")],
    };
    let mut controls = row![info.spacing(4).width(Fill)]
        .spacing(10)
        .align_y(Center);
    match playback.map(|playback| (&playback.state, &playback.video)) {
        Some((PlaybackState::Playing(status), _)) => {
            let label = if status.paused { "Seguir" } else { "Pausar" };
            controls = controls.push(button(label).on_press(Message::TogglePause));
        }
        Some((PlaybackState::Failed(_), video)) => {
            controls =
                controls.push(button("Reintentar").on_press_with(|| Message::Play(video.clone())));
        }
        Some((PlaybackState::Opening, _)) => {}
        None => controls = controls.push(button("Reproducir").on_press(Message::PlayNext)),
    }
    if playback.is_some() {
        let next = (!queue.is_empty()).then_some(Message::PlayNext);
        controls = controls.push(button("Siguiente").style(theme::plain).on_press_maybe(next));
    }
    controls = controls
        .push(pick_list(
            Quality::ALL,
            Some(quality),
            Message::QualityChosen,
        ))
        .push(
            button(text(format!("Cola ({})", queue.len())))
                .style(move |theme, status| theme::nav(theme, status, show_queue))
                .on_press(Message::ShowQueue(!show_queue)),
        );

    if show_queue {
        column![queue_list(queue), controls].spacing(10).into()
    } else {
        controls.into()
    }
}

/// El alto de una línea oculta lo que sobre de un título largo.
fn one_line(content: &str) -> Element<'_, Message> {
    text(content)
        .line_height(1.3)
        .height(20)
        .wrapping(text::Wrapping::WordOrGlyph)
        .into()
}

fn state(playback: &Playback) -> Element<'_, Message> {
    match &playback.state {
        PlaybackState::Opening => text("Abriendo vídeo… Puede tardar unos segundos.")
            .size(13)
            .into(),
        PlaybackState::Failed(error) => text(error.to_string()).size(13).style(text::danger).into(),
        PlaybackState::Playing(status) => progress(status, playback.seeking),
    }
}

fn progress(status: &Status, seeking: Option<u32>) -> Element<'_, Message> {
    let position = seeking.unwrap_or(status.position);
    let label = if status.paused {
        "En pausa"
    } else if status.buffering {
        "Cargando…"
    } else {
        "Reproduciendo"
    };
    let label = text(label).size(13).style(theme::muted);
    // Sin duración (un directo) no hay a dónde saltar.
    let Some(duration) = status.duration else {
        return row![label, text(format_duration(position)).size(13)]
            .spacing(10)
            .into();
    };
    row![
        label,
        slider(0..=duration, position.min(duration), Message::Seeking)
            .on_release(Message::SeekReleased),
        text(format!(
            "{} / {}",
            format_duration(position),
            format_duration(duration)
        ))
        .size(13),
    ]
    .spacing(10)
    .align_y(Center)
    .into()
}

fn queue_list(queue: &VecDeque<Video>) -> Element<'_, Message> {
    let header = row![
        text("A continuación").size(13).style(theme::muted),
        space().width(Fill),
        button(text("Vaciar").size(13))
            .style(theme::plain)
            .on_press_maybe((!queue.is_empty()).then_some(Message::ClearQueue)),
    ]
    .align_y(Center);
    if queue.is_empty() {
        let hint = text("Añade vídeos con el botón + de cada tarjeta.").size(14);
        return column![header, hint].spacing(4).into();
    }
    let videos = queue.iter().map(|video| {
        row![
            one_line(&video.title),
            space().width(Fill),
            button(text("✕").size(14))
                .style(|theme, status| theme::icon(theme, status, false))
                .padding([2, 8])
                .on_press_with(|| Message::ToggleQueued(video.clone())),
        ]
        .spacing(8)
        .align_y(Center)
        .into()
    });
    let list = scrollable(column(videos).spacing(2).width(Fill)).spacing(8);
    column![
        header,
        iced::widget::container(list)
            .max_height(QUEUE_HEIGHT)
            .height(Shrink)
    ]
    .spacing(4)
    .into()
}

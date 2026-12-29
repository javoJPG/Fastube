use iced::widget::image::{FilterMethod, Handle};
use iced::widget::{button, column, container, image, sensor, space, stack, text};
use iced::{ContentFit, Element, Fill, Pixels};

use super::theme;
use crate::app::Message;
use crate::models::{Video, format_duration};

pub const GAP: f32 = 8.0;
const MIN_WIDTH: f32 = 260.0;
const PADDING: f32 = 8.0;
const TITLE_SIZE: f32 = 15.0;
const LINE: f32 = 1.3;
/// Dos líneas de título, canal, detalles y los huecos entre ellos.
const TEXT_HEIGHT: f32 = 2.0 * TITLE_SIZE * LINE + 2.0 * SMALL_SIZE * LINE + 14.0;
const SMALL_SIZE: f32 = 12.5;
/// Distancia a la que se empieza a cargar una tarjeta antes de que se vea.
const ANTICIPATE: Pixels = Pixels(300.0);

/// Columnas que caben en `width`, y ancho y alto de cada tarjeta.
pub fn layout(width: f32) -> (usize, f32, f32) {
    let columns = ((width + GAP) / (MIN_WIDTH + GAP)).floor().max(1.0);
    let card = ((width + GAP) / columns - GAP).max(1.0);
    (
        columns as usize,
        card,
        thumbnail_height(card) + TEXT_HEIGHT + 2.0 * PADDING,
    )
}

fn thumbnail_height(card: f32) -> f32 {
    (card - 2.0 * PADDING).max(0.0) * 9.0 / 16.0
}

pub fn video_card<'a>(
    video: &'a Video,
    thumbnail: Option<&Handle>,
    width: f32,
    moving: bool,
) -> Element<'a, Message> {
    let picture: Element<'_, Message> = match thumbnail {
        Some(handle) => image(handle)
            .width(Fill)
            .height(Fill)
            .content_fit(ContentFit::Fill)
            // El escalado suave cuesta la mitad del fotograma y en movimiento no
            // se aprecia.
            .filter_method(if moving {
                FilterMethod::Nearest
            } else {
                FilterMethod::Linear
            })
            .into(),
        None => container(space())
            .width(Fill)
            .height(Fill)
            .style(theme::placeholder)
            .into(),
    };
    let mut picture = stack![picture];
    if let Some(duration) = video.duration_s {
        let badge = container(text(format_duration(duration)).size(12))
            .padding([2, 5])
            .style(theme::badge);
        picture = picture.push(
            container(badge)
                .padding(6)
                .align_right(Fill)
                .align_bottom(Fill),
        );
    }

    // El alto fijo oculta las líneas que sobran. No se usa `clip`: con
    // `tiny-skia`, cada recorte es una capa y se nota al desplazarse.
    let line = |content: String, size: f32, lines: f32| {
        text(content)
            .size(size)
            .line_height(LINE)
            .height(lines * size * LINE - 1.0)
    };
    let channel = video.channel_name.clone().unwrap_or_default();
    let info = column![
        line(video.title.clone(), TITLE_SIZE, 2.0),
        line(channel, SMALL_SIZE, 1.0).style(theme::muted),
        line(video.details(), SMALL_SIZE, 1.0).style(theme::muted),
    ]
    .spacing(3);

    let card = button(column![container(picture).height(thumbnail_height(width)), info].spacing(8))
        .style(theme::plain)
        .padding(PADDING)
        .width(Fill)
        .height(Fill)
        .on_press_with(|| Message::Play(video.clone()));

    // Solo se cargan las miniaturas de las tarjetas a la vista.
    sensor(card)
        .key_ref(&video.id)
        .anticipate(ANTICIPATE)
        .on_show(|_| Message::CardShown(video.id.clone()))
        .on_hide(Message::CardHidden(video.id.clone()))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn las_tarjetas_llenan_el_ancho() {
        for (width, expected) in [(100.0, 1), (259.0, 1), (528.0, 2), (1068.0, 4), (1900.0, 7)] {
            let (columns, card, _) = layout(width);
            assert_eq!(columns, expected, "{width}");
            let total = card * columns as f32 + GAP * (columns - 1) as f32;
            assert!((total - width).abs() < 0.1, "{width}: {total}");
        }
    }
}

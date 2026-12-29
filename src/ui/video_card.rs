use iced::widget::image::{FilterMethod, Handle};
use iced::widget::text::IntoFragment;
use iced::widget::{Text, button, column, container, image, row, sensor, space, stack, text};
use iced::{Center, ContentFit, Element, Fill, FillPortion, Pixels};

use super::icon::{self, icon_button};
use super::{face, theme, tip};
use crate::app::{Message, Playlist};
use crate::models::{Video, format_duration};

pub const GAP: f32 = 8.0;
pub const PADDING: f32 = 8.0;
const TITLE_SIZE: f32 = 15.0;
const LINE: f32 = 1.3;
/// Lado de la foto del canal.
const FACE: f32 = 20.0;
/// Dos líneas de título, canal, detalles y los huecos entre ellos.
const TEXT_HEIGHT: f32 = 2.0 * TITLE_SIZE * LINE + FACE + SMALL_SIZE * LINE + 14.0;
/// Lo que asoma la hoja de detrás en las listas.
const SHEET: f32 = 5.0;
/// Caben tres junto al texto.
const ICON: f32 = 25.0;
const SMALL_SIZE: f32 = 12.5;
/// Distancia a la que se empieza a cargar una tarjeta antes de que se vea.
const ANTICIPATE: Pixels = Pixels(300.0);

/// Columnas de al menos `min` que caben en `width`, y ancho y alto de cada tarjeta.
pub fn layout(width: f32, min: f32) -> (usize, f32, f32) {
    let columns = ((width + GAP) / (min + GAP)).floor().max(1.0);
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

pub struct Card<'a> {
    pub video: &'a Video,
    pub thumbnail: Option<&'a Handle>,
    /// La foto de su canal.
    pub face: Option<&'a Handle>,
    /// Última línea: vistas y fecha, o cuándo se vio.
    pub details: String,
    pub favorite: bool,
    pub queued: bool,
    /// Es el que se está viendo.
    pub playing: bool,
    /// Parte ya vista, entre 0 y 1.
    pub progress: Option<f32>,
    /// Muestra el botón que quita el vídeo del historial.
    pub removable: bool,
    /// La lista se está desplazando.
    pub moving: bool,
}

pub fn video_card(card: Card<'_>, width: f32) -> Element<'_, Message> {
    let Card {
        video,
        thumbnail,
        face: channel_face,
        details,
        favorite,
        queued,
        playing,
        progress,
        removable,
        moving,
    } = card;
    let picture = cover(thumbnail, moving);
    let mut foot = column![].spacing(5).width(Fill);
    if let Some(duration) = video.duration_s {
        let badge = container(text(format_duration(duration)).size(12))
            .padding([2, 5])
            .style(theme::badge);
        foot = foot.push(container(badge).align_right(Fill));
    }
    if let Some(progress) = progress {
        let seen = (progress * 100.0).clamp(2.0, 100.0) as u16;
        let part = |part, style: fn(&_) -> _| {
            container(space())
                .style(style)
                .width(FillPortion(part))
                .height(4)
        };
        foot = foot.push(row![
            part(seen, theme::watched),
            (seen < 100).then(|| part(100 - seen, theme::watched_rail))
        ]);
    }
    let picture = stack![
        picture,
        container(foot).padding(6).height(Fill).align_bottom(Fill)
    ];

    let name = video.channel_name.as_deref().unwrap_or_default();
    let written = line(name);
    let channel: Element<'_, Message> = match video.channel() {
        Some(channel) => button(
            row![face(name, channel_face, FACE), written]
                .spacing(7)
                .align_y(Center),
        )
        .style(theme::link)
        .padding(0)
        .on_press(Message::OpenChannel(channel))
        .into(),
        None => container(written.style(theme::muted)).center_y(FACE).into(),
    };
    let title = text(&video.title)
        .size(TITLE_SIZE)
        .line_height(LINE)
        .font(theme::STRONG);
    let info = column![
        container(if playing {
            title.style(theme::accent)
        } else {
            title
        })
        .max_height(2.0 * TITLE_SIZE * LINE - 1.0),
        channel,
        line(details).style(theme::muted),
    ]
    .spacing(3)
    .width(Fill);

    let star = icon_button(
        if favorite { icon::STAR_ON } else { icon::STAR },
        ICON,
        favorite,
        Message::ToggleFavorite(video.clone()),
    );
    let queue = icon_button(
        if queued { icon::DONE } else { icon::ADD },
        ICON,
        queued,
        Message::ToggleQueued(video.clone()),
    );
    let mut actions = column![
        tip(
            star,
            if favorite {
                "Quitar de favoritos"
            } else {
                "Guardar en favoritos"
            }
        ),
        tip(
            queue,
            if queued {
                "Quitar de la cola"
            } else {
                "Añadir a la cola"
            }
        )
    ]
    .spacing(1);
    if removable {
        let remove = Message::RemoveFromHistory(video.id.clone());
        actions = actions.push(tip(
            icon_button(icon::CLOSE, ICON, false, remove),
            "Quitar del historial",
        ));
    }

    let card = button(
        column![
            container(picture).height(thumbnail_height(width)),
            row![info, actions].spacing(6)
        ]
        .spacing(8),
    )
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

fn cover(picture: Option<&Handle>, moving: bool) -> Element<'_, Message> {
    match picture {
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
    }
}

/// Una línea de texto pequeño. El alto fijo oculta lo que sobra: con
/// `tiny-skia`, un `clip` por tarjeta es una capa más y se nota al desplazarse.
fn line<'a>(content: impl IntoFragment<'a>) -> Text<'a> {
    text(content)
        .size(SMALL_SIZE)
        .line_height(LINE)
        .height(SMALL_SIZE * LINE - 1.0)
}

/// La tarjeta de una lista, del tamaño de las de los vídeos.
pub fn list_card<'a>(
    list: &'a Playlist,
    picture: Option<&'a Handle>,
    moving: bool,
    width: f32,
) -> Element<'a, Message> {
    let badge = row![
        icon::icon(icon::LISTS, 12.0),
        text(if list.is_mix() { "Mix" } else { "Lista" }).size(12)
    ]
    .spacing(5)
    .align_y(Center);
    let badge = container(badge).padding([2, 6]).style(theme::badge);
    let picture = stack![
        cover(picture, moving),
        container(badge)
            .padding(6)
            .align_right(Fill)
            .align_bottom(Fill)
    ];
    let sheet = container(space())
        .style(theme::sheet)
        .width(Fill)
        .height(2.0 * SHEET);
    let picture = stack![
        // La primera capa da el tamaño a las demás.
        container(sheet).padding([0.0, 10.0]).height(Fill),
        container(picture).padding(iced::Padding {
            top: SHEET,
            ..iced::Padding::ZERO
        })
    ];
    let title = text(&list.title)
        .size(TITLE_SIZE)
        .line_height(LINE)
        .font(theme::STRONG);
    let info = column![
        container(title).max_height(2.0 * TITLE_SIZE * LINE - 1.0),
        text(&list.details)
            .size(SMALL_SIZE)
            .line_height(LINE)
            .height(2.0 * SMALL_SIZE * LINE - 1.0)
            .style(theme::muted),
    ]
    .spacing(3);
    let card = button(
        column![
            container(picture).height(thumbnail_height(width)),
            info.width(Fill)
        ]
        .spacing(8),
    )
    .style(theme::plain)
    .padding(PADDING)
    .width(Fill)
    .height(Fill)
    .on_press_with(|| Message::OpenList(list.clone()));
    let Some(video) = &list.cover else {
        return card.into();
    };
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
            let (columns, card, _) = layout(width, 260.0);
            assert_eq!(columns, expected, "{width}");
            let total = card * columns as f32 + GAP * (columns - 1) as f32;
            assert!((total - width).abs() < 0.1, "{width}: {total}");
        }
    }
}

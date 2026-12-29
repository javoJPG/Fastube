//! El vídeo en grande, con sus datos y lo que viene después.

use iced::widget::image::Handle;
use iced::widget::{
    button, center, column, container, image, mouse_area, responsive, row, scrollable, sensor,
    space, stack, text,
};
use iced::{Center, ContentFit, Element, Fill, Size, mouse};

use super::icon::{icon, icon_button};
use super::player_bar::autoplay;
use super::{face, icon as symbols, one_line, theme};
use crate::app::{Message, Playback, PlaybackState};
use crate::models::{Video, format_duration};
use crate::ui::surface::surface;
use crate::ui::video_grid::{LIST, scrolled};

/// A partir de este ancho, la lista va a la derecha del vídeo.
const WIDE: f32 = 900.0;
const SIDE: f32 = 330.0;
/// Título, canal y botones.
const INFO: f32 = 134.0;
const FACE: f32 = 38.0;
/// Lo que ocupan los cuatro botones.
const ACTIONS: f32 = 510.0;
const MARGIN: f32 = 20.0;
const ROW_IMAGE: (f32, f32) = (128.0, 72.0);

pub struct Watch<'a> {
    pub playback: &'a Playback,
    /// Se dibuja dentro de Fastube, y su [`surface`] lleva este número.
    pub video: Option<u64>,
    pub picture: Option<&'a Handle>,
    /// La foto de su canal.
    pub face: Option<&'a Handle>,
    pub favorite: bool,
    /// `None` si el canal no se conoce.
    pub subscribed: Option<bool>,
    pub queue: Vec<Row<'a>>,
    pub related: Vec<Row<'a>>,
    pub autoplay: bool,
}

#[derive(Clone, Copy)]
pub struct Row<'a> {
    pub video: &'a Video,
    pub picture: Option<&'a Handle>,
}

pub fn watch(watch: Watch<'_>) -> Element<'_, Message> {
    let content = responsive(move |size| {
        let gap = MARGIN;
        if size.width >= WIDE {
            let side = SIDE.min(size.width * 0.34);
            let area = Size::new(size.width - side - gap, size.height);
            row![
                container(player(&watch, area)).width(Fill),
                container(list(&watch)).width(side)
            ]
            .spacing(gap)
            .into()
        } else {
            let area = Size::new(size.width, INFO + size.height * 0.5);
            column![player(&watch, area), list(&watch)]
                .spacing(gap)
                .into()
        }
    });
    container(content)
        .padding(iced::Padding {
            top: 4.0,
            right: MARGIN,
            bottom: 0.0,
            left: MARGIN,
        })
        .width(Fill)
        .height(Fill)
        .into()
}

fn player<'a>(watch: &Watch<'a>, area: Size) -> Element<'a, Message> {
    let height = (area.width * 9.0 / 16.0).min(area.height - INFO).max(90.0);
    let width = height * 16.0 / 9.0;
    let video = container(picture(watch.playback, watch.video, watch.picture))
        .style(theme::screen)
        .width(width)
        .height(height);
    column![
        container(video).center_x(Fill),
        container(info(watch, area.width < ACTIONS))
            .max_width(width.max(ACTIONS))
            .height(INFO - 14.0)
    ]
    .spacing(14)
    .align_x(Center)
    .into()
}

/// El vídeo o, mientras no se ve, su miniatura con lo que pasa.
pub fn picture<'a>(
    playback: &'a Playback,
    video: Option<u64>,
    picture: Option<&'a Handle>,
) -> Element<'a, Message> {
    if let Some(epoch) = video {
        // `mpv` desactiva su ventana, así que el ratón es para Fastube.
        return mouse_area(surface(epoch))
            .on_press(Message::VideoPressed)
            .interaction(mouse::Interaction::Pointer)
            .into();
    }
    let state: Element<'_, Message> = match &playback.state {
        PlaybackState::Opening => text("Abriendo vídeo…").into(),
        PlaybackState::Playing(_) => text("Se ve en la ventana de mpv.").into(),
        PlaybackState::Failed(error) => column![
            text(error.to_string()).center(),
            button("Reintentar")
                .style(theme::primary)
                .padding([8, 18])
                .on_press_with(|| Message::Play(playback.video.clone())),
        ]
        .spacing(14)
        .align_x(Center)
        .into(),
    };
    let state = center(state).padding(16);
    match picture {
        Some(handle) => stack![
            image(handle)
                .width(Fill)
                .height(Fill)
                .content_fit(ContentFit::Cover)
                .opacity(0.3_f32),
            state
        ]
        .into(),
        None => state.into(),
    }
}

/// `compact` es que no cabe todo el texto de los botones.
fn info<'a>(watch: &Watch<'a>, compact: bool) -> Element<'a, Message> {
    let video = &watch.playback.video;
    let title = one_line(&video.title, 21.0).font(theme::TITLE);
    let details = text(video.details()).size(14).style(theme::muted);
    let channel: Element<'_, Message> = match video.channel() {
        Some(channel) => button(text(channel.name.clone()).size(15).font(theme::STRONG))
            .style(theme::title_link)
            .padding(0)
            .on_press(Message::OpenChannel(channel))
            .into(),
        None => text(video.channel_name.clone().unwrap_or_default())
            .size(15)
            .into(),
    };
    let action = |symbol, name: &'static str, message| {
        button(
            row![
                icon(symbol, 14.0),
                (!name.is_empty()).then(|| text(name).size(14).wrapping(text::Wrapping::None))
            ]
            .spacing(8)
            .align_y(Center),
        )
        .style(theme::soft)
        .padding([8, 14])
        .on_press(message)
    };
    let mut actions = row![].spacing(8);
    if let (Some(subscribed), Some(channel)) = (watch.subscribed, video.channel()) {
        let message = Message::ToggleSubscription(channel);
        actions = actions.push(if subscribed {
            action(symbols::DONE, "Suscrito", message)
        } else {
            action(symbols::ADD, "Suscribirse", message)
        });
    }
    let favorite = Message::ToggleFavorite(video.clone());
    actions = actions
        .push(if watch.favorite {
            action(symbols::STAR_ON, "En favoritos", favorite)
        } else {
            action(symbols::STAR, "Guardar", favorite)
        })
        .push(action(
            symbols::LINK,
            if compact { "" } else { "Copiar enlace" },
            Message::CopyLink(video.id.clone()),
        ))
        .push(action(
            symbols::BROWSER,
            "YouTube",
            Message::OpenInBrowser(video.id.clone()),
        ));
    column![
        title,
        row![
            face(
                video.channel_name.as_deref().unwrap_or_default(),
                watch.face,
                FACE
            ),
            column![channel, details]
        ]
        .spacing(12)
        .align_y(Center),
        actions
    ]
    .spacing(9)
    .width(Fill)
    .into()
}

fn list<'a>(watch: &Watch<'a>) -> Element<'a, Message> {
    let title = |name| text(name).font(theme::TITLE).size(18);
    let mut content = column![].spacing(2);
    if !watch.queue.is_empty() {
        let clear = button(text("Vaciar").size(13))
            .style(theme::link)
            .on_press(Message::ClearQueue);
        content = content.push(
            row![title("En la cola"), space().width(Fill), clear]
                .align_y(Center)
                .height(32),
        );
        content = content.extend(watch.queue.iter().map(|row| line(*row, true)));
        content = content.push(space().height(14));
    }
    content = content.push(
        row![
            title("A continuación"),
            space().width(Fill),
            autoplay(watch.autoplay)
        ]
        .align_y(Center)
        .height(32),
    );
    if watch.related.is_empty() {
        content = content.push(
            text("Añade vídeos a la cola con el botón + de cada tarjeta.")
                .size(14)
                .style(theme::muted),
        );
    }
    content = content.extend(watch.related.iter().map(|row| line(*row, false)));
    scrollable(container(content).padding(iced::Padding {
        bottom: 12.0,
        ..iced::Padding::ZERO
    }))
    .spacing(8)
    .id(LIST)
    .on_scroll(scrolled)
    .style(theme::scroll)
    .height(Fill)
    .into()
}

fn line(row: Row<'_>, queued: bool) -> Element<'_, Message> {
    let Row { video, picture } = row;
    let picture: Element<'_, Message> = match picture {
        Some(handle) => image(handle)
            .width(Fill)
            .height(Fill)
            .content_fit(ContentFit::Fill)
            .into(),
        None => container(space())
            .style(theme::placeholder)
            .width(Fill)
            .height(Fill)
            .into(),
    };
    let mut layers = stack![picture];
    if let Some(duration) = video.duration_s {
        let badge = container(text(format_duration(duration)).size(11))
            .padding([1, 4])
            .style(theme::badge);
        layers = layers.push(
            container(badge)
                .padding(4)
                .align_right(Fill)
                .align_bottom(Fill),
        );
    }
    let info = column![
        // Dos líneas como mucho.
        container(text(&video.title).size(13.5).line_height(1.3)).max_height(34),
        one_line(video.channel_name.as_deref().unwrap_or_default(), 12.0).style(theme::muted),
    ]
    .spacing(4)
    .width(Fill);
    let queue = icon_button(
        if queued { symbols::CLOSE } else { symbols::ADD },
        26.0,
        false,
        Message::ToggleQueued(video.clone()),
    );
    let content = iced::widget::row![
        container(layers).width(ROW_IMAGE.0).height(ROW_IMAGE.1),
        info,
        queue
    ]
    .spacing(10);
    let line = button(content)
        .style(theme::plain)
        .padding(6)
        .width(Fill)
        .on_press_with(|| Message::Play(video.clone()));
    sensor(line)
        .key_ref(&video.id)
        .on_show(|_| Message::CardShown(video.id.clone()))
        .on_hide(Message::CardHidden(video.id.clone()))
        .into()
}

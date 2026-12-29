use iced::widget::image::Handle;
use iced::widget::{Text, button, column, container, row, scrollable, sensor, space, text};
use iced::{Center, Element, Fill};

use super::{face, icon, one_line, theme};
use crate::app::{Message, Screen};
use crate::models::{Channel, ChannelId, Subscription};

pub const WIDTH: f32 = 232.0;
const PADDING: f32 = 12.0;
/// Lado de la foto de un canal, y hueco de los iconos.
const FACE: f32 = 26.0;

/// `screen` es el vídeo en pequeño, si se está viendo otra cosa.
pub fn sidebar<'a>(
    current: Screen,
    subscriptions: &'a [Subscription],
    picture: impl Fn(&ChannelId) -> Option<&'a Handle>,
    open: Option<&'a Channel>,
    screen: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let brand = row![
        icon::icon(icon::PLAY, 18.0).style(theme::accent),
        text("Fastube").font(theme::TITLE).size(23),
    ]
    .spacing(10)
    .align_y(Center);
    let go = |symbol: char, screen: Screen| {
        entry(
            icon::icon(symbol, 17.0).into(),
            one_line(screen.name(), 15.0),
            screen == current,
            Message::Show(screen),
        )
    };
    let mut content = column![
        go(icon::HOME, Screen::Home),
        go(icon::NEWS, Screen::News),
        go(icon::STAR, Screen::Favorites),
        go(icon::HISTORY, Screen::History),
        go(icon::LISTS, Screen::Playlists),
    ]
    .spacing(2);
    if !subscriptions.is_empty() {
        let channels = subscriptions.iter().map(|Subscription { channel, .. }| {
            let entry = entry(
                face(&channel.name, picture(&channel.id), FACE),
                one_line(&channel.name, 14.0),
                open.is_some_and(|open| open.id == channel.id),
                Message::OpenChannel(channel.clone()),
            );
            // Solo se cargan las fotos de los que están a la vista.
            sensor(entry)
                .key_ref(&channel.id)
                .on_show(|_| Message::FaceShown(channel.id.clone()))
                .into()
        });
        let title = text("Suscripciones").size(13).style(theme::muted);
        content = content
            .push(container(title).padding(iced::Padding {
                top: 16.0,
                right: 12.0,
                bottom: 6.0,
                left: 12.0,
            }))
            .extend(channels);
    }
    let mut content = column![
        container(brand).padding(iced::Padding {
            top: 10.0,
            right: 12.0,
            bottom: 14.0,
            left: 12.0,
        }),
        scrollable(content)
            .style(theme::scroll)
            .width(Fill)
            .height(Fill)
            .spacing(4),
        space().height(8),
    ];
    content = content
        .push(go(icon::STYLES, Screen::Styles))
        .push(space().height(2))
        .push(go(icon::SETTINGS, Screen::Settings));
    if let Some(screen) = screen {
        let height = (WIDTH - 2.0 * PADDING) * 9.0 / 16.0;
        content = content.push(space().height(8)).push(
            container(screen)
                .style(theme::screen)
                .width(Fill)
                .height(height),
        );
    }
    container(content)
        .style(theme::sidebar)
        .padding(PADDING)
        .width(WIDTH)
        .height(Fill)
        .into()
}

fn entry<'a>(
    symbol: Element<'a, Message>,
    name: Text<'a>,
    active: bool,
    message: Message,
) -> Element<'a, Message> {
    let symbol = container(symbol).center_x(FACE);
    button(row![symbol, name].spacing(12).align_y(Center))
        .style(move |theme, status| theme::nav(theme, status, active))
        .padding([8, 10])
        .width(Fill)
        .on_press(message)
        .into()
}

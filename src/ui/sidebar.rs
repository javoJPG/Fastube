use iced::widget::{button, column, container, scrollable, text};
use iced::{Element, Fill};

use super::theme;
use crate::app::{Message, Screen};
use crate::models::{Channel, Subscription};

const WIDTH: f32 = 168.0;

pub fn sidebar<'a>(
    current: Screen,
    subscriptions: &'a [Subscription],
    open: Option<&'a Channel>,
) -> Element<'a, Message> {
    let entry = |name: &'a str, active: bool, message: Message| {
        // El alto de una línea oculta lo que sobre de un nombre largo.
        let name = text(name)
            .size(15)
            .line_height(1.3)
            .height(19)
            .wrapping(text::Wrapping::WordOrGlyph);
        button(name)
            .style(move |theme, status| theme::nav(theme, status, active))
            .padding([9, 12])
            .width(Fill)
            .on_press(message)
    };
    let screen = |screen: Screen| entry(screen.name(), screen == current, Message::Show(screen));

    let mut content = column![
        container(text("Fastube").size(20)).padding([6, 12]),
        screen(Screen::Search),
        screen(Screen::News),
        screen(Screen::Favorites),
        screen(Screen::History),
        screen(Screen::Settings),
    ]
    .spacing(4);
    if !subscriptions.is_empty() {
        let channels = subscriptions.iter().map(|Subscription { channel, .. }| {
            let active = open.is_some_and(|open| open.id == channel.id);
            entry(&channel.name, active, Message::OpenChannel(channel.clone())).into()
        });
        content = content
            .push(
                container(text("Suscripciones").size(13).style(theme::muted)).padding(
                    iced::Padding {
                        top: 14.0,
                        right: 12.0,
                        bottom: 4.0,
                        left: 12.0,
                    },
                ),
            )
            .push(scrollable(column(channels).spacing(2)).height(Fill));
    }
    container(content)
        .style(theme::sidebar)
        .padding([16, 10])
        .width(WIDTH)
        .height(Fill)
        .into()
}

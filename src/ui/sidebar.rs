use iced::widget::{button, column, container, text};
use iced::{Element, Fill};

use super::theme;
use crate::app::{Message, Screen};

const WIDTH: f32 = 168.0;

pub fn sidebar<'a>(current: Screen) -> Element<'a, Message> {
    let entry = |screen: Screen| {
        button(text(screen.name()).size(15))
            .style(move |theme, status| theme::nav(theme, status, screen == current))
            .padding([9, 12])
            .width(Fill)
            .on_press(Message::Show(screen))
    };
    container(
        column![
            container(text("Fastube").size(20)).padding([6, 12]),
            entry(Screen::Search),
            entry(Screen::Favorites),
            entry(Screen::History),
        ]
        .spacing(4),
    )
    .style(theme::sidebar)
    .padding([16, 10])
    .width(WIDTH)
    .height(Fill)
    .into()
}

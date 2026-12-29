pub mod icon;
pub mod player_bar;
pub mod settings;
pub mod sidebar;
pub mod styles;
pub mod suggestions;
pub mod surface;
pub mod theme;
pub mod video_card;
pub mod video_grid;
pub mod watch;

use iced::Element;
use iced::widget::image::Handle;
use iced::widget::{Text, button, container, image, text, tooltip};

use crate::app::Message;

/// Lo que ocupa la barra de desplazamiento y su margen.
pub const SCROLLBAR: f32 = 18.0;

/// El alto de una línea oculta lo que sobre de un texto largo.
pub fn one_line(content: &str, size: f32) -> Text<'_> {
    text(content)
        .size(size)
        .line_height(1.3)
        .height(size * 1.3 - 0.5)
        .wrapping(text::Wrapping::WordOrGlyph)
}

/// La foto de un canal o, si no se tiene, su inicial.
pub fn face<'a>(name: &str, picture: Option<&'a Handle>, side: f32) -> Element<'a, Message> {
    match picture {
        Some(picture) => image(picture).width(side).height(side).into(),
        None => {
            let first = name.chars().next().unwrap_or('?').to_uppercase();
            container(text(first.to_string()).size(side * 0.5))
                .center(side)
                .style(theme::initial)
                .into()
        }
    }
}

/// Una opción entre varias.
pub fn chip<'a>(name: String, chosen: bool, message: Message) -> Element<'a, Message> {
    button(text(name).size(14))
        .style(move |theme, status| theme::choice(theme, status, chosen))
        .padding([7, 14])
        .on_press(message)
        .into()
}

/// Dice para qué sirve un botón que solo tiene un icono.
pub fn tip<'a>(content: impl Into<Element<'a, Message>>, help: &'a str) -> Element<'a, Message> {
    let help = container(text(help).size(13))
        .style(theme::floating)
        .padding([6, 10]);
    tooltip(content, help, tooltip::Position::Top)
        .gap(6)
        .delay(std::time::Duration::from_millis(500))
        .into()
}

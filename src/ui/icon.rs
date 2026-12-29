//! Iconos de la letra «Segoe Fluent Icons», que trae Windows 11.

use iced::widget::{Button, Text, button, text};

use super::theme;
use crate::app::Message;

pub const HOME: char = '\u{e80f}';
pub const NEWS: char = '\u{e7f4}';
pub const STAR: char = '\u{e734}';
pub const STAR_ON: char = '\u{e735}';
pub const HISTORY: char = '\u{e81c}';
pub const LISTS: char = '\u{e90b}';
pub const STYLES: char = '\u{e790}';
pub const SETTINGS: char = '\u{e713}';
pub const SEARCH: char = '\u{e721}';
pub const BACK: char = '\u{e72b}';
pub const ADD: char = '\u{e710}';
pub const DONE: char = '\u{e73e}';
pub const CLOSE: char = '\u{e711}';
pub const PLAY: char = '\u{f5b0}';
pub const PAUSE: char = '\u{f8ae}';
pub const NEXT: char = '\u{f8ad}';
pub const VOLUME: char = '\u{e767}';
pub const MUTED: char = '\u{e74f}';
pub const FULLSCREEN: char = '\u{e740}';
pub const OPTIONS: char = '\u{e9e9}';
pub const SUBTITLES: char = '\u{e7f0}';
pub const LINK: char = '\u{e71b}';
pub const BROWSER: char = '\u{e8a7}';
pub const REFRESH: char = '\u{e72c}';

pub fn icon<'a>(symbol: char, size: f32) -> Text<'a> {
    text(symbol).font(theme::ICONS).size(size).line_height(1.0)
}

/// Botón cuadrado con un icono; `active` lo destaca.
pub fn icon_button<'a>(
    symbol: char,
    side: f32,
    active: bool,
    message: Message,
) -> Button<'a, Message> {
    button(icon(symbol, side * 0.48).center())
        .style(move |theme, status| theme::icon(theme, status, active))
        .padding(0)
        .width(side)
        .height(side)
        .on_press(message)
}

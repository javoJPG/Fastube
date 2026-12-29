use iced::widget::{Column, button, container, row, text};
use iced::{Center, Element, Fill};

use super::{icon, theme};
use crate::app::Message;

/// Lista bajo el campo de búsqueda.
pub fn suggestions(items: &[String]) -> Element<'_, Message> {
    let rows = items.iter().map(|item| {
        let content = row![
            icon::icon(icon::SEARCH, 13.0).style(theme::muted),
            text(item).size(15)
        ];
        button(content.spacing(12).align_y(Center))
            .style(theme::raised)
            .padding([8, 12])
            .width(Fill)
            .on_press_with(|| Message::SuggestionChosen(item.clone()))
            .into()
    });
    container(Column::with_children(rows))
        .style(theme::floating)
        .padding(6)
        .width(Fill)
        .into()
}

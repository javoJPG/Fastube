use iced::widget::{Column, button, column, container, mouse_area, opaque, space, text};
use iced::{Element, Fill};

use super::theme;
use crate::app::Message;

/// Lista bajo el campo de búsqueda. Pulsar fuera de ella la cierra.
///
/// `margin` y `field` son el margen de la página y el alto del campo, que
/// quedan libres para seguir escribiendo.
pub fn suggestions(items: &[String], margin: f32, field: f32) -> Element<'_, Message> {
    if items.is_empty() {
        return space().into();
    }
    let rows = items.iter().map(|item| {
        button(text(item).size(15))
            .style(theme::plain)
            .padding([7, 10])
            .width(Fill)
            .on_press_with(|| Message::SuggestionChosen(item.clone()))
            .into()
    });
    let list = container(Column::with_children(rows))
        .style(theme::panel)
        .padding(4)
        .width(Fill);
    let outside = container(opaque(list))
        .padding([4.0, margin])
        .width(Fill)
        .height(Fill);
    column![
        space().height(margin + field),
        mouse_area(outside).on_press(Message::SuggestionsDismissed)
    ]
    .into()
}

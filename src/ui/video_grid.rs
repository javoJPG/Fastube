use std::ops::Range;

use iced::widget::{column, grid, responsive, scrollable, space};
use iced::{Element, Fill};

use super::video_card::{self, Card, video_card};
use super::{SCROLLBAR, theme};
use crate::app::Message;

pub const LIST: &str = "list";
/// Filas de más, por encima y por debajo de lo que se ve.
const EXTRA_ROWS: usize = 1;

/// Aviso para las listas que no son una rejilla.
pub fn scrolled(viewport: scrollable::Viewport) -> Message {
    Message::Scrolled(viewport.absolute_offset().y, 0..usize::MAX)
}

/// Rejilla que solo construye las tarjetas a la vista: con miles de vídeos
/// cuesta lo mismo que con veinte.
pub fn video_grid<'a>(
    total: usize,
    offset: f32,
    min_width: f32,
    card: impl Fn(usize) -> Card<'a> + 'a,
    footer: impl Fn() -> Element<'a, Message> + 'a,
) -> Element<'a, Message> {
    responsive(move |size| {
        let (columns, width, height) = video_card::layout(size.width - SCROLLBAR, min_width);
        let row = height + video_card::GAP;
        let rows = total.div_ceil(columns);
        let window = move |offset: f32| visible_rows(offset, size.height, row, rows);

        let visible = window(offset);
        let cards = (visible.start * columns..(visible.end * columns).min(total))
            .map(|index| video_card(card(index), width));
        let list = column![
            space().height(visible.start as f32 * row),
            grid(cards)
                .columns(columns)
                .spacing(video_card::GAP)
                .height(grid::aspect_ratio(width, height)),
            space().height((rows - visible.end) as f32 * row),
            footer()
        ];
        scrollable(list)
            .id(LIST)
            .on_scroll(move |viewport| {
                let offset = viewport.absolute_offset().y;
                let visible = window(offset);
                Message::Scrolled(offset, visible.start * columns..visible.end * columns)
            })
            .style(theme::scroll)
            .height(Fill)
            .spacing(8)
            .into()
    })
    .into()
}

fn visible_rows(offset: f32, height: f32, row: f32, rows: usize) -> Range<usize> {
    // Si la lista acaba de encoger, la posición puede quedar más allá del final.
    let offset = offset.min(rows as f32 * row - height).max(0.0);
    let first = (offset / row) as usize;
    let last = ((offset + height) / row).ceil() as usize;
    first.saturating_sub(EXTRA_ROWS)..last.saturating_add(EXTRA_ROWS).min(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn construye_solo_lo_que_se_ve() {
        assert_eq!(visible_rows(0.0, 600.0, 300.0, 2000), 0..3);
        assert_eq!(visible_rows(3000.0, 600.0, 300.0, 2000), 9..13);
        assert_eq!(visible_rows(0.0, 600.0, 300.0, 1), 0..1);
        assert_eq!(visible_rows(0.0, 600.0, 300.0, 0), 0..0);
        assert_eq!(visible_rows(9000.0, 600.0, 300.0, 5), 2..5);
    }
}

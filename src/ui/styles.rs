//! El apartado de Estilos.

use iced::widget::{
    button, column, container, grid, responsive, row, scrollable, space, text, toggler,
};
use iced::{Background, Center, Color, Element, Fill, border};

use super::theme::{Accent, Cards, Colors, Look, Style, ZOOMS};
use super::video_grid::{LIST, scrolled};
use super::{SCROLLBAR, chip, icon, theme};
use crate::app::Message;

const PREVIEW: (f32, f32) = (176.0, 146.0);
const GAP: f32 = 14.0;

pub fn styles(style: &Style) -> Element<'_, Message> {
    let cards = Cards::ALL.map(|cards| {
        chip(
            cards.name().to_owned(),
            cards == style.cards,
            Message::CardsChosen(cards),
        )
    });
    let zooms = ZOOMS.map(|zoom| {
        chip(
            format!("{zoom} %"),
            zoom == style.zoom,
            Message::ZoomChosen(zoom),
        )
    });
    let content = column![
        section("Tema", None, looks(style.look)),
        section(
            "Color de los botones",
            Some("Sustituye al del tema en botones, barras y lo que tengas elegido."),
            accents(style),
        ),
        section(
            "Tarjetas de los vídeos",
            None,
            row(cards).spacing(8).wrap().into()
        ),
        section(
            "Tamaño de la interfaz",
            Some("También con Ctrl + y Ctrl -."),
            row(zooms).spacing(8).wrap().into(),
        ),
        section(
            "Luz de sala",
            Some("El color del vídeo ilumina el fondo mientras lo ves."),
            toggler(style.glow)
                .label(if style.glow { "Encendida" } else { "Apagada" })
                .size(22)
                .spacing(10)
                .style(theme::switch)
                .on_toggle(Message::ToggleGlow)
                .into(),
        ),
    ]
    .spacing(30);
    scrollable(container(content).padding(iced::Padding {
        right: SCROLLBAR,
        bottom: 24.0,
        ..iced::Padding::ZERO
    }))
    .id(LIST)
    .on_scroll(scrolled)
    .style(theme::scroll)
    .width(Fill)
    .height(Fill)
    .into()
}

fn section<'a>(
    title: &'a str,
    help: Option<&'a str>,
    content: Element<'a, Message>,
) -> Element<'a, Message> {
    let mut head = column![text(title).font(theme::TITLE).size(19)].spacing(4);
    if let Some(help) = help {
        head = head.push(text(help).size(14).style(theme::muted));
    }
    column![head, content].spacing(12).into()
}

fn looks<'a>(chosen: Look) -> Element<'a, Message> {
    let columns = |width: f32| ((width + GAP) / (PREVIEW.0 + GAP)).floor().max(1.0);
    responsive(move |size| {
        let columns = columns(size.width);
        let width = (size.width + GAP) / columns - GAP;
        grid(Look::ALL.map(|look| preview(look, look == chosen)))
            .columns(columns as usize)
            .spacing(GAP)
            .height(grid::aspect_ratio(width, PREVIEW.1))
            .into()
    })
    .height(iced::Shrink)
    .into()
}

/// Fastube en miniatura con los colores de ese tema.
fn preview<'a>(look: Look, chosen: bool) -> Element<'a, Message> {
    let Colors {
        background,
        sidebar,
        surface,
        raised,
        text: ink,
        muted,
        accent,
    } = look.colors();
    let block = |color: Color, radius: f32| {
        container(space()).style(move |_| container::Style {
            background: Some(Background::Color(color)),
            border: border::rounded(radius),
            ..container::Style::default()
        })
    };
    let card = |color: Color| {
        column![
            block(color, 4.0).width(Fill).height(28),
            block(ink, 1.5).width(Fill).height(3),
            block(muted, 1.5).width(22).height(3),
        ]
        .spacing(4)
        .width(Fill)
    };
    let menu = column![
        block(accent, 2.0).width(16).height(4),
        block(muted, 2.0).width(22).height(3),
        block(muted, 2.0).width(18).height(3),
        block(muted, 2.0).width(20).height(3),
    ]
    .spacing(6);
    let page = column![
        block(surface, 5.0).width(Fill).height(10),
        row![card(raised), card(surface), card(raised)].spacing(7),
        space().height(Fill),
        row![
            block(accent, 1.5).width(iced::FillPortion(2)).height(3),
            block(raised, 1.5).width(iced::FillPortion(3)).height(3)
        ],
    ]
    .spacing(9);
    let window = row![
        container(menu)
            .padding(9)
            .width(42)
            .height(Fill)
            .style(move |_| container::Style {
                background: Some(sidebar.into()),
                border: border::rounded(border::left(8)),
                ..container::Style::default()
            }),
        container(page).padding(9).width(Fill),
    ];
    let window = container(window)
        .width(Fill)
        .height(Fill)
        .style(move |_| container::background(background).border(border::rounded(8)));
    let mark = if chosen { icon::DONE } else { ' ' };
    let name = row![
        text(look.name()).size(14).width(Fill),
        icon::icon(mark, 13.0).style(theme::accent)
    ]
    .align_y(Center);
    button(column![window, name].spacing(8))
        .style(move |theme, status| theme::tile(theme, status, chosen))
        .padding(8)
        .width(Fill)
        .height(Fill)
        .on_press(Message::LookChosen(look))
        .into()
}

fn accents(style: &Style) -> Element<'_, Message> {
    let own = chip(
        "El del tema".to_owned(),
        style.accent.is_none(),
        Message::AccentChosen(None),
    );
    let colors = Accent::ALL.map(|accent| {
        let chosen = style.accent == Some(accent);
        let mark = if chosen { icon::DONE } else { ' ' };
        button(icon::icon(mark, 14.0).center())
            .style(move |theme, status| theme::swatch(theme, status, accent.color(), chosen))
            .padding(0)
            .width(34)
            .height(34)
            .on_press(Message::AccentChosen(Some(accent)))
            .into()
    });
    row(std::iter::once(own).chain(colors))
        .spacing(10)
        .align_y(Center)
        .wrap()
        .into()
}

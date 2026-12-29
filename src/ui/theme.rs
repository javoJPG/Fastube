use iced::theme::Palette;
use iced::widget::{button, container, text};
use iced::{Color, Theme, border, color};

const SIDEBAR: Color = color!(0x15181a);
const SURFACE: Color = color!(0x1c1f22);
const SURFACE_HOVER: Color = color!(0x262a2e);
const MUTED: Color = color!(0x9aa3ab);

pub fn fastube() -> Theme {
    Theme::custom(
        "Fastube",
        Palette {
            background: color!(0x0f1113),
            text: color!(0xe8ebed),
            primary: color!(0x35c98b),
            success: color!(0x35c98b),
            warning: color!(0xe8b04a),
            danger: color!(0xf0716b),
        },
    )
}

/// Estilo de la ventana. Cambiar `repaint` la repinta entera de una vez.
///
/// `iced` redibuja solo lo que cambia, pero al desplazar una lista eso son
/// decenas de rectángulos y `tiny-skia` repasa todas las capas en cada uno: 49 ms
/// por fotograma en vez de 12. Si cambia el color de fondo usa un único
/// rectángulo, y una millonésima no altera el color que se ve.
pub fn page(theme: &Theme, repaint: bool) -> iced::theme::Style {
    let mut style = iced::theme::default(theme);
    if repaint {
        style.background_color.r += 1e-6;
    }
    style
}

pub fn muted(_theme: &Theme) -> text::Style {
    text::Style { color: Some(MUTED) }
}

/// Botón sin fondo que se ilumina al pasar por encima: tarjetas y sugerencias.
pub fn plain(theme: &Theme, status: button::Status) -> button::Style {
    let background = match status {
        button::Status::Hovered => Some(SURFACE.into()),
        button::Status::Pressed => Some(SURFACE_HOVER.into()),
        button::Status::Active | button::Status::Disabled => None,
    };
    button::Style {
        background,
        text_color: theme.palette().text,
        border: border::rounded(8),
        ..button::Style::default()
    }
}

/// Botón para una acción secundaria.
pub fn outlined(theme: &Theme, status: button::Status) -> button::Style {
    let style = plain(theme, status);
    button::Style {
        border: style.border.width(1).color(MUTED),
        ..style
    }
}

/// Texto que lleva a otra pantalla.
pub fn link(theme: &Theme, status: button::Status) -> button::Style {
    let active = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        text_color: if active { theme.palette().text } else { MUTED },
        ..button::Style::default()
    }
}

/// Entrada de la barra lateral.
pub fn nav(theme: &Theme, status: button::Status, current: bool) -> button::Style {
    let mut style = plain(theme, status);
    if current {
        style.background = Some(SURFACE_HOVER.into());
        style.text_color = theme.palette().primary;
    }
    style
}

/// Botón pequeño sobre una tarjeta; `active` lo destaca.
pub fn icon(theme: &Theme, status: button::Status, active: bool) -> button::Style {
    let mut style = plain(theme, status);
    style.text_color = if active {
        theme.palette().warning
    } else {
        MUTED
    };
    if style.background.is_some() {
        style.background = Some(SURFACE_HOVER.into());
    }
    style
}

pub fn sidebar(_theme: &Theme) -> container::Style {
    container::background(SIDEBAR)
}

/// Fondo de una miniatura que aún no ha llegado.
pub fn placeholder(_theme: &Theme) -> container::Style {
    container::background(SURFACE_HOVER)
}

pub fn badge(_theme: &Theme) -> container::Style {
    container::background(Color::from_rgba8(0, 0, 0, 0.8))
        .color(Color::WHITE)
        .border(border::rounded(4))
}

pub fn panel(_theme: &Theme) -> container::Style {
    container::background(SURFACE).border(border::rounded(8).width(1).color(SURFACE_HOVER))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repintar_no_cambia_el_color_visible() {
        let theme = fastube();
        let (a, b) = (
            page(&theme, false).background_color,
            page(&theme, true).background_color,
        );
        assert_ne!(a, b);
        assert_eq!(a.into_rgba8(), b.into_rgba8());
    }
}

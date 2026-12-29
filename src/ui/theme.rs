//! Colores, letras y estilos. Los temas se eligen en Estilos.

use iced::font::{Family, Weight};
use iced::theme::Palette;
use iced::theme::palette::{Extended, Pair};
use iced::widget::{button, container, scrollable, slider, text, text_input, toggler};
use iced::{Color, Font, Gradient, Theme, border, color, gradient};
use serde::{Deserialize, Serialize};

pub const TEXT: Font = Font::with_name("Segoe UI Variable");
/// Las letras variables solo se encuentran con su peso normal, y esta no lo es.
pub const STRONG: Font = Font {
    family: Family::Name("Segoe UI"),
    weight: Weight::Semibold,
    ..Font::DEFAULT
};
/// La letra de las señales de tráfico: rápida de leer y con carácter.
pub const TITLE: Font = Font::with_name("Bahnschrift");
/// Los iconos de Windows 11; ver [`super::icon`].
pub const ICONS: Font = Font::with_name("Segoe Fluent Icons");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Look {
    #[default]
    Sala,
    Menta,
    Medianoche,
    Ciruela,
    Bosque,
    Oceano,
    Papel,
    Amanecer,
    Contraste,
}

/// Los colores de un tema.
#[derive(Debug, Clone, Copy)]
pub struct Colors {
    pub background: Color,
    pub sidebar: Color,
    pub surface: Color,
    /// Lo elegido y lo que está bajo el ratón.
    pub raised: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
}

impl Look {
    pub const ALL: [Self; 9] = [
        Self::Sala,
        Self::Menta,
        Self::Medianoche,
        Self::Ciruela,
        Self::Bosque,
        Self::Oceano,
        Self::Papel,
        Self::Amanecer,
        Self::Contraste,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Sala => "Sala de cine",
            Self::Menta => "Menta",
            Self::Medianoche => "Medianoche",
            Self::Ciruela => "Ciruela",
            Self::Bosque => "Bosque",
            Self::Oceano => "Océano",
            Self::Papel => "Papel",
            Self::Amanecer => "Amanecer",
            Self::Contraste => "Alto contraste",
        }
    }

    pub fn colors(self) -> Colors {
        let colors = |background, sidebar, surface, raised, text, muted, accent| Colors {
            background,
            sidebar,
            surface,
            raised,
            text,
            muted,
            accent,
        };
        match self {
            // La sala a oscuras y la luz del proyector.
            Self::Sala => colors(
                color!(0x161b26),
                color!(0x10141d),
                color!(0x202736),
                color!(0x2d3649),
                color!(0xeef0f5),
                color!(0x9ba6bc),
                color!(0xffb454),
            ),
            Self::Menta => colors(
                color!(0x111517),
                color!(0x0b0e10),
                color!(0x1b2124),
                color!(0x273035),
                color!(0xe8ebed),
                color!(0x9aa8ab),
                color!(0x35c98b),
            ),
            // Negro puro, para pantallas OLED.
            Self::Medianoche => colors(
                color!(0x000000),
                color!(0x000000),
                color!(0x141418),
                color!(0x24242c),
                color!(0xf2f2f7),
                color!(0x9c9cab),
                color!(0x9d8cff),
            ),
            Self::Ciruela => colors(
                color!(0x1f1522),
                color!(0x170f1a),
                color!(0x2c1f31),
                color!(0x3e2c45),
                color!(0xf6ecf5),
                color!(0xb8a1b9),
                color!(0xff7fab),
            ),
            Self::Bosque => colors(
                color!(0x141c17),
                color!(0x0e1411),
                color!(0x1e2922),
                color!(0x2c3b31),
                color!(0xeaf1ec),
                color!(0x9baea2),
                color!(0xc6d957),
            ),
            Self::Oceano => colors(
                color!(0x0d1d27),
                color!(0x08141b),
                color!(0x152b38),
                color!(0x203e4e),
                color!(0xe6f2f7),
                color!(0x8fadbb),
                color!(0x45cbe6),
            ),
            Self::Papel => colors(
                color!(0xf4f6f8),
                color!(0xe7ebef),
                color!(0xffffff),
                color!(0xdbe1e8),
                color!(0x1a1f27),
                color!(0x59636f),
                color!(0x2c5bd8),
            ),
            Self::Amanecer => colors(
                color!(0xfbf3f2),
                color!(0xf4e5e3),
                color!(0xffffff),
                color!(0xefd8d5),
                color!(0x2b1b1e),
                color!(0x775b60),
                color!(0xc23457),
            ),
            Self::Contraste => colors(
                color!(0x000000),
                color!(0x000000),
                color!(0x1a1a1a),
                color!(0x404040),
                color!(0xffffff),
                color!(0xd6d6d6),
                color!(0xffe100),
            ),
        }
    }
}

/// Color de los botones y de lo elegido, en lugar del que trae el tema.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Accent {
    Ambar,
    Coral,
    Rosa,
    Violeta,
    Azul,
    Cian,
    Menta,
    Lima,
}

impl Accent {
    pub const ALL: [Self; 8] = [
        Self::Ambar,
        Self::Coral,
        Self::Rosa,
        Self::Violeta,
        Self::Azul,
        Self::Cian,
        Self::Menta,
        Self::Lima,
    ];

    pub fn color(self) -> Color {
        match self {
            Self::Ambar => color!(0xffb454),
            Self::Coral => color!(0xff7a5c),
            Self::Rosa => color!(0xff7fab),
            Self::Violeta => color!(0x9d8cff),
            Self::Azul => color!(0x5c9dff),
            Self::Cian => color!(0x45cbe6),
            Self::Menta => color!(0x35c98b),
            Self::Lima => color!(0xc6d957),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cards {
    Compactas,
    #[default]
    Normales,
    Grandes,
}

impl Cards {
    pub const ALL: [Self; 3] = [Self::Compactas, Self::Normales, Self::Grandes];

    pub fn name(self) -> &'static str {
        match self {
            Self::Compactas => "Compactas",
            Self::Normales => "Normales",
            Self::Grandes => "Grandes",
        }
    }

    pub fn min_width(self) -> f32 {
        match self {
            Self::Compactas => 200.0,
            Self::Normales => 260.0,
            Self::Grandes => 350.0,
        }
    }
}

/// Tamaños de toda la interfaz, en tanto por ciento.
pub const ZOOMS: [u16; 6] = [80, 90, 100, 110, 125, 150];

/// Lo que se elige en Estilos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    #[serde(deserialize_with = "crate::models::or_default")]
    pub look: Look,
    #[serde(deserialize_with = "crate::models::or_default")]
    pub accent: Option<Accent>,
    #[serde(deserialize_with = "crate::models::or_default")]
    pub cards: Cards,
    pub zoom: u16,
    /// El resplandor del color del vídeo.
    pub glow: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            look: Look::default(),
            accent: None,
            cards: Cards::default(),
            zoom: 100,
            glow: true,
        }
    }
}

impl Style {
    pub fn zoom(&self) -> f32 {
        f32::from(self.zoom.clamp(ZOOMS[0], ZOOMS[ZOOMS.len() - 1])) / 100.0
    }

    pub fn colors(&self) -> Colors {
        let colors = self.look.colors();
        let accent = self.accent.map_or(colors.accent, Accent::color);
        Colors {
            accent: readable(accent, colors.background, colors.text),
            ..colors
        }
    }

    pub fn theme(&self) -> Theme {
        let colors = self.colors();
        let palette = Palette {
            background: colors.background,
            text: colors.text,
            primary: colors.accent,
            success: colors.accent,
            warning: readable(color!(0xe8b04a), colors.background, colors.text),
            danger: readable(color!(0xf0716b), colors.background, colors.text),
        };
        Theme::custom_with_fn(self.look.name(), palette, |palette| {
            let mut extended = Extended::generate(palette);
            let pair = |color| Pair::new(color, colors.text);
            extended.background.weakest = pair(colors.sidebar);
            extended.background.weak = pair(colors.surface);
            extended.background.strong = pair(colors.raised);
            extended.secondary.base = Pair {
                color: colors.muted,
                text: colors.background,
            };
            extended
        })
    }
}

/// Lo acerca al color del texto hasta que se distinga del fondo.
fn readable(color: Color, background: Color, text: Color) -> Color {
    (0..=10)
        .map(|step| mix(color, text, step as f32 / 10.0))
        .find(|color| contrast(*color, background) >= 3.5)
        .unwrap_or(text)
}

fn contrast(a: Color, b: Color) -> f32 {
    let (a, b) = (a.relative_luminance(), b.relative_luminance());
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `amount` de `b` sobre `a`.
pub fn mix(a: Color, b: Color, amount: f32) -> Color {
    let mix = |a: f32, b: f32| a + (b - a) * amount;
    Color::from_rgb(mix(a.r, b.r), mix(a.g, b.g), mix(a.b, b.b))
}

fn surface_color(theme: &Theme) -> Color {
    theme.extended_palette().background.weak.color
}

fn raised_color(theme: &Theme) -> Color {
    theme.extended_palette().background.strong.color
}

fn muted_color(theme: &Theme) -> Color {
    theme.extended_palette().secondary.base.color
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

pub fn muted(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(muted_color(theme)),
    }
}

pub fn accent(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.palette().primary),
    }
}

/// Botón sin fondo que se ilumina al pasar por encima: tarjetas y sugerencias.
pub fn plain(theme: &Theme, status: button::Status) -> button::Style {
    let background = match status {
        button::Status::Hovered => Some(surface_color(theme).into()),
        button::Status::Pressed => Some(raised_color(theme).into()),
        button::Status::Active | button::Status::Disabled => None,
    };
    let text = theme.palette().text;
    button::Style {
        background,
        text_color: match status {
            button::Status::Disabled => text.scale_alpha(0.35),
            _ => text,
        },
        border: border::rounded(10),
        ..button::Style::default()
    }
}

/// La acción principal.
pub fn primary(theme: &Theme, status: button::Status) -> button::Style {
    let pair = theme.extended_palette().primary.base;
    let background = match status {
        button::Status::Active => pair.color,
        button::Status::Hovered => mix(pair.color, pair.text, 0.12),
        button::Status::Pressed => mix(pair.color, pair.text, 0.22),
        button::Status::Disabled => raised_color(theme),
    };
    button::Style {
        background: Some(background.into()),
        text_color: match status {
            button::Status::Disabled => muted_color(theme),
            _ => pair.text,
        },
        border: border::rounded(18),
        ..button::Style::default()
    }
}

/// El botón redondo de pausar y seguir.
pub fn round(theme: &Theme, status: button::Status) -> button::Style {
    button::Style {
        border: border::rounded(20),
        ..primary(theme, status)
    }
}

/// Una acción secundaria.
pub fn soft(theme: &Theme, status: button::Status) -> button::Style {
    let surface = surface_color(theme);
    let raised = raised_color(theme);
    let background = match status {
        button::Status::Active | button::Status::Disabled => mix(surface, raised, 0.45),
        button::Status::Hovered => raised,
        button::Status::Pressed => mix(raised, theme.palette().text, 0.1),
    };
    button::Style {
        background: Some(background.into()),
        border: border::rounded(18),
        ..plain(theme, status)
    }
}

/// Una acción que no se puede deshacer.
pub fn danger(theme: &Theme, status: button::Status) -> button::Style {
    button::Style {
        border: border::rounded(18),
        ..button::danger(theme, status)
    }
}

/// Una opción entre varias; `chosen` es la elegida.
pub fn choice(theme: &Theme, status: button::Status, chosen: bool) -> button::Style {
    if chosen {
        primary(theme, button::Status::Active)
    } else {
        soft(theme, status)
    }
}

/// Texto que lleva a otra pantalla.
pub fn link(theme: &Theme, status: button::Status) -> button::Style {
    let active = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        text_color: if active {
            theme.palette().primary
        } else {
            muted_color(theme)
        },
        ..button::Style::default()
    }
}

/// Un nombre que lleva a otra pantalla, con el color del texto normal.
pub fn title_link(theme: &Theme, status: button::Status) -> button::Style {
    let mut style = link(theme, status);
    if status == button::Status::Active {
        style.text_color = theme.palette().text;
    }
    style
}

/// Como [`plain`], para lo que ya está sobre un panel.
pub fn raised(theme: &Theme, status: button::Status) -> button::Style {
    let mut style = plain(theme, status);
    if style.background.is_some() {
        style.background = Some(raised_color(theme).into());
    }
    style
}

/// La muestra de un tema.
pub fn tile(theme: &Theme, status: button::Status, chosen: bool) -> button::Style {
    let mut style = soft(theme, status);
    style.border = border::rounded(14).width(2).color(if chosen {
        theme.palette().primary
    } else {
        Color::TRANSPARENT
    });
    style
}

/// La muestra de un color.
pub fn swatch(theme: &Theme, status: button::Status, color: Color, chosen: bool) -> button::Style {
    let ring = if chosen || status == button::Status::Hovered {
        theme.palette().text
    } else {
        Color::TRANSPARENT
    };
    button::Style {
        background: Some(color.into()),
        text_color: Color::BLACK,
        border: border::rounded(17).width(2).color(ring),
        ..button::Style::default()
    }
}

/// Círculo con la inicial de un canal.
pub fn initial(theme: &Theme) -> container::Style {
    container::background(raised_color(theme)).border(border::rounded(100))
}

/// Lo que hay detrás de la imagen de una lista: otra hoja que asoma.
pub fn sheet(theme: &Theme) -> container::Style {
    container::background(raised_color(theme)).border(border::rounded(8))
}

/// Entrada de la barra lateral.
pub fn nav(theme: &Theme, status: button::Status, current: bool) -> button::Style {
    let mut style = plain(theme, status);
    if current {
        style.background = Some(raised_color(theme).into());
        style.text_color = theme.palette().primary;
    }
    style
}

/// Botón con solo un icono; `active` lo destaca.
pub fn icon(theme: &Theme, status: button::Status, active: bool) -> button::Style {
    let mut style = plain(theme, status);
    if active {
        style.text_color = theme.palette().primary;
    } else if status == button::Status::Active {
        style.text_color = muted_color(theme);
    }
    if style.background.is_some() {
        style.background = Some(raised_color(theme).into());
    }
    style.border = border::rounded(16);
    style
}

pub fn sidebar(theme: &Theme) -> container::Style {
    container::background(theme.extended_palette().background.weakest.color)
}

/// Fondo de una miniatura que aún no ha llegado.
pub fn placeholder(theme: &Theme) -> container::Style {
    container::background(raised_color(theme)).border(border::rounded(8))
}

pub fn badge(_theme: &Theme) -> container::Style {
    container::background(Color::from_rgba8(0, 0, 0, 0.8))
        .color(Color::WHITE)
        .border(border::rounded(5))
}

/// Lo que ya se ha visto de un vídeo, al pie de su miniatura.
pub fn watched(theme: &Theme) -> container::Style {
    container::background(theme.palette().primary).border(border::rounded(2))
}

pub fn watched_rail(_theme: &Theme) -> container::Style {
    container::background(Color::from_rgba8(0, 0, 0, 0.6)).border(border::rounded(2))
}

pub fn panel(theme: &Theme) -> container::Style {
    container::background(surface_color(theme)).border(border::rounded(14))
}

/// Lista que se abre encima de lo demás.
pub fn floating(theme: &Theme) -> container::Style {
    panel(theme).border(border::rounded(14).width(1).color(raised_color(theme)))
}

/// Aviso breve.
pub fn toast(theme: &Theme) -> container::Style {
    let pair = theme.extended_palette().primary.base;
    container::background(pair.color)
        .color(pair.text)
        .border(border::rounded(18))
}

/// La zona del vídeo.
pub fn screen(_theme: &Theme) -> container::Style {
    container::background(Color::BLACK).color(Color::WHITE)
}

/// La luz del vídeo sobre la pared de la sala.
pub fn glow(theme: &Theme, light: Option<Color>) -> container::Style {
    let background = theme.palette().background;
    let Some(light) = light else {
        return container::background(background);
    };
    let light = mix(background, light, 0.3);
    container::background(Gradient::Linear(
        gradient::Linear::new(std::f32::consts::PI)
            .add_stop(0.0, light)
            .add_stop(0.4, mix(background, light, 0.45))
            .add_stop(0.9, background),
    ))
}

/// Un campo dentro de un [`panel`], que tiene el color de los otros campos.
pub fn panel_field(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let style = field(theme, status);
    let background = theme.palette().background;
    text_input::Style {
        background: background.into(),
        border: match status {
            text_input::Status::Focused { .. } => style.border,
            _ => style.border.color(background),
        },
        ..style
    }
}

pub fn field(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let focused = matches!(status, text_input::Status::Focused { .. });
    let color = if focused {
        theme.palette().primary
    } else {
        surface_color(theme)
    };
    text_input::Style {
        background: surface_color(theme).into(),
        border: border::rounded(20).width(1.5).color(color),
        icon: muted_color(theme),
        placeholder: muted_color(theme),
        value: theme.palette().text,
        selection: theme.palette().primary.scale_alpha(0.35),
    }
}

/// Barra fina para el progreso y el volumen.
pub fn rail(theme: &Theme, status: slider::Status) -> slider::Style {
    let accent = theme.palette().primary;
    let radius = match status {
        slider::Status::Active => 5.0,
        slider::Status::Hovered | slider::Status::Dragged => 7.0,
    };
    slider::Style {
        rail: slider::Rail {
            backgrounds: (accent.into(), raised_color(theme).into()),
            width: 4.0,
            border: border::rounded(2),
        },
        handle: slider::Handle {
            shape: slider::HandleShape::Circle { radius },
            background: accent.into(),
            border_width: 0.0,
            border_color: Color::TRANSPARENT,
        },
    }
}

pub fn scroll(theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let mut style = scrollable::default(theme, status);
    let active = matches!(
        status,
        scrollable::Status::Hovered {
            is_vertical_scrollbar_hovered: true,
            ..
        } | scrollable::Status::Dragged { .. }
    );
    style.vertical_rail.background = None;
    style.vertical_rail.scroller.background = if active {
        muted_color(theme).into()
    } else {
        raised_color(theme).into()
    };
    style.vertical_rail.scroller.border = border::rounded(4);
    style
}

pub fn switch(theme: &Theme, status: toggler::Status) -> toggler::Style {
    let on = match status {
        toggler::Status::Active { is_toggled }
        | toggler::Status::Hovered { is_toggled }
        | toggler::Status::Disabled { is_toggled } => is_toggled,
    };
    let accent = theme.extended_palette().primary.base;
    let mut style = toggler::default(theme, status);
    (style.background, style.foreground) = if on {
        (accent.color.into(), accent.text.into())
    } else {
        (raised_color(theme).into(), muted_color(theme).into())
    };
    style
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repintar_no_cambia_el_color_visible() {
        let theme = Style::default().theme();
        let (a, b) = (
            page(&theme, false).background_color,
            page(&theme, true).background_color,
        );
        assert_ne!(a, b);
        assert_eq!(a.into_rgba8(), b.into_rgba8());
    }

    #[test]
    fn todo_se_lee_en_todos_los_temas() {
        for look in Look::ALL {
            let colors = look.colors();
            for back in [colors.background, colors.sidebar, colors.surface] {
                assert!(contrast(colors.text, back) > 10.0, "{look:?}");
                assert!(contrast(colors.muted, back) > 4.5, "{look:?}");
            }
            for accent in Accent::ALL.map(Some).into_iter().chain([None]) {
                let style = Style {
                    look,
                    accent,
                    ..Style::default()
                };
                let theme = style.theme();
                let pair = theme.extended_palette().primary.base;
                assert!(contrast(pair.color, colors.background) >= 3.5, "{style:?}");
                assert!(contrast(pair.color, pair.text) >= 3.5, "{style:?}");
            }
        }
    }
}

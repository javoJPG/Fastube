use std::path::{Path, PathBuf};

use iced::widget::{button, column, container, pick_list, row, scrollable, text, text_input};
use iced::{Center, Element, Fill};

use super::theme;
use crate::app::Message;
use crate::error::{Error, Tool};
use crate::models::Config;
use crate::services::player::Quality;

const WIDTH: f32 = 760.0;

/// Lo que se muestra de un programa externo.
#[derive(Default)]
pub struct Program {
    /// Lo escrito en su campo.
    pub written: String,
    /// Por qué no vale lo escrito.
    pub problem: Option<String>,
    /// `None` mientras se busca.
    pub found: Option<Result<PathBuf, Error>>,
}

/// `programs` va en el orden de [`Tool::ALL`].
pub fn settings<'a>(config: &Config, programs: &'a [Program; 3]) -> Element<'a, Message> {
    let quality = row![
        column![
            text("Calidad máxima").size(16),
            muted("También se cambia en la barra del reproductor."),
        ]
        .spacing(4)
        .width(Fill),
        pick_list(Quality::ALL, Some(config.quality), Message::QualityChosen),
    ]
    .align_y(Center);

    let mut content = column![
        section(quality.into()),
        container(muted(
            "Fastube busca estos programas por su cuenta. Indica una ruta si quieres usar otra copia."
        ))
        .padding([4, 0]),
    ]
    .spacing(12);
    for (tool, state) in Tool::ALL.into_iter().zip(programs) {
        content = content.push(section(program(tool, state, config.programs.get(tool))));
    }
    content = content.push(muted(concat!("Fastube ", env!("CARGO_PKG_VERSION"))));
    scrollable(container(content.max_width(WIDTH)).padding(iced::Padding {
        right: 14.0,
        ..iced::Padding::ZERO
    }))
    .width(Fill)
    .height(Fill)
    .into()
}

fn program<'a>(tool: Tool, state: &'a Program, chosen: Option<&Path>) -> Element<'a, Message> {
    let purpose = match tool {
        Tool::Mpv => "Muestra los vídeos. Si hay uno abierto, el cambio se aplica al cerrarlo.",
        Tool::YtDlp => "Obtiene de YouTube la imagen y el sonido.",
        Tool::Node => "Hace las búsquedas. Tiene que ser la versión 22 o superior.",
    };
    let status: Element<'_, Message> = match &state.found {
        None => muted("Buscando…"),
        Some(Ok(path)) if chosen.is_some_and(|chosen| chosen != path) => {
            let notice = format!("La ruta indicada ya no existe. Se usa {}", path.display());
            line(notice).style(text::warning).into()
        }
        Some(Ok(path)) => line(format!("En uso: {}", path.display()))
            .style(theme::muted)
            .into(),
        Some(Err(_)) => row![
            line(format!(
                "No se encuentra. Instálalo con: {}",
                tool.install_command()
            ))
            .style(text::danger)
            .width(Fill),
            button(text("Copiar").size(13))
                .style(theme::outlined)
                .on_press(Message::CopyInstallCommand(tool)),
        ]
        .spacing(8)
        .align_y(Center)
        .into(),
    };

    let saved = chosen.map(|path| path.display().to_string());
    let changed = state.written.trim() != saved.as_deref().unwrap_or_default();
    let mut path = row![
        text_input("Automática", &state.written)
            .on_input(move |written| Message::PathWritten(tool, written))
            .on_submit(Message::PathSubmitted(tool))
            .size(14)
            .padding(8),
        button("Usar").on_press_maybe(changed.then_some(Message::PathSubmitted(tool))),
    ]
    .spacing(8)
    .align_y(Center);
    if saved.is_some() {
        path = path.push(
            button("Automática")
                .style(theme::plain)
                .on_press(Message::PathCleared(tool)),
        );
    }

    let mut content = column![text(tool.name()).size(16), muted(purpose), status, path].spacing(6);
    if let Some(problem) = &state.problem {
        content = content.push(line(problem.clone()).style(text::danger));
    }
    content.into()
}

fn section(content: Element<'_, Message>) -> Element<'_, Message> {
    container(content)
        .style(theme::panel)
        .padding(14)
        .width(Fill)
        .into()
}

fn muted<'a>(content: &'a str) -> Element<'a, Message> {
    line(content.to_owned()).style(theme::muted).into()
}

/// Las rutas no tienen espacios por los que partir la línea.
fn line<'a>(content: String) -> iced::widget::Text<'a> {
    text(content).size(13).wrapping(text::Wrapping::WordOrGlyph)
}

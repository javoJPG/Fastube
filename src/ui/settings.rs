use std::path::{Path, PathBuf};

use iced::widget::{button, column, container, row, scrollable, text, text_input, toggler};
use iced::{Center, Element, Fill};

use super::video_grid::{LIST, scrolled};
use super::{SCROLLBAR, chip, theme};
use crate::app::Message;
use crate::app::account::{Account, Event, Session};
use crate::error::{Error, Tool};
use crate::models::{Config, time_ago};
use crate::services::player::Quality;
use crate::storage;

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

const SHORTCUTS: [(&str, &str); 14] = [
    ("Espacio o K", "Pausar y seguir"),
    ("← y →", "Retroceder o avanzar 5 segundos"),
    ("J y L", "Retroceder o avanzar 10 segundos"),
    ("↑ y ↓", "Subir o bajar el volumen"),
    ("M", "Silenciar"),
    ("C", "Poner o quitar los subtítulos"),
    ("F o doble clic", "Pantalla completa"),
    ("N", "Pasar al siguiente"),
    ("Escape", "Salir de la pantalla completa o del vídeo"),
    ("Ctrl K o /", "Buscar"),
    (
        "Ctrl 1 a Ctrl 5",
        "Inicio, Novedades, Favoritos, Historial y Listas",
    ),
    ("Alt ←", "Volver a la pantalla anterior"),
    ("Ctrl + y Ctrl -", "Agrandar o reducir la interfaz"),
    ("Ctrl 0", "Tamaño normal de la interfaz"),
];

/// `programs` va en el orden de [`Tool::ALL`].
pub fn settings<'a>(
    config: &Config,
    programs: &'a [Program; 3],
    account: &'a Account,
) -> Element<'a, Message> {
    let qualities = Quality::ALL.map(|quality| {
        let chosen = quality == config.quality;
        chip(quality.to_string(), chosen, Message::QualityChosen(quality))
    });
    let playback = column![
        name("Calidad máxima"),
        row(qualities).spacing(8).wrap(),
        row![
            column![
                name("Seguir solo"),
                muted("Al acabar un vídeo y la cola, abre el siguiente de la lista."),
            ]
            .spacing(4)
            .width(Fill),
            toggler(config.autoplay)
                .size(22)
                .style(theme::switch)
                .on_toggle(Message::ToggleAutoplay),
        ]
        .align_y(Center),
    ]
    .spacing(12);

    let shortcuts = SHORTCUTS.map(|(keys, action)| {
        row![
            text(keys).size(14).font(theme::STRONG).width(170),
            text(action).size(14).width(Fill)
        ]
        .into()
    });

    let mut content = column![
        heading("Reproducción"),
        section(playback.into()),
        heading("Cuenta de Google"),
        section(google(account)),
        heading("Atajos de teclado"),
        section(column(shortcuts).spacing(8).into()),
        heading("Programas"),
        muted(
            "Fastube busca estos programas por su cuenta. Indica una ruta si quieres usar otra copia."
        ),
    ]
    .spacing(12);
    for (tool, state) in Tool::ALL.into_iter().zip(programs) {
        content = content.push(section(program(tool, state, config.programs.get(tool))));
    }
    content = content.push(muted(concat!("Fastube ", env!("CARGO_PKG_VERSION"))));
    scrollable(container(content.max_width(WIDTH)).padding(iced::Padding {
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

fn heading<'a>(title: &'a str) -> Element<'a, Message> {
    container(text(title).font(theme::TITLE).size(19))
        .padding(iced::Padding {
            top: 14.0,
            ..iced::Padding::ZERO
        })
        .into()
}

fn name<'a>(content: &'a str) -> Element<'a, Message> {
    text(content).size(15).font(theme::STRONG).into()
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
                .style(theme::soft)
                .padding([6, 12])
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
            .style(theme::panel_field)
            .size(14)
            .padding([8, 14]),
        button(text("Usar").size(14))
            .style(theme::primary)
            .padding([8, 16])
            .on_press_maybe(changed.then_some(Message::PathSubmitted(tool))),
    ]
    .spacing(8)
    .align_y(Center);
    if saved.is_some() {
        path = path.push(
            button(text("Automática").size(14))
                .style(theme::soft)
                .padding([8, 16])
                .on_press(Message::PathCleared(tool)),
        );
    }

    let mut content = column![name(tool.name()), muted(purpose), status, path].spacing(6);
    if let Some(problem) = &state.problem {
        content = content.push(line(problem.clone()).style(text::danger));
    }
    content.into()
}

fn google(account: &Account) -> Element<'_, Message> {
    let main = |name: &'static str| {
        button(text(name).size(14))
            .style(theme::primary)
            .padding([8, 16])
    };
    let other = |name: &'static str, event: Event| {
        button(text(name).size(14))
            .style(theme::soft)
            .padding([8, 16])
            .on_press(Message::Account(event))
    };
    let mut content = match &account.session {
        Session::Out => {
            let field = |hint, value, secret, written: fn(String) -> Event| {
                text_input(hint, value)
                    .on_input(move |value| Message::Account(written(value)))
                    .secure(secret)
                    .style(theme::panel_field)
                    .size(14)
                    .padding([8, 14])
            };
            let app = &account.app;
            let ready = !app.id.trim().is_empty() && !app.secret.trim().is_empty();
            let sign_in = main("Iniciar sesión")
                .on_press_maybe(ready.then_some(Message::Account(Event::SignIn)));
            column![
                muted(
                    "Trae tus suscripciones, tus listas y los vídeos que te gustan, y los mantiene al día. Fastube solo puede leerlos, y nunca ve tu contraseña: se escribe en la página de Google."
                ),
                muted(
                    "Necesita una credencial tuya de Google Cloud, de tipo «Aplicación de escritorio», en un proyecto con «YouTube Data API v3» activada."
                ),
                field("ID de cliente", &app.id, false, Event::IdWritten),
                field(
                    "Secreto de cliente",
                    &app.secret,
                    true,
                    Event::SecretWritten
                ),
                row![sign_in, other("Abrir Google Cloud", Event::OpenConsole)].spacing(8),
            ]
        }
        Session::Entering(_) => column![
            name("Termina de entrar en el navegador"),
            muted("Google te preguntará si Fastube puede ver tu cuenta de YouTube."),
            row![other("Cancelar", Event::Cancelled)],
        ],
        Session::In(_) => {
            let status = match account.synced_at {
                _ if account.syncing.is_some() => "Actualizando…".to_owned(),
                Some(at) => {
                    let lists = match account.playlists.len() {
                        1 => "1 lista".to_owned(),
                        total => format!("{total} listas"),
                    };
                    let ago = time_ago(storage::now().saturating_sub(at));
                    format!("{lists}. Actualizado {ago}.")
                }
                None => "Aún no se ha podido leer la cuenta.".to_owned(),
            };
            let again = main("Actualizar").on_press_maybe(
                account
                    .syncing
                    .is_none()
                    .then_some(Message::Account(Event::Sync)),
            );
            column![
                name("Sesión iniciada"),
                line(status).style(theme::muted),
                row![again, other("Cerrar sesión", Event::SignOut)].spacing(8),
                muted("Al cerrar sesión se conservan los canales que ya tienes."),
            ]
        }
    };
    if let Some(problem) = &account.problem {
        content = content.push(line(problem.to_string()).style(text::danger));
    }
    content.spacing(10).into()
}

fn section(content: Element<'_, Message>) -> Element<'_, Message> {
    container(content)
        .style(theme::panel)
        .padding(18)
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

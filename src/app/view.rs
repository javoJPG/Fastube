//! Las pantallas.

use iced::widget::{
    button, center, column, container, grid, mouse_area, opaque, responsive, row, scrollable,
    space, stack, text, text_input,
};
use iced::{Center, Element, Fill, Pixels, Size};

use super::account::Event;
use super::playback::MAX_RELATED;
use super::{
    HOME_VIDEOS, List, Message, More, Playback, Playlist, Results, SEARCH_INPUT, Screen, Source,
    State, playback, recommended, unfinished,
};
use crate::models::{Saved, Video, time_ago};
use crate::storage;
use crate::ui::icon;
use crate::ui::player_bar::{options, player_bar, queue_bar};
use crate::ui::settings::settings;
use crate::ui::sidebar::sidebar;
use crate::ui::styles::styles;
use crate::ui::suggestions::suggestions;
use crate::ui::video_card::{self, Card, list_card, video_card};
use crate::ui::video_grid::{LIST, scrolled, video_grid};
use crate::ui::watch::{self, Row, Watch};
use crate::ui::{SCROLLBAR, face, one_line, theme};

const PADDING: f32 = 20.0;
const TOP: f32 = 64.0;
const HEADER: f32 = 44.0;
const BACK: f32 = 36.0;
const SEARCH_WIDTH: f32 = 560.0;

pub fn view(state: &State) -> Element<'_, Message> {
    if state.fullscreen
        && let Some(playback) = &state.playback
    {
        return container(video(state, playback))
            .style(theme::screen)
            .width(Fill)
            .height(Fill)
            .into();
    }

    let main = match state.screen {
        Screen::Home => home_screen(state),
        Screen::Search => search_screen(state),
        Screen::News => news_screen(state),
        Screen::Channel => channel_screen(state),
        Screen::Playlists => playlists_screen(state),
        Screen::List => list_screen(state),
        Screen::Favorites => favorites_screen(state),
        Screen::History => history_screen(state),
        Screen::Styles => screen(
            title(Screen::Styles, None),
            inset(styles(&state.config.style)),
        ),
        Screen::Settings => screen(
            title(Screen::Settings, None),
            inset(settings(&state.config, &state.programs, &state.account)),
        ),
        Screen::Watch => watch_screen(state),
    };
    // Nada puede dibujarse sobre el vídeo: allí las sugerencias lo empujan.
    let push = state.screen == Screen::Watch && state.shows_video();
    let list = || container(suggestions(&state.suggestions)).max_width(SEARCH_WIDTH);
    let below: Element<'_, Message> = if push && !state.suggestions.is_empty() {
        container(list()).padding(under_search(12.0)).into()
    } else {
        space().into()
    };
    let above: Element<'_, Message> = if push || state.suggestions.is_empty() {
        space().into()
    } else {
        let outside = container(opaque(list()))
            .padding(under_search(0.0))
            .width(Fill)
            .height(Fill);
        column![
            space().height(TOP - 6.0),
            // Pulsar fuera de la lista la cierra.
            mouse_area(outside).on_press(Message::SuggestionsDismissed)
        ]
        .into()
    };
    // Las capas existen siempre: si no, el campo perdería el foco.
    let page = stack![column![top(state), below, main], above];
    let light = state
        .playback
        .as_ref()
        .filter(|_| state.screen == Screen::Watch && state.config.style.glow)
        .and_then(|playback| playback.light);
    let page = container(page)
        .style(move |theme| theme::glow(theme, light))
        .width(Fill)
        .height(Fill);

    let channel = state
        .channel
        .as_ref()
        .filter(|_| state.screen == Screen::Channel);
    let small = state
        .playback
        .as_ref()
        .filter(|_| state.screen != Screen::Watch)
        .map(|playback| small_video(state, playback));
    let side = sidebar(
        state.screen,
        state.subscriptions.items(),
        |id| state.faces.get(Some(id)),
        channel,
        small,
    );

    let mut content = column![row![side, page].height(Fill)];
    if !state.notices.is_empty() {
        content = content.push(notices(&state.notices));
    }
    if let Some(playback) = &state.playback {
        if state.show_options {
            let panel = options(playback, &state.config, state.speed.0);
            content = content.push(container(panel).padding([8.0, PADDING]));
        }
        content = content.push(player_bar(
            playback,
            state.screen,
            &state.config,
            state.next_video().is_some(),
            state.show_options,
        ));
    } else if !state.session.queue.is_empty() {
        content = content.push(queue_bar(&state.session.queue));
    }
    content.into()
}

/// Alinea la lista de sugerencias con el campo de búsqueda.
fn under_search(bottom: f32) -> iced::Padding {
    iced::Padding {
        top: 0.0,
        right: PADDING,
        bottom,
        left: PADDING + BACK + 10.0,
    }
}

/// Volver, buscar y los avisos breves.
fn top(state: &State) -> Element<'_, Message> {
    let back = button(icon::icon(icon::BACK, 16.0).center())
        .style(|theme, status| theme::icon(theme, status, false))
        .padding(0)
        .width(BACK)
        .height(BACK)
        .on_press_maybe((!state.trail.is_empty()).then_some(Message::Back));
    let search = text_input("Buscar o pegar un enlace", &state.query)
        .id(SEARCH_INPUT)
        .on_input(Message::QueryChanged)
        .on_submit(Message::Search)
        .icon(text_input::Icon {
            font: theme::ICONS,
            code_point: icon::SEARCH,
            size: Some(Pixels(14.0)),
            spacing: 12.0,
            side: text_input::Side::Left,
        })
        .style(theme::field)
        .size(15)
        .padding([10, 18]);
    let toast: Element<'_, Message> = match &state.toast {
        Some((notice, _)) => container(text(notice).size(14))
            .style(theme::toast)
            .padding([8, 16])
            .into(),
        None => space().into(),
    };
    row![
        back,
        container(search).max_width(SEARCH_WIDTH),
        space().width(Fill),
        toast
    ]
    .spacing(10)
    .padding([0.0, PADDING])
    .height(TOP)
    .align_y(Center)
    .into()
}

fn notices(notices: &[String]) -> Element<'_, Message> {
    let notice = row![
        text(notices.join("\n"))
            .size(14)
            .wrapping(text::Wrapping::WordOrGlyph)
            .width(Fill),
        button(text("Entendido").size(14))
            .style(theme::soft)
            .padding([8, 16])
            .on_press(Message::NoticeClosed),
    ];
    let panel = container(notice.spacing(16).align_y(Center))
        .style(theme::panel)
        .padding(14)
        .width(Fill);
    container(panel).padding([8.0, PADDING]).into()
}

/// El vídeo, o su miniatura si aún no se ve.
fn video<'a>(state: &'a State, playback: &'a Playback) -> Element<'a, Message> {
    let picture = state.thumbnails.ready.peek(&playback.video.id);
    watch::picture(playback, surface_number(state), picture)
}

fn surface_number(state: &State) -> Option<u64> {
    state.shows_video().then_some(state.video.epoch)
}

/// El de la barra lateral, que lleva a la pantalla del vídeo.
fn small_video<'a>(state: &'a State, playback: &'a Playback) -> Element<'a, Message> {
    let video = video(state, playback);
    if state.shows_video() {
        return video;
    }
    mouse_area(video)
        .on_press(Message::Show(Screen::Watch))
        .into()
}

fn watch_screen(state: &State) -> Element<'_, Message> {
    let Some(playback) = &state.playback else {
        return hint("Elige un vídeo para verlo aquí.");
    };
    let row = |video| Row {
        video,
        picture: state.thumbnails.ready.peek(&video.id),
    };
    let queued = |video: &&Video| !state.session.queue.iter().any(|q| q.id == video.id);
    watch::watch(Watch {
        playback,
        video: surface_number(state),
        picture: state.thumbnails.ready.peek(&playback.video.id),
        face: state.faces.get(playback.video.channel_id.as_ref()),
        favorite: state.favorites.contains(&playback.video.id),
        subscribed: playback
            .video
            .channel_id
            .as_ref()
            .map(|id| state.subscriptions.contains(id)),
        queue: state.session.queue.iter().map(row).collect(),
        related: state
            .related
            .iter()
            .filter(queued)
            .take(MAX_RELATED)
            .map(row)
            .collect(),
        autoplay: state.goes_on(),
    })
}

fn home_screen(state: &State) -> Element<'_, Message> {
    let empty = state.news.videos().is_empty()
        && state.news.task.is_none()
        && state.recommended.videos().is_empty()
        && state.recommended.task.is_none()
        && state.mixes.lists().is_empty()
        && state.favorites.items().is_empty()
        && unfinished(state).next().is_none();
    if empty {
        return welcome(state);
    }
    container(responsive(move |size| home(state, size)))
        .padding(iced::Padding {
            left: PADDING - video_card::PADDING,
            ..iced::Padding::ZERO
        })
        .into()
}

fn home<'a>(state: &'a State, size: Size) -> Element<'a, Message> {
    let min_width = state.config.style.cards.min_width();
    let (columns, width, height) = video_card::layout(size.width - SCROLLBAR, min_width);
    let size = (columns, width, height);
    let videos = |rows: usize, cards: Vec<Card<'a>>| {
        let cards = cards.into_iter().take(columns * rows);
        cards.map(|card| video_card(card, width)).collect()
    };

    let mut content = column![].spacing(18);
    let now = storage::now();
    let resume: Vec<_> = unfinished(state)
        .map(|saved| {
            let seen = time_ago(now.saturating_sub(saved.at));
            card(state, &saved.video, format!("Visto {seen}"))
        })
        .collect();
    if !resume.is_empty() {
        content = content.push(shelf(
            "Seguir viendo",
            Some(Screen::History),
            size,
            videos(1, resume),
        ));
    }
    let mixes: Vec<_> = state.mixes.lists().iter().take(columns).collect();
    if !mixes.is_empty() {
        let cards = list_cards(state, mixes, width);
        content = content.push(shelf("Mixes para ti", Some(Screen::Playlists), size, cards));
    }
    let related: Vec<_> = recommended(state)
        .map(|video| card(state, video, video.details()))
        .collect();
    if !related.is_empty() {
        content = content.push(shelf("Según tus búsquedas", None, size, videos(2, related)));
    } else if state.recommended.task.is_some() {
        let loading = text("Buscando vídeos para ti…").style(theme::muted);
        content = content.push(container(loading).padding(video_card::PADDING));
    }
    if !state.session.searches.is_empty() {
        content = content
            .push(container(searches(&state.session.searches)).padding([0.0, video_card::PADDING]));
    }
    let news: Vec<_> = state
        .news
        .videos()
        .iter()
        .take(HOME_VIDEOS)
        .map(|video| card(state, video, video.details()))
        .collect();
    if !news.is_empty() {
        content = content.push(shelf(
            "Lo nuevo de tus canales",
            Some(Screen::News),
            size,
            videos(2, news),
        ));
    } else if state.news.task.is_some() {
        let loading = text("Cargando lo nuevo de tus canales…").style(theme::muted);
        content = content.push(container(loading).padding(video_card::PADDING));
    }
    let favorites: Vec<_> = state
        .favorites
        .items()
        .iter()
        .take(HOME_VIDEOS)
        .map(|saved| card(state, &saved.video, saved.video.details()))
        .collect();
    if !favorites.is_empty() {
        content = content.push(shelf(
            "Favoritos",
            Some(Screen::Favorites),
            size,
            videos(1, favorites),
        ));
    }
    content = content.push(space().height(8));
    scrollable(content)
        .id(LIST)
        .on_scroll(scrolled)
        .style(theme::scroll)
        .height(Fill)
        .spacing(8)
        .into()
}

/// Un apartado con su título; `size` son las columnas, y el tamaño de las tarjetas.
fn shelf<'a>(
    name: &'a str,
    more: Option<Screen>,
    (columns, width, height): (usize, f32, f32),
    cards: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut head = row![text(name).font(theme::TITLE).size(21), space().width(Fill)]
        .align_y(Center)
        .height(HEADER);
    if let Some(screen) = more {
        head = head.push(
            button(text("Ver todo").size(14))
                .style(theme::link)
                .on_press(Message::Show(screen)),
        );
    }
    column![
        container(head).padding([0.0, video_card::PADDING]),
        grid(cards)
            .columns(columns)
            .spacing(video_card::GAP)
            .height(grid::aspect_ratio(width, height)),
    ]
    .into()
}

fn list_cards<'a>(
    state: &'a State,
    lists: impl IntoIterator<Item = &'a Playlist>,
    width: f32,
) -> Vec<Element<'a, Message>> {
    let moving = state.scroll.moving.is_some();
    let card = |list: &'a Playlist| {
        let cover = list.cover.as_ref();
        let picture = cover.and_then(|video| state.thumbnails.ready.peek(&video.id));
        list_card(list, picture, moving, width)
    };
    lists.into_iter().map(card).collect()
}

fn playlists_screen(state: &State) -> Element<'_, Message> {
    let account = &state.account;
    let mut header = row![title(Screen::Playlists, None)]
        .spacing(8)
        .align_y(Center);
    if account.syncing.is_some() || state.mixes.task.is_some() {
        header = header.push(text("Actualizando…").size(14).style(theme::muted));
    } else if account.is_in() {
        header = header.push(
            button(text("Actualizar").size(14))
                .style(theme::soft)
                .padding([8, 16])
                .on_press(Message::Account(Event::Sync)),
        );
    }
    let content = container(responsive(move |size| playlists(state, size)));
    screen(header.height(HEADER).into(), content.into())
}

fn playlists(state: &State, size: Size) -> Element<'_, Message> {
    let min_width = state.config.style.cards.min_width();
    let (columns, width, height) = video_card::layout(size.width - SCROLLBAR, min_width);
    let size = (columns, width, height);
    let account = &state.account;
    let note = |content| text(content).size(14).style(theme::muted);
    let inside = |content| container(content).padding([0.0, video_card::PADDING]);

    let mut content = column![].spacing(18);
    if let Some(problem) = &account.problem {
        let problem = text(problem.to_string()).size(14).style(text::danger);
        content = content.push(inside(problem));
    }
    if !account.playlists.is_empty() {
        let cards = list_cards(state, &account.playlists, width);
        content = content.push(shelf("Tus listas", None, size, cards));
    } else if !account.is_in() {
        let settings = button(text("Ir a Ajustes").size(14))
            .style(theme::soft)
            .padding([8, 16])
            .on_press(Message::Show(Screen::Settings));
        let invitation = row![
            note("Inicia sesión con Google para ver aquí las listas de tu cuenta."),
            settings
        ];
        let invitation = invitation.spacing(16).align_y(Center);
        content = content.push(container(invitation).padding([0.0, video_card::PADDING]));
    } else if account.synced_at.is_some() {
        content = content.push(inside(note("Tu cuenta no tiene listas.")));
    }
    let mixes = state.mixes.lists();
    if !mixes.is_empty() {
        let cards = list_cards(state, mixes, width);
        content = content.push(shelf("Mixes para ti", None, size, cards));
    } else if state.mixes.task.is_some() {
        content = content.push(inside(note("Buscando mixes para ti…")));
    } else {
        content = content.push(inside(note(
            "Cuando veas o guardes vídeos de música, aquí saldrán mixes parecidos.",
        )));
    }
    scrollable(content.push(space().height(8)))
        .id(LIST)
        .on_scroll(scrolled)
        .style(theme::scroll)
        .height(Fill)
        .spacing(8)
        .into()
}

fn list_screen(state: &State) -> Element<'_, Message> {
    let Some(list) = &state.list else {
        return hint("Elige una lista.");
    };
    let full =
        matches!(&state.list_videos.results, Results::Loaded(list) if !list.videos.is_empty());
    let play = button(
        row![icon::icon(icon::PLAY, 13.0), text("Reproducir").size(14)]
            .spacing(8)
            .align_y(Center),
    );
    let names = column![
        one_line(&list.title, 23.0).font(theme::TITLE),
        one_line(&list.details, 13.0).style(theme::muted)
    ];
    let header = row![
        names.width(Fill),
        play.style(theme::primary)
            .padding([8, 16])
            .on_press_maybe(full.then_some(Message::PlayAll)),
    ]
    .spacing(10)
    .height(HEADER + 8.0)
    .align_y(Center);
    screen(header.into(), results(state, Source::List))
}

fn searches(searches: &[String]) -> Element<'_, Message> {
    let chips = searches.iter().map(|query| {
        let content = row![
            icon::icon(icon::SEARCH, 12.0).style(theme::muted),
            text(query).size(14)
        ];
        button(content.spacing(8).align_y(Center))
            .style(theme::soft)
            .padding([7, 14])
            .on_press_with(|| Message::RepeatSearch(query.clone()))
            .into()
    });
    let clear = button(text("Olvidar búsquedas").size(13))
        .style(theme::link)
        .padding([7, 8])
        .on_press(Message::ClearSearches)
        .into();
    row(chips.chain([clear])).spacing(8).wrap().into()
}

/// La primera vez no hay nada que enseñar.
fn welcome(state: &State) -> Element<'_, Message> {
    let mut content = column![
        icon::icon(icon::PLAY, 54.0).style(theme::accent),
        text("¿Qué vemos hoy?").font(theme::TITLE).size(38),
        text("Busca un vídeo o pega un enlace de YouTube. Lo que dejes a medias, tus canales y tus favoritos aparecerán aquí.")
            .style(theme::muted)
            .center(),
    ]
    .spacing(16)
    .max_width(520)
    .align_x(Center);
    if !state.session.searches.is_empty() {
        content = content.push(searches(&state.session.searches));
    }
    center(content).padding(PADDING).into()
}

fn search_screen(state: &State) -> Element<'_, Message> {
    let query = text(&state.submitted).size(15).style(theme::muted);
    let header = row![name(Screen::Search.name()), query]
        .spacing(12)
        .height(HEADER)
        .align_y(Center);
    screen(header.into(), results(state, Source::Search))
}

fn channel_screen(state: &State) -> Element<'_, Message> {
    let Some(channel) = &state.channel else {
        return hint("Elige un canal.");
    };
    let subscribe = if state.subscriptions.contains(&channel.id) {
        button(text("Cancelar suscripción").size(14)).style(theme::soft)
    } else {
        button(text("Suscribirse").size(14)).style(theme::primary)
    };
    let header = row![
        face(&channel.name, state.faces.get(Some(&channel.id)), 40.0),
        one_line(&channel.name, 25.0).font(theme::TITLE).width(Fill),
        subscribe
            .padding([8, 16])
            .on_press_with(|| Message::ToggleSubscription(channel.clone())),
    ]
    .spacing(12)
    .height(HEADER)
    .align_y(Center);
    screen(header.into(), results(state, Source::Channel))
}

fn news_screen(state: &State) -> Element<'_, Message> {
    let videos = state.news.videos();
    let subscriptions = state.subscriptions.items();
    let loading = state.news.task.is_some();
    let mut header = row![title(Screen::News, Some(videos.len()))]
        .spacing(8)
        .align_y(Center);
    if loading {
        header = header.push(text("Actualizando…").size(14).style(theme::muted));
    } else if !subscriptions.is_empty() {
        header = header.push(
            button(text("Actualizar").size(14))
                .style(theme::soft)
                .padding([8, 16])
                .on_press(Message::RefreshNews(true)),
        );
    }
    let header = header.height(HEADER).into();

    let problem = state.news.problem(subscriptions).map(|problem| {
        row![
            text(problem).size(14).style(text::danger).width(Fill),
            button(text("Reintentar").size(14))
                .style(theme::soft)
                .padding([8, 16])
                .on_press_maybe((!loading).then_some(Message::RefreshNews(false))),
        ]
        .spacing(16)
        .align_y(Center)
    });
    let content = if subscriptions.is_empty() {
        hint("Suscríbete a un canal desde su página para ver aquí sus vídeos.")
    } else if !videos.is_empty() {
        video_grid(
            videos.len(),
            state.scroll.offset,
            state.config.style.cards.min_width(),
            |index| card(state, &videos[index], videos[index].details()),
            || space().height(8).into(),
        )
    } else if loading {
        hint("Cargando novedades…")
    } else if problem.is_some() {
        space().height(Fill).into()
    } else {
        hint("Tus canales no tienen vídeos.")
    };
    let content = match problem {
        Some(problem) => column![problem, content].spacing(12).into(),
        None => content,
    };
    screen(header, content)
}

fn favorites_screen(state: &State) -> Element<'_, Message> {
    let items = state.favorites.items();
    let content = if items.is_empty() {
        hint("Pulsa la estrella de un vídeo para guardarlo aquí.")
    } else {
        saved_grid(state, items, "Guardado")
    };
    screen(title(Screen::Favorites, Some(items.len())), content)
}

fn history_screen(state: &State) -> Element<'_, Message> {
    let total = state.history.items().len();
    let mut header = row![title(Screen::History, Some(total))]
        .spacing(8)
        .align_y(Center);
    if state.confirm_clear {
        header = header
            .push(text("¿Borrar todo el historial? No se puede deshacer.").size(14))
            .push(
                button(text("Borrar todo").size(14))
                    .style(theme::danger)
                    .padding([8, 16])
                    .on_press(Message::ClearHistory),
            )
            .push(
                button(text("Cancelar").size(14))
                    .style(theme::soft)
                    .padding([8, 16])
                    .on_press(Message::AskClearHistory(false)),
            );
    } else if total > 0 {
        header = header.push(
            button(text("Borrar historial").size(14))
                .style(theme::soft)
                .padding([8, 16])
                .on_press(Message::AskClearHistory(true)),
        );
    }
    let content = if total == 0 {
        hint("Los vídeos que veas aparecerán aquí.")
    } else {
        saved_grid(state, state.history.items(), "Visto")
    };
    screen(header.height(HEADER).into(), content)
}

/// Las tarjetas tienen su propio margen, así que el de la página es menor.
fn screen<'a>(header: Element<'a, Message>, content: Element<'a, Message>) -> Element<'a, Message> {
    let inner = video_card::PADDING;
    let header = container(header).padding(iced::Padding {
        top: 0.0,
        right: inner + SCROLLBAR,
        bottom: 0.0,
        left: inner,
    });
    column![header, content]
        .spacing(8)
        .padding(iced::Padding {
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
            left: PADDING - inner,
        })
        .into()
}

/// Lo que no son tarjetas se alinea con el título.
fn inset(content: Element<'_, Message>) -> Element<'_, Message> {
    container(content)
        .padding(iced::Padding {
            left: video_card::PADDING,
            ..iced::Padding::ZERO
        })
        .into()
}

fn name(content: &str) -> iced::widget::Text<'_> {
    text(content).font(theme::TITLE).size(27)
}

fn title<'a>(screen: Screen, total: Option<usize>) -> Element<'a, Message> {
    let mut content = row![name(screen.name())].spacing(12).align_y(Center);
    if let Some(total) = total {
        content = content.push(text(total.to_string()).size(15).style(theme::muted));
    }
    content.push(space().width(Fill)).height(HEADER).into()
}

fn hint<'a>(content: impl text::IntoFragment<'a>) -> Element<'a, Message> {
    center(text(content).style(theme::muted).center())
        .padding(PADDING)
        .into()
}

fn saved_grid<'a>(state: &'a State, items: &'a [Saved], verb: &'a str) -> Element<'a, Message> {
    let now = storage::now();
    video_grid(
        items.len(),
        state.scroll.offset,
        state.config.style.cards.min_width(),
        move |index| {
            let saved = &items[index];
            let details = format!("{verb} {}", time_ago(now.saturating_sub(saved.at)));
            card(state, &saved.video, details)
        },
        || space().height(8).into(),
    )
}

fn card<'a>(state: &'a State, video: &'a Video, details: String) -> Card<'a> {
    Card {
        video,
        thumbnail: state.thumbnails.ready.peek(&video.id),
        face: state.faces.get(video.channel_id.as_ref()),
        details,
        favorite: state.favorites.contains(&video.id),
        queued: state.session.queue.iter().any(|q| q.id == video.id),
        playing: playback::is_playing(state, &video.id),
        progress: state.progress.get(&video.id).copied(),
        removable: state.screen == Screen::History,
        moving: state.scroll.moving.is_some(),
    }
}

fn results(state: &State, source: Source) -> Element<'_, Message> {
    let listing = match source {
        Source::Search => &state.search,
        Source::Channel => &state.channel_videos,
        Source::List => &state.list_videos,
    };
    match (&listing.results, source) {
        (Results::Idle, _) => hint("Busca un vídeo para empezar."),
        (Results::Loading, Source::Search) => hint(format!("Buscando «{}»…", state.submitted)),
        (Results::Loading, _) => hint("Cargando vídeos…"),
        (Results::Failed(error), _) => center(
            column![
                text(error.to_string()).center(),
                button("Reintentar")
                    .style(theme::primary)
                    .padding([8, 18])
                    .on_press(Message::Retry(source)),
            ]
            .spacing(14)
            .align_x(Center),
        )
        .into(),
        (Results::Loaded(list), _) if !list.videos.is_empty() => video_grid(
            list.videos.len(),
            state.scroll.offset,
            state.config.style.cards.min_width(),
            |index| card(state, &list.videos[index], list.videos[index].details()),
            move || load_more_footer(list, source),
        ),
        (Results::Loaded(_), Source::Search) => {
            hint(format!("Sin resultados para «{}».", state.submitted))
        }
        (Results::Loaded(_), Source::Channel) => hint("Este canal no tiene vídeos."),
        (Results::Loaded(_), Source::List) => hint("Esta lista no tiene vídeos."),
    }
}

fn load_more_footer(list: &List, source: Source) -> Element<'_, Message> {
    let more = |name| {
        button(text(name).size(14))
            .style(theme::soft)
            .padding([10, 22])
            .on_press(Message::LoadMore(source))
    };
    let content: Element<'_, Message> = match &list.more {
        _ if list.next.is_none() => text("No hay más vídeos.").style(theme::muted).into(),
        More::Idle => more("Cargar más").into(),
        More::Loading => text("Cargando más…").style(theme::muted).into(),
        More::Failed(error) => column![
            text(error.to_string()).center().style(text::danger),
            more("Reintentar"),
        ]
        .spacing(8)
        .align_x(Center)
        .into(),
    };
    container(content).center_x(Fill).padding(16).into()
}

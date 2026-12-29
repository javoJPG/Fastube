//! Lo que se está viendo: `mpv`, la cola y dónde se dejó cada vídeo.

use std::time::{Duration, Instant};

use iced::futures::channel::mpsc::{UnboundedSender, unbounded};
use iced::{Color, Rectangle, Task, task, window};

use super::{
    Message, Screen, State, back, faces, playlists, save, save_config, save_session, show, videos,
};
use crate::error::Error;
use crate::models::{Saved, Video, VideoId};
use crate::services::native::{self, Host};
use crate::services::player::{self, Command, Input, Load, Setup, Track};
use crate::services::thumbnails;
use crate::storage;

/// Dos clics más juntos son un doble clic.
const DOUBLE_CLICK: Duration = Duration::from_millis(350);
/// Segundos de vídeo entre dos anotaciones de por dónde va.
const REMEMBER_EVERY: u32 = 30;
/// Vídeos que se ofrecen además de los de la cola.
pub const MAX_RELATED: usize = 30;

pub struct Player {
    pub commands: UnboundedSender<Command>,
    _task: task::Handle,
}

pub struct Playback {
    pub video: Video,
    pub load: u64,
    /// Segundo en el que se pidió empezar.
    pub start: u32,
    pub state: PlaybackState,
    /// Segundo elegido mientras se arrastra la barra de progreso.
    pub seeking: Option<u32>,
    pub tracks: Vec<Track>,
    /// Subtítulos que se ven.
    pub track: Option<i64>,
    /// Ya se han puesto los subtítulos de costumbre.
    usual_track: bool,
    /// Último segundo anotado en el historial.
    remembered: u32,
    /// Color de la miniatura.
    pub light: Option<Color>,
}

pub enum PlaybackState {
    Opening,
    Playing(player::Status),
    Failed(Error),
}

/// La ventana hija donde se dibuja el vídeo.
#[derive(Default)]
pub struct VideoWindow {
    pub host: Option<Host>,
    pub visible: bool,
    /// Cambia cada vez que hay que volver a colocarla.
    pub epoch: u64,
}

impl State {
    pub(super) fn playing(&mut self) -> Option<&mut player::Status> {
        match &mut self.playback.as_mut()?.state {
            PlaybackState::Playing(status) => Some(status),
            _ => None,
        }
    }

    /// Devuelve `false` si no hay ningún `mpv` que pueda recibirla.
    pub(super) fn tell(&self, command: Command) -> bool {
        self.player
            .as_ref()
            .is_some_and(|player| player.commands.unbounded_send(command).is_ok())
    }

    /// El vídeo se dibuja dentro de Fastube.
    pub(super) fn shows_video(&self) -> bool {
        self.video.host.is_some()
            && matches!(&self.playback, Some(p) if matches!(p.state, PlaybackState::Playing(_)))
    }

    /// Lo que vendrá después del vídeo actual.
    pub(super) fn next_video(&self) -> Option<&Video> {
        let queued = self.session.queue.front();
        queued.or_else(|| self.related.first().filter(|_| self.goes_on()))
    }

    /// Al acabar el vídeo sigue con el de después.
    pub(super) fn goes_on(&self) -> bool {
        self.config.autoplay || self.following.is_some()
    }
}

/// Elegido por el usuario: sigue por donde se dejó y abre la pantalla del vídeo.
pub fn choose(state: &mut State, video: Video) -> Task<Message> {
    if state.screen != Screen::Watch {
        let shown = videos(state);
        let after = shown.iter().position(|other| other.id == video.id);
        let after = after.map_or(0, |index| index + 1);
        // Una lista se ve entera; de lo demás bastan unos cuantos.
        let list = state.list.as_ref().filter(|_| state.screen == Screen::List);
        let most = list.map_or(MAX_RELATED, |_| usize::MAX);
        let following = list.map(|list| list.id.clone());
        state.related = shown[after..]
            .iter()
            .take(most)
            .map(|video| (*video).clone())
            .collect();
        state.following = following;
    }
    let opened = play_from_last(state, video);
    let shown = show(state, Screen::Watch);
    Task::batch([opened, shown, playlists::keep_going(state)])
}

fn play_from_last(state: &mut State, video: Video) -> Task<Message> {
    let start = state.history.get(&video.id).and_then(Saved::resume);
    play(state, video, start.unwrap_or(0))
}

/// Reproduce el vídeo en el `mpv` abierto, o abre uno.
pub fn play(state: &mut State, video: Video, start: u32) -> Task<Message> {
    let remembered = remember(state);
    if let Some(index) = state.related.iter().position(|other| other.id == video.id) {
        state.related.drain(..=index);
    }
    state.load_id += 1;
    let load = Load::new(state.load_id, &video, state.config.quality, start);
    let picture = state.thumbnails.ready.peek(&video.id);
    state.playback = Some(Playback {
        light: picture.and_then(thumbnails::main_color),
        video,
        load: state.load_id,
        start,
        state: PlaybackState::Opening,
        seeking: None,
        tracks: Vec::new(),
        track: None,
        usual_track: false,
        remembered: start,
    });
    let channel = state
        .playback
        .as_ref()
        .and_then(|p| p.video.channel_id.clone());
    let face = channel.map_or_else(Task::none, |id| faces::load(state, id));
    let remembered = Task::batch([remembered, face]);
    let load = Command::Load(load);
    if state.tell(load.clone()) {
        return remembered;
    }
    let (commands, receiver) = unbounded();
    // El otro extremo está justo encima: no puede fallar.
    let _ = commands.unbounded_send(load);
    let _ = commands.unbounded_send(Command::Speed(state.speed.0));
    if state.fullscreen {
        let _ = commands.unbounded_send(Command::Controls(true));
    }
    state.player_id += 1;
    let id = state.player_id;
    let setup = Setup {
        host: state.video.host,
        volume: state.config.volume,
        muted: state.config.muted,
    };
    let (task, handle) = Task::run(
        player::open(receiver, state.resolver.clone(), setup),
        move |event| Message::Player(id, event),
    )
    .abortable();
    state.player = Some(Player {
        commands,
        _task: handle.abort_on_drop(),
    });
    Task::batch([remembered, task])
}

/// Si hay vídeos a la vista, adelanta el arranque de `yt-dlp`.
pub fn prepare_player(state: &State) -> Task<Message> {
    if videos(state).is_empty() {
        return Task::none();
    }
    Task::future(state.resolver.clone().warm(state.config.quality)).discard()
}

/// Consulta el siguiente vídeo mientras se ve el actual.
pub fn prepare_next(state: &mut State) -> Task<Message> {
    if state.playing().is_none() {
        return Task::none();
    }
    let quality = state.config.quality;
    let resolver = state.resolver.clone();
    match state.next_video() {
        Some(video) if video.duration_s.is_some() => {
            Task::future(resolver.resolve(video.id.clone(), quality)).discard()
        }
        _ => Task::none(),
    }
}

/// Pasa al siguiente, si lo hay.
pub fn play_next(state: &mut State) -> Task<Message> {
    let Some(video) = state.next_video().cloned() else {
        return Task::none();
    };
    state.session.queue.retain(|queued| queued.id != video.id);
    let saved = save_session(state);
    let opened = play_from_last(state, video);
    Task::batch([saved, opened, playlists::keep_going(state)])
}

/// Deja de ver el vídeo. La cola se conserva.
pub fn close(state: &mut State) -> Task<Message> {
    let remembered = remember(state);
    state.player = None;
    state.playback = None;
    state.show_options = false;
    let left = if state.screen == Screen::Watch {
        back(state)
    } else {
        Task::none()
    };
    Task::batch([remembered, left])
}

/// Anota en el historial por dónde va el vídeo.
pub fn remember(state: &mut State) -> Task<Message> {
    let Some(Playback {
        video,
        state: PlaybackState::Playing(status),
        remembered,
        ..
    }) = &mut state.playback
    else {
        return Task::none();
    };
    // En un directo no hay a dónde volver.
    if status.duration.is_none() || status.position == *remembered {
        return Task::none();
    }
    *remembered = status.position;
    let position = Some(status.position);
    state
        .history
        .edit(&video.id, |saved| saved.position = position);
    state.update_progress();
    save(&state.history)
}

pub fn player_event(state: &mut State, event: player::Event) -> Task<Message> {
    let Some(playback) = &mut state.playback else {
        return Task::none();
    };
    match event {
        player::Event::Playing(load) if load == playback.load => {
            playback.state = PlaybackState::Playing(player::Status {
                position: playback.start,
                ..player::Status::default()
            });
            let mut saved = Saved::new(&playback.video, storage::now());
            saved.position = Some(playback.start);
            state.history.put(saved);
            state.update_progress();
            Task::batch([save(&state.history), prepare_next(state)])
        }
        player::Event::Status(load, status) if load == playback.load => {
            playback.state = PlaybackState::Playing(status);
            if status.position.abs_diff(playback.remembered) >= REMEMBER_EVERY {
                remember(state)
            } else {
                Task::none()
            }
        }
        player::Event::Ended(load, Ok(())) if load == playback.load => {
            if let PlaybackState::Playing(status) = &mut playback.state {
                status.position = status.duration.unwrap_or(status.position);
            }
            if state.next_video().is_some() {
                play_next(state)
            } else {
                close(state)
            }
        }
        player::Event::Ended(load, Err(error)) if load == playback.load => {
            let remembered = remember(state);
            state.player = None;
            if let Some(playback) = &mut state.playback {
                playback.state = PlaybackState::Failed(error);
            }
            remembered
        }
        player::Event::Closed(Ok(())) => close(state),
        player::Event::Closed(Err(error)) => {
            let remembered = remember(state);
            state.player = None;
            if let Some(playback) = &mut state.playback {
                playback.state = PlaybackState::Failed(error);
            }
            remembered
        }
        player::Event::Volume(volume, muted) => {
            state.config.volume = volume;
            state.config.muted = muted;
            // Se escribirá al cerrar o con el próximo ajuste.
            state.config_file.put(state.config.clone());
            Task::none()
        }
        player::Event::Tracks(load, tracks, chosen) if load == playback.load => {
            playback.tracks = tracks;
            playback.track = chosen;
            let usual = state.config.subtitles.as_deref();
            let usual = playback
                .tracks
                .iter()
                .find(|track| Some(track.language.as_str()) == usual);
            if let Some(track) = usual
                && !playback.usual_track
            {
                playback.usual_track = true;
                playback.track = Some(track.id);
                let track = playback.track;
                state.tell(Command::Subtitles(track));
            }
            Task::none()
        }
        player::Event::Input(input) => on_input(state, input),
        // De un vídeo anterior.
        _ => Task::none(),
    }
}

fn on_input(state: &mut State, input: Input) -> Task<Message> {
    match input {
        Input::Click => press(state),
        Input::Fullscreen => set_fullscreen(state, !state.fullscreen),
        Input::Escape => escape(state),
        Input::Next => play_next(state),
        Input::Subtitles => toggle_subtitles(state),
        Input::Close => close(state),
    }
}

/// Un clic en el vídeo: en pequeño lo agranda y en grande lo pausa. Con dos,
/// pantalla completa.
pub fn press(state: &mut State) -> Task<Message> {
    if state.screen != Screen::Watch && !state.fullscreen {
        return show(state, Screen::Watch);
    }
    let double = state
        .clicked
        .replace(Instant::now())
        .is_some_and(|before| before.elapsed() < DOUBLE_CLICK);
    // El segundo clic deshace la pausa del primero.
    toggle_pause(state);
    if double {
        state.clicked = None;
        return set_fullscreen(state, !state.fullscreen);
    }
    Task::none()
}

/// Cierra lo último que se abrió.
pub fn escape(state: &mut State) -> Task<Message> {
    if state.fullscreen {
        set_fullscreen(state, false)
    } else if state.show_options {
        state.show_options = false;
        Task::none()
    } else if state.screen == Screen::Watch {
        back(state)
    } else {
        Task::none()
    }
}

pub fn toggle_pause(state: &mut State) {
    if let Some(status) = state.playing() {
        status.paused = !status.paused;
        let paused = status.paused;
        state.tell(Command::Pause(paused));
    }
}

/// Sin esperar a `mpv`, para que la barra no vuelva atrás.
pub fn seek(state: &mut State, second: u32) {
    if let Some(status) = state.playing() {
        let second = status.duration.map_or(second, |end| second.min(end));
        status.position = second;
        state.tell(Command::Seek(second));
    }
}

pub fn set_volume(state: &mut State, volume: u8) {
    state.config.volume = volume.min(100);
    state.config.muted = false;
    state.config_file.put(state.config.clone());
    state.tell(Command::Mute(false));
    state.tell(Command::Volume(state.config.volume));
}

pub fn toggle_mute(state: &mut State) {
    state.config.muted = !state.config.muted;
    state.config_file.put(state.config.clone());
    state.tell(Command::Mute(state.config.muted));
}

pub fn choose_subtitles(state: &mut State, id: Option<i64>) -> Task<Message> {
    let Some(playback) = &mut state.playback else {
        return Task::none();
    };
    playback.track = id;
    playback.usual_track = true;
    let language = playback
        .tracks
        .iter()
        .find(|track| Some(track.id) == id)
        .map(|track| track.language.clone());
    state.tell(Command::Subtitles(id));
    state.config.subtitles = language;
    save_config(state)
}

/// Los quita, o pone los que más sentido tengan.
pub fn toggle_subtitles(state: &mut State) -> Task<Message> {
    let Some(playback) = &state.playback else {
        return Task::none();
    };
    let starting = |code: &str| {
        let found = playback
            .tracks
            .iter()
            .find(|t| t.language.starts_with(code));
        found.map(|track| track.id)
    };
    let id = match playback.track {
        Some(_) => None,
        None => starting("es")
            .or_else(|| starting("en"))
            .or_else(|| starting("")),
    };
    if id.is_none() && playback.track.is_none() {
        return Task::none();
    }
    choose_subtitles(state, id)
}

pub fn set_fullscreen(state: &mut State, on: bool) -> Task<Message> {
    let Some(window) = state.window else {
        return Task::none();
    };
    if on == state.fullscreen || (on && state.playback.is_none()) {
        return Task::none();
    }
    state.fullscreen = on;
    state.tell(Command::Controls(on));
    let mode = if on {
        window::Mode::Fullscreen
    } else {
        window::Mode::Windowed
    };
    let changed = window::set_mode(window, mode);
    // Al volver, las teclas son otra vez para Fastube.
    let focused = window::run(window, native::take_focus).discard();
    Task::batch([changed, focused])
}

/// Pone el vídeo en el hueco que le ha dejado la interfaz.
pub fn place_video(state: &mut State, area: Rectangle) -> Task<Message> {
    let (Some(host), Some(window)) = (state.video.host, state.window) else {
        return Task::none();
    };
    if !state.shows_video() {
        return Task::none();
    }
    state.video.visible = true;
    let zoom = state.config.style.zoom();
    // A pantalla completa los controles son los de `mpv`.
    let mouse = state.fullscreen;
    window::run(window, move |window| host.place(window, area, zoom, mouse))
        .map(|()| Message::VideoMoved)
}

/// Lo que hay que ajustar después de cualquier cambio.
pub fn follow_video(state: &mut State) -> Task<Message> {
    let mut tasks = Vec::new();
    if state.video.visible && !state.shows_video() {
        state.video.visible = false;
        state.video.epoch += 1;
        if let (Some(host), Some(window)) = (state.video.host, state.window) {
            let hidden = window::run(window, move |_| host.hide());
            tasks.push(hidden.map(|()| Message::VideoMoved));
        }
    }
    let watching = |playback: &Playback| !matches!(playback.state, PlaybackState::Failed(_));
    if state.fullscreen && !state.playback.as_ref().is_some_and(watching) {
        tasks.push(set_fullscreen(state, false));
    }
    if tasks.is_empty() {
        return Task::none();
    }
    Task::batch(tasks)
}

pub fn is_playing(state: &State, id: &VideoId) -> bool {
    state.playback.as_ref().is_some_and(|p| p.video.id == *id)
}

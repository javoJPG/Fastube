use iced::widget::{center, text};
use iced::{Element, Task, Theme};

#[derive(Default)]
struct State;

#[derive(Debug, Clone)]
enum Message {}

pub fn run() -> iced::Result {
    iced::application(State::default, update, view)
        .title("Fastube")
        .theme(Theme::Dark)
        .window_size((1100.0, 720.0))
        .run()
}

fn update(_state: &mut State, message: Message) -> Task<Message> {
    match message {}
}

fn view(_state: &State) -> Element<'_, Message> {
    center(text("Fastube").size(40)).into()
}

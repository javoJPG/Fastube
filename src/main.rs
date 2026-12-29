#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod error;
mod models;
mod services;
mod storage;
mod ui;

fn main() -> iced::Result {
    #[cfg(feature = "medir")]
    if std::env::args().any(|arg| arg == "medir") {
        return app::medir::run();
    }
    app::run()
}

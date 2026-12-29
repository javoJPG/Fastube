#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod error;
mod models;
mod services;

fn main() -> iced::Result {
    app::run()
}

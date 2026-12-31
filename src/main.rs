#![cfg_attr(not(test), windows_subsystem = "windows")]
mod annotation;
mod border;
mod capture;
mod clipboard;
mod demo;
mod fonts;
mod frame;
mod geometry;
mod hotkey;
mod mic;
mod native;
mod ocr;
mod output;
mod scroll;
mod selection;
mod store;
mod ui;
mod video;
mod viewer;
fn main() {
    ui::run();
}

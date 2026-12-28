#![cfg_attr(not(test), windows_subsystem = "windows")]
#![allow(dead_code)]
mod art;mod fonts;mod emoji;
mod io;
mod drop;
mod lang;
mod model;
mod rich;
mod win;
mod shelf;
mod labels;
mod native;
mod prefs;
mod canvas;
mod ui;
mod uia;
mod feedback;
mod app;
fn main() {
    unsafe { app::run() }
}

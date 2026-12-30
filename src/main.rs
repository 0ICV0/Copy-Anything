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
mod labels;mod glass_labels;
mod native;
mod prefs;
mod canvas;
mod ui;
mod uia;
mod glass;mod lens;mod glass_frame;
mod surface;
mod mark_logo;mod feedback;
mod reader;mod app;
fn main() {
    if std::env::args_os().nth(1).is_some_and(|a|a=="--lens-worker"){let _=lens::run_renderer();return}
    unsafe { app::run() }
}

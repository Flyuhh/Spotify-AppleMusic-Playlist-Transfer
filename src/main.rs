#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod backend;
mod demo;
mod look;
mod model;
mod names;
mod picture;
mod plan;
mod token;

use gpui_kit::*;

fn main() {
    let demo = std::env::args().any(|a| a == "--demo");
    gpui_kit::application().with_assets(look::AppAssets).run(move |cx| {
        gpui_kit::init(cx);
        look::apply_theme(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(960.), px(780.)), cx))),
            window_min_size: Some(size(px(640.), px(520.))),
            titlebar: Some(TitlebarOptions { title: Some("Playlist Transfer".into()), ..Default::default() }),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| app::App::new(demo, window, cx)))
            .detach_and_log_err(cx);
        cx.activate(true);
    });
}

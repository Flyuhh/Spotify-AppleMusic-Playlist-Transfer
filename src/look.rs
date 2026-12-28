//! Colours, icons and pictures.

use std::borrow::Cow;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::assets::{Assets, icon_assets};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::theme::{Theme, ThemeConfig, ThemeMode};
use gpui_kit::prelude::*;
use gpui_kit::*;

pub use gpui_kit::assets::IconName;

icon_assets!(
    AppIcons,
    [ArrowLeft, ArrowRight, BookOpen, CircleCheck, ClipboardCopy, ExternalLink, ImageDown, Link, ListMusic, ListOrdered, Music, Search]
);

/// The interface library's own icons, plus the ones this app uses.
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        match AppIcons.load(path)? {
            Some(icon) => Ok(Some(icon)),
            None => Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        let mut paths = Assets.list(path)?;
        paths.extend(AppIcons.list(path)?);
        Ok(paths)
    }
}

/// Dark, with the logo's colour for the main buttons.
const THEME: &str = r##"{
    "name": "Playlist Transfer",
    "mode": "dark",
    "radius": 8,
    "radius.lg": 14,
    "colors": {
        "background": "#0b1014",
        "foreground": "#eef6f8",
        "border": "#1f2b33",
        "input.border": "#2b3a44",
        "muted.background": "#152028",
        "muted.foreground": "#93a6b0",
        "secondary.background": "#16212a",
        "secondary.hover.background": "#1d2b36",
        "secondary.active.background": "#22323e",
        "secondary.foreground": "#eef6f8",
        "accent.background": "#1a2831",
        "accent.foreground": "#eef6f8",
        "group_box.background": "#111920",
        "popover.background": "#111920",
        "primary.background": "#84edff",
        "primary.hover.background": "#a3f2ff",
        "primary.active.background": "#66d9ee",
        "primary.foreground": "#06222a",
        "ring": "#84edff",
        "caret": "#84edff",
        "selection.background": "#84edff40",
        "skeleton.background": "#17222b"
    }
}"##;

pub fn apply_theme(cx: &mut App) {
    match serde_json::from_str::<ThemeConfig>(THEME) {
        Ok(theme) => Theme::global_mut(cx).dark_theme = Rc::new(theme),
        Err(e) => eprintln!("could not read the theme: {e}"),
    }
    Theme::change(ThemeMode::Dark, None, cx);
}

/// Prepares a downloaded picture for the screen.
pub fn picture(bytes: Vec<u8>) -> Option<Arc<Image>> {
    let format = match bytes.as_slice() {
        [0xff, 0xd8, ..] => ImageFormat::Jpeg,
        [0x89, b'P', b'N', b'G', ..] => ImageFormat::Png,
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => ImageFormat::Webp,
        _ => return None,
    };
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

/// A square picture. Without one, it shows a music note on a colour picked from the name.
pub fn cover(name: &str, image: Option<Arc<Image>>, size: Pixels, cx: &App) -> Div {
    const COLOURS: [(u32, u32); 5] = [(0x1d5c6e, 0x123240), (0x4a3b7c, 0x251d45), (0x7a3a5d, 0x3b1c30), (0x2f6b52, 0x173629), (0x7a5530, 0x3b2917)];
    let pick = name.bytes().fold(0usize, |sum, b| sum.wrapping_mul(31).wrapping_add(b as usize)) % COLOURS.len();
    let (from, to) = COLOURS[pick];
    let radius = if size > px(60.) { cx.theme().radius } else { px(5.) };
    let tile = div().relative().flex_none().size(size).rounded(radius).overflow_hidden();
    match image {
        Some(image) => tile.child(img(image).size_full().rounded(radius).object_fit(ObjectFit::Cover)),
        None => tile
            .flex()
            .items_center()
            .justify_center()
            .bg(linear_gradient(145., linear_color_stop(rgb(from), 0.), linear_color_stop(rgb(to), 1.)))
            .child(gpui_kit::component::Icon::new(IconName::Music).size(size * 0.38).text_color(hsla(0., 0., 1., 0.55))),
    }
}

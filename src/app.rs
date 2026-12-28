//! The interface: setup guide, then source, destination, review and result.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonRounded, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::radio::Radio;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::backend::{Backend, ExportError, ListenBrainz, create_checked};
use crate::demo::Demo;
use crate::look::{self, IconName};
use crate::model::{About, Account, Found, Playlist, Service, Songs, Track};
use crate::picture;
use crate::plan::{self, Plan};
use crate::token;

const SIGN_UP: &str = "https://listenbrainz.org/login/";
const SETTINGS: &str = "https://listenbrainz.org/settings/";
const CONNECTIONS: &str = "https://listenbrainz.org/settings/music-services/details/";

/// The space around each screen, and between playlists in the grid.
const EDGE: f32 = 28.;
const GAP: f32 = 16.;
const MAX_WIDTH: f32 = 1100.;
/// Room for the name and song count under a playlist's picture.
const CAPTION: f32 = 42.;

#[derive(Clone, Copy, PartialEq)]
enum Screen {
    Setup,
    Source,
    Destination,
    Review,
    Done,
}

pub struct App {
    backend: Arc<dyn Backend>,
    demo: bool,
    account: Option<Account>,
    screen: Screen,
    /// What the app is waiting for, if anything.
    busy: Option<String>,
    /// Raised when a running task's result is no longer wanted.
    generation: usize,
    error: Option<String>,
    /// The error came from ListenBrainz, so the connections are worth checking.
    service_error: bool,
    playlists: Vec<Playlist>,
    source: Option<Playlist>,
    targets: Vec<Playlist>,
    /// `None` makes a new playlist.
    target: Option<Playlist>,
    plan: Plan,
    /// The destination playlist could not be read, so duplicates are possible.
    unchecked: bool,
    result: Outcome,
    token_input: Entity<InputState>,
    link_input: Entity<InputState>,
    song_input: Entity<InputState>,
    /// The unmatched song whose link is being typed.
    linking: Option<usize>,
    link_error: Option<String>,
    /// The source playlist's description and picture.
    about: About,
    picture_saved: Option<String>,
    /// Downloaded pictures by address. `None` means one is on its way.
    pictures: HashMap<String, Option<Arc<Image>>>,
    logo: Arc<Image>,
    name_input: Entity<InputState>,
}

#[derive(Clone, Default)]
struct Outcome {
    title: String,
    steps: Vec<String>,
    link: Option<(String, String)>,
    warning: Option<String>,
    /// Links that were copied to paste into Spotify.
    copied: Option<String>,
}

impl App {
    pub fn new(demo: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut app = Self {
            backend: Arc::new(Demo::default()),
            demo,
            account: None,
            screen: Screen::Setup,
            busy: None,
            generation: 0,
            error: None,
            service_error: false,
            playlists: vec![],
            source: None,
            targets: vec![],
            target: None,
            plan: Plan::default(),
            about: About::default(),
            picture_saved: None,
            pictures: HashMap::new(),
            logo: Arc::new(Image::from_bytes(ImageFormat::Png, include_bytes!("../assets/icon.png").to_vec())),
            unchecked: false,
            result: Outcome::default(),
            token_input: cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("Paste your user token")),
            link_input: cx.new(|cx| InputState::new(window, cx).placeholder("Or paste a playlist link")),
            song_input: cx.new(|cx| InputState::new(window, cx).placeholder("Paste the song's link")),
            linking: None,
            link_error: None,
            name_input: cx.new(|cx| InputState::new(window, cx).placeholder("Name of the new playlist")),
        };
        cx.subscribe_in(&app.song_input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.save_link(window, cx);
            }
        })
        .detach();
        if demo {
            app.connect(None, window, cx);
        } else if let Some(saved) = token::load() {
            app.connect(Some((saved, false)), window, cx);
        }
        app
    }

    /// Runs slow work off the interface thread, then hands back the result.
    fn run<T: Send + 'static>(
        &mut self,
        label: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl FnOnce(Arc<dyn Backend>) -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.generation += 1;
        self.busy = Some(label.into());
        self.error = None;
        self.service_error = false;
        let generation = self.generation;
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx.background_spawn(async move { work(backend) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.generation == generation {
                    this.busy = None;
                    done(this, result, window, cx);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn fail(&mut self, error: anyhow::Error) {
        self.error = Some(format!("{error:#}"));
        self.service_error = true;
    }

    fn go(&mut self, screen: Screen, cx: &mut Context<Self>) {
        self.generation += 1;
        self.busy = None;
        self.error = None;
        self.service_error = false;
        self.linking = None;
        self.screen = screen;
        cx.notify();
    }

    /// `token` holds the token and whether to save it. `None` starts the demo.
    fn connect(&mut self, token: Option<(String, bool)>, window: &mut Window, cx: &mut Context<Self>) {
        self.demo = token.is_none();
        self.backend = match &token {
            Some((token, _)) => Arc::new(ListenBrainz::new(token)),
            None => Arc::new(Demo::default()),
        };
        self.run("Checking your ListenBrainz account…", window, cx, |b| b.account(), move |this, account, window, cx| {
            match account {
                Err(e) => this.fail(e),
                Ok(account) => {
                    let ready = account.services.len() == Service::ALL.len();
                    this.account = Some(account);
                    let saved = match token {
                        Some((token, true)) => token::save(&token),
                        _ => Ok(()),
                    };
                    this.token_input.update(cx, |input, cx| input.set_value("", window, cx));
                    if ready {
                        this.screen = Screen::Source;
                        this.load_playlists(window, cx);
                    }
                    if let Err(e) = saved {
                        this.error = Some(format!("Your token works, but it could not be saved for next time: {e:#}"));
                    }
                }
            }
        });
    }

    fn sign_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.demo {
            token::forget();
        }
        self.demo = false;
        self.account = None;
        self.playlists.clear();
        self.source = None;
        self.token_input.update(cx, |input, cx| input.set_value("", window, cx));
        self.go(Screen::Setup, cx);
    }

    fn load_playlists(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.playlists.clear();
        self.source = None;
        self.run("Loading your Apple Music playlists…", window, cx, |b| b.playlists(Service::AppleMusic), |this, list, _, cx| match list {
            Ok(list) => {
                this.load_pictures(covers(&list), cx);
                this.playlists = list;
                this.load_details(cx);
            }
            Err(e) => this.fail(e),
        });
    }

    /// Downloads pictures a few at a time. The screen fills in as they arrive.
    fn load_pictures(&mut self, urls: Vec<String>, cx: &mut Context<Self>) {
        let mut queue = VecDeque::new();
        for url in urls {
            if !self.pictures.contains_key(&url) {
                self.pictures.insert(url.clone(), None);
                queue.push_back(url);
            }
        }
        let workers = queue.len().min(4);
        let queue = Arc::new(Mutex::new(queue));
        for _ in 0..workers {
            let (queue, backend) = (queue.clone(), self.backend.clone());
            cx.spawn(async move |this, cx| {
                while let Some(url) = next(&queue) {
                    let (backend, address) = (backend.clone(), url.clone());
                    let bytes = cx.background_spawn(async move { backend.picture(&address) }).await;
                    let image = bytes.ok().and_then(look::picture);
                    let updated = this.update(cx, |this, cx| {
                        if image.is_some() {
                            this.pictures.insert(url, image);
                            cx.notify();
                        } else {
                            // Forgetting it means the next screen tries again.
                            this.pictures.remove(&url);
                        }
                    });
                    if updated.is_err() {
                        return;
                    }
                }
            })
            .detach();
        }
    }

    /// Finds the song counts, and any missing pictures, of published playlists.
    fn load_details(&mut self, cx: &mut Context<Self>) {
        let waiting: VecDeque<Playlist> = self.playlists.iter().filter(|p| p.link.is_some() && p.song_count.is_none()).cloned().collect();
        let workers = waiting.len().min(3);
        let queue = Arc::new(Mutex::new(waiting));
        for _ in 0..workers {
            let (queue, backend) = (queue.clone(), self.backend.clone());
            cx.spawn(async move |this, cx| {
                while let Some(playlist) = next(&queue) {
                    // The list may have been loaded again since, or closed.
                    let wanted = this.read_with(cx, |this, _| this.playlists.iter().any(|p| p.id == playlist.id && p.song_count.is_none()));
                    if !wanted.unwrap_or(false) {
                        return;
                    }
                    let (backend, asked) = (backend.clone(), playlist.clone());
                    let Ok((count, about)) = cx.background_spawn(async move { backend.details(&asked) }).await else { continue };
                    let updated = this.update(cx, |this, cx| {
                        for p in this.playlists.iter_mut().chain(&mut this.source).filter(|p| p.id == playlist.id) {
                            p.song_count = p.song_count.or(count);
                            p.about.picture = p.about.picture.take().or(about.picture.clone());
                        }
                        this.load_pictures(covers(&this.playlists), cx);
                        cx.notify();
                    });
                    if updated.is_err() {
                        return;
                    }
                }
            })
            .detach();
        }
    }

    fn choose_source(&mut self, playlist: Playlist, window: &mut Window, cx: &mut Context<Self>) {
        self.name_input.update(cx, |input, cx| input.set_value(playlist.name.clone(), window, cx));
        self.source = Some(playlist);
        self.target = None;
        self.targets.clear();
        self.screen = Screen::Destination;
        self.run("Loading your Spotify playlists…", window, cx, |b| b.playlists(Service::Spotify), |this, list, _, cx| match list {
            Ok(list) => {
                this.targets = list.into_iter().filter(|p| p.editable).collect();
                this.load_pictures(covers(&this.targets), cx);
            }
            Err(e) => this.fail(e),
        });
    }

    fn use_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.link_input.read(cx).value();
        let link = plan::public_link(&text);
        let id = plan::playlist_id(&text);
        match id.or(link.is_some().then(String::new)) {
            Some(id) => {
                self.link_input.update(cx, |input, cx| input.set_value("", window, cx));
                let known = self.playlists.iter().find(|p| p.id == id || (link.is_some() && p.link == link)).cloned();
                let playlist = known.unwrap_or(Playlist {
                    id,
                    link,
                    name: "Transferred playlist".into(),
                    song_count: None,
                    editable: false,
                    ..Playlist::default()
                });
                self.choose_source(playlist, window, cx);
            }
            None => {
                self.error = Some("That isn't an Apple Music playlist link. In Apple Music, open the playlist's menu and choose Share, then Copy Link.".into());
                cx.notify();
            }
        }
    }

    fn review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.source.clone() else { return };
        if self.target.is_none() && self.new_name(cx).is_empty() {
            self.error = Some("Give the new playlist a name first.".into());
            cx.notify();
            return;
        }
        let target = self.target.clone();
        let label = "Reading and matching the songs. A large playlist can take a few minutes…";
        let work = move |b: Arc<dyn Backend>| -> Result<(Plan, About, bool)> {
            let songs = b.tracks(Service::AppleMusic, &source)?;
            let existing: Result<Songs> = match &target {
                Some(t) if t.song_count != Some(0) => b.tracks(Service::Spotify, t),
                _ => Ok(Songs::default()),
            };
            let unchecked = existing.is_err();
            let existing = existing.map(|s| s.tracks).unwrap_or_default();
            let found = b.match_ids(&songs.tracks)?;
            Ok((plan::build(songs.tracks, found, songs.total, &existing), songs.about, unchecked))
        };
        self.run(label, window, cx, work, |this, result, _, cx| match result {
            Ok((plan, about, unchecked)) => {
                let songs = plan.ready.iter().map(|(track, _)| track).chain(&plan.missing);
                let pictures = songs.filter_map(|t| t.picture.clone()).chain(about.picture.as_deref().map(picture::thumbnail));
                this.load_pictures(pictures.collect(), cx);
                this.plan = plan;
                this.about = about;
                this.picture_saved = None;
                this.linking = None;
                this.unchecked = unchecked;
                this.screen = Screen::Review;
            }
            Err(e) => this.fail(e),
        });
    }

    fn start_link(&mut self, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.linking = index;
        self.link_error = None;
        self.song_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            if index.is_some() {
                input.focus(window, cx);
            }
        });
        cx.notify();
    }

    fn save_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.linking.filter(|_| self.screen == Screen::Review && self.busy.is_none()) else { return };
        match plan::song_id(&self.song_input.read(cx).value()) {
            Some(id) => {
                self.plan.link(index, id);
                self.start_link(None, window, cx);
            }
            None => {
                self.link_error = Some("That isn't a link to a song on Spotify. Open the song's menu, choose Share, then Copy Song Link.".into());
                cx.notify();
            }
        }
    }

    fn new_name(&self, cx: &Context<Self>) -> String {
        self.name_input.read(cx).value().trim().to_string()
    }

    /// Copies the songs for an existing Spotify playlist.
    fn copy_to(&mut self, target: &Playlist, cx: &mut Context<Self>) {
        let links = plan::spotify_links(&self.plan.ready);
        cx.write_to_clipboard(ClipboardItem::new_string(links.clone()));
        self.result = Outcome {
            title: format!("{} copied. Now paste into Spotify.", songs(self.plan.ready.len())),
            steps: vec![
                format!("Open \"{}\" in the Spotify desktop app. Pasting doesn't work in a browser or on a phone.", target.name),
                paste_step(),
            ],
            link: Some(("Open in Spotify".into(), format!("spotify:playlist:{}", target.id))),
            warning: None,
            copied: Some(links),
        };
        self.go(Screen::Done, cx);
    }

    /// Makes the playlist in Spotify and copies the songs to paste into it.
    fn copy_in_order(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(starter) = self.plan.starter() else { return };
        let (name, description) = (self.new_name(cx), self.about.description.clone());
        let all = plan::spotify_links(&self.plan.ready);
        let (sent_name, song) = (name.clone(), starter.song.clone());
        self.run(
            format!("Creating \"{name}\" in Spotify…"),
            window,
            cx,
            move |b| create_checked(b.as_ref(), &sent_name, &description, &[song]),
            move |this, result, _, cx| {
                let open = format!("Open \"{name}\" in the Spotify desktop app. Pasting doesn't work in a browser or on a phone.");
                let (title, mut steps, link, warning, links) = match result {
                    Ok(url) => (
                        if starter.remove_song {
                            format!("\"{name}\" is ready. Empty it, then paste in all {}.", songs(starter.paste.len()))
                        } else {
                            format!("\"{name}\" is ready. Paste in the other {}.", songs(starter.paste.len()))
                        },
                        if starter.remove_song {
                            let empty = format!(
                                "Remove the one song in it, \"{}\": click it and press Delete. ListenBrainz needs a song to make a playlist, and it can't add your first one.",
                                starter.song.title
                            );
                            vec![open, empty, paste_step()]
                        } else {
                            vec![open, paste_step()]
                        },
                        Some(("Open in Spotify".to_string(), url)),
                        None,
                        plan::spotify_links(&starter.paste),
                    ),
                    Err(ExportError::Uncertain(message)) => (
                        "The playlist may not have been created.".to_string(),
                        vec![format!("Look for \"{name}\" in the Spotify desktop app. If it isn't there, make it yourself."), paste_step()],
                        None,
                        Some(message),
                        all,
                    ),
                    Err(ExportError::Rejected(message)) => {
                        this.error = Some(format!("Nothing was created. {message}"));
                        this.service_error = true;
                        return;
                    }
                };
                if warning.is_some() {
                    steps.insert(1, format!("If \"{}\" is already in it, remove that song first.", starter.song.title));
                }
                cx.write_to_clipboard(ClipboardItem::new_string(links.clone()));
                this.result = Outcome { title, steps, link, warning, copied: Some(links) };
                this.screen = Screen::Done;
            },
        );
    }

    fn save_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(url) = self.about.picture.clone() else { return };
        let name = self.new_name(cx);
        self.run(
            "Saving the picture…",
            window,
            cx,
            move |b| picture::save(&picture::folder()?, &name, &b.picture(&url)?),
            |this, result, _, cx| match result {
                Ok(path) => {
                    this.picture_saved = path.file_name().map(|n| n.to_string_lossy().into_owned());
                    cx.reveal_path(&path);
                }
                Err(e) => this.error = Some(format!("{e:#}")),
            },
        );
    }

    fn transfer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // ListenBrainz can't add to an existing playlist, but Spotify accepts pasted links.
        if let Some(target) = self.target.clone() {
            self.copy_to(&target, cx);
            return;
        }
        let (name, description) = (self.new_name(cx), self.about.description.clone());
        let tracks: Vec<Track> = self.plan.automatic();
        let count = tracks.len();
        let sent_name = name.clone();
        self.run(
            format!("Creating \"{name}\" in Spotify…"),
            window,
            cx,
            move |b| create_checked(b.as_ref(), &sent_name, &description, &tracks),
            move |this, result, _, _| {
                let rest = this.plan.manual().len();
                let steps = if rest > 0 {
                    vec![
                        format!("With the Spotify desktop app: click \"Copy {}\" below, open \"{name}\" and press {}. They go at the end.", songs(rest), paste_keys()),
                        "Without it: open each song listed below and add it to the playlist.".into(),
                    ]
                } else {
                    vec![]
                };
                let (title, link, warning) = match result {
                    Ok(url) => {
                        let title = if rest > 0 {
                            format!("{} sent. Add the other {rest} now.", songs(count))
                        } else {
                            format!("{} sent to \"{name}\".", songs(count))
                        };
                        (title, Some(("Open in Spotify".to_string(), url)), None)
                    }
                    Err(ExportError::Uncertain(message)) => ("The transfer may be incomplete.".to_string(), None, Some(message)),
                    Err(ExportError::Rejected(message)) => {
                        this.error = Some(format!("Nothing was created. {message}"));
                        this.service_error = true;
                        return;
                    }
                };
                this.result = Outcome { title, steps, link, warning, copied: None };
                this.screen = Screen::Done;
            },
        );
    }
}

/// The small versions of the playlists' pictures.
fn covers(playlists: &[Playlist]) -> Vec<String> {
    playlists.iter().filter_map(|p| p.about.picture.as_deref()).map(picture::thumbnail).collect()
}

fn next<T>(queue: &Mutex<VecDeque<T>>) -> Option<T> {
    queue.lock().unwrap_or_else(|e| e.into_inner()).pop_front()
}

fn songs(n: usize) -> String {
    if n == 1 { "1 song".into() } else { format!("{n} songs") }
}

fn paste_step() -> String {
    format!("Click an empty area of the playlist, not the search box, and press {}.", paste_keys())
}

fn paste_keys() -> &'static str {
    if cfg!(target_os = "macos") { "Cmd+V" } else { "Ctrl+V" }
}

fn row() -> Div {
    div().flex().items_center().gap_3()
}

fn column() -> Div {
    div().flex().flex_col()
}

fn link_button(id: &'static str, label: &'static str, url: &'static str) -> Button {
    Button::new(id).label(label).icon(IconName::ExternalLink).outline().small().on_click(move |_, _, cx| cx.open_url(url))
}

impl App {
    fn card(&self, cx: &Context<Self>) -> Div {
        column().gap_3().p_5().rounded(cx.theme().radius_lg).border_1().border_color(cx.theme().border).bg(cx.theme().group_box)
    }

    fn quiet(&self, text: impl Into<SharedString>, cx: &Context<Self>) -> Div {
        div().text_sm().text_color(cx.theme().muted_foreground).child(text.into())
    }

    fn heading(&self, title: impl Into<SharedString>, detail: impl Into<SharedString>, cx: &Context<Self>) -> Div {
        column()
            .flex_1()
            .min_w_0()
            .gap_1()
            .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).child(title.into()))
            .child(self.quiet(detail, cx))
    }

    /// A playlist's or song's picture, or a stand-in until it arrives.
    fn cover(&self, name: &str, url: Option<&str>, size: f32, cx: &Context<Self>) -> Div {
        let image = url.and_then(|url| self.pictures.get(url).cloned().flatten());
        look::cover(name, image, px(size), cx)
    }

    /// A heading with the chosen playlist's picture beside it.
    fn hero(&self, title: impl Into<SharedString>, detail: impl Into<SharedString>, cx: &Context<Self>) -> Div {
        let source = self.source.clone().unwrap_or_default();
        let picture = source.about.picture.or(self.about.picture.clone().filter(|_| self.screen != Screen::Destination));
        div()
            .flex()
            .items_center()
            .gap_5()
            .child(self.cover(&source.name, picture.as_deref().map(picture::thumbnail).as_deref(), 104., cx))
            .child(self.heading(title, detail, cx))
    }

    fn step(&self, n: usize, title: &'static str, text: &'static str, cx: &Context<Self>) -> Div {
        self.card(cx).child(
            div()
                .flex()
                .gap_3()
                .child(self.number(n, cx))
                .child(
                    column()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                        .child(self.quiet(text, cx)),
                ),
        )
    }

    fn number(&self, n: usize, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size_6()
            .rounded_full()
            .bg(cx.theme().primary)
            .text_color(cx.theme().primary_foreground)
            .text_sm()
            .child(n.to_string())
    }

    fn setup(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.busy.is_some();
        let status = self.account.as_ref().map(|account| {
            let mut card = self.card(cx).child(format!("Signed in to ListenBrainz as {}", account.user));
            for service in Service::ALL {
                let on = account.services.contains(&service);
                card = card.child(
                    row()
                        .child(div().size_2().rounded_full().bg(if on { cx.theme().success } else { cx.theme().danger }))
                        .child(format!("{}: {}", service.name(), if on { "connected" } else { "not connected yet, see step 2" })),
                );
            }
            card.child(
                row()
                    .child(Button::new("recheck").primary().label("Check again").disabled(busy).on_click(cx.listener(
                        |this, _, window, cx| {
                            if this.demo {
                                this.connect(None, window, cx);
                            } else if let Some(saved) = token::load() {
                                this.connect(Some((saved, false)), window, cx);
                            } else {
                                this.error = Some("Paste your token again in step 3.".into());
                                cx.notify();
                            }
                        },
                    )))
                    .child(Button::new("forget").ghost().label("Forget this account").on_click(cx.listener(|this, _, window, cx| this.sign_out(window, cx)))),
            )
        });
        column()
            .gap_4()
            .child(row().gap_5().child(img(self.logo.clone()).flex_none().size(px(72.))).child(self.heading(
                "Set up Playlist Transfer",
                "This takes about five minutes, and you only do it once. It's free, and you don't need Spotify Premium.",
                cx,
            )))
            .children(status)
            .child(
                self.step(
                    1,
                    "Create a free ListenBrainz account",
                    "ListenBrainz is a non-profit music service. It connects to Spotify and Apple Music so this app can copy your playlists across.",
                    cx,
                )
                .child(row().pl_9().child(link_button("open-signup", "Open ListenBrainz", SIGN_UP))),
            )
            .child(
                self.step(
                    2,
                    "Connect Spotify and Apple Music",
                    "Open the music services page and connect both. Choose \"Play music on ListenBrainz\" for each one. Avoid the options that record your listening history, because other people can see it.",
                    cx,
                )
                .child(row().pl_9().child(link_button("open-services", "Open music services", CONNECTIONS))),
            )
            .child(
                self.step(
                    3,
                    "Paste your user token",
                    "Copy the user token from your ListenBrainz settings page. It works like a password, so don't share it. The app keeps it in your computer's secure password storage.",
                    cx,
                )
                .child(row().pl_9().child(link_button("open-settings", "Open settings", SETTINGS)))
                .child(
                    row()
                        .pl_9()
                        .child(div().flex_1().child(Input::new(&self.token_input).id("token").mask_toggle().disabled(busy)))
                        .child(Button::new("connect").primary().label("Connect").disabled(busy).on_click(cx.listener(
                            |this, _, window, cx| {
                                let token = this.token_input.read(cx).value().trim().to_string();
                                if token.is_empty() {
                                    this.error = Some("Paste your token first.".into());
                                    cx.notify();
                                } else {
                                    this.connect(Some((token, true)), window, cx);
                                }
                            },
                        ))),
                ),
            )
            .child(
                row()
                    .child(self.quiet("Just looking?", cx))
                    .child(Button::new("demo").ghost().small().label("Try it with sample playlists").disabled(busy).on_click(
                        cx.listener(|this, _, window, cx| this.connect(None, window, cx)),
                    )),
            )
    }

    fn source_screen(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let busy = self.busy.is_some();
        let width = (f32::from(window.viewport_size().width) - 2. * EDGE).min(MAX_WIDTH);
        let columns = ((width + GAP) / (190. + GAP)).floor().max(2.);
        let tile = ((width - GAP * (columns - 1.)) / columns).floor();
        let mut list = div().flex().flex_wrap().gap(px(GAP));
        for (i, playlist) in self.playlists.iter().enumerate() {
            let chosen = playlist.clone();
            list = list.child(self.playlist_tile(("source", i), playlist, tile, cx).on_click(
                cx.listener(move |this, _, window, cx| {
                    this.choose_source(chosen.clone(), window, cx);
                }),
            ));
        }
        if self.playlists.is_empty() && !busy && self.error.is_none() {
            list = list.child(self.quiet("No playlists found on Apple Music.", cx));
        }
        if self.playlists.is_empty() && busy {
            for _ in 0..columns as usize {
                list = list.child(Skeleton::new().w(px(tile)).h(px(tile + CAPTION)).rounded(cx.theme().radius_lg));
            }
        }
        let hint = "To get every song, publish the playlist first by turning on \"Publish on profile and in search\" in Apple Music. If it isn't listed here, paste its share link.";
        column()
            .gap_4()
            .child(self.heading("Which playlist do you want in Spotify?", "Choose one of your Apple Music playlists. The original is never changed.", cx))
            .child(list)
            .child(self.quiet(hint, cx))
            .child(
                row()
                    .child(div().flex_1().child(Input::new(&self.link_input).id("link").disabled(busy)))
                    .child(Button::new("use-link").outline().label("Use link").disabled(busy).on_click(cx.listener(|this, _, window, cx| this.use_link(window, cx)))),
            )
    }

    fn playlist_tile(&self, id: impl Into<ElementId>, playlist: &Playlist, width: f32, cx: &Context<Self>) -> Button {
        const PADDING: f32 = 10.;
        let count = playlist.song_count.map(songs);
        let label = [Some(playlist.name.clone()), count.clone()].into_iter().flatten().collect::<Vec<_>>().join(", ");
        let note = match (count, &playlist.link) {
            (Some(count), _) => count,
            (None, Some(_)) => "Published".into(),
            (None, None) => "Not published".into(),
        };
        let picture = playlist.about.picture.as_deref().map(picture::thumbnail);
        Button::new(id)
            .outline()
            .rounded(ButtonRounded::Size(cx.theme().radius_lg))
            .w(px(width))
            .h(px(width + CAPTION))
            .p(px(PADDING))
            .bg(cx.theme().group_box)
            .accessibility_label(label)
            .disabled(self.busy.is_some())
            .child(
                column()
                    .size_full()
                    .gap_2()
                    // The button's border takes up a pixel on each side.
                    .child(self.cover(&playlist.name, picture.as_deref(), width - 2. * PADDING - 2., cx))
                    .child(
                        column()
                            .w_full()
                            .min_w_0()
                            .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(playlist.name.clone()))
                            .child(self.quiet(note, cx)),
                    ),
            )
    }

    fn destination_screen(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.busy.is_some();
        let name = self.source.as_ref().map(|p| p.name.clone()).unwrap_or_default();
        let new = self.target.is_none();
        let mut list = column().gap_2();
        for (i, playlist) in self.targets.iter().enumerate() {
            let label = match playlist.song_count {
                Some(n) => format!("{} ({})", playlist.name, songs(n)),
                None => playlist.name.clone(),
            };
            let selected = self.target.as_ref().is_some_and(|t| t.id == playlist.id);
            let chosen = playlist.clone();
            let picture = playlist.about.picture.as_deref().map(picture::thumbnail);
            let radio = Radio::new(("target", i)).label(label).checked(selected).disabled(busy).on_change(cx.listener(
                move |this, _, _, cx| {
                    this.target = Some(chosen.clone());
                    cx.notify();
                },
            ));
            list = list.child(row().child(self.cover(&playlist.name, picture.as_deref(), 40., cx)).child(div().flex_1().min_w_0().child(radio)));
        }
        column()
            .gap_4()
            .child(self.hero(
                format!("Where should \"{name}\" go in Spotify?"),
                "Nothing is changed until you confirm on the next screen.",
                cx,
            ))
            .child(
                self.card(cx)
                    .child(Radio::new("new").label("Make a new playlist").checked(new).disabled(busy).on_change(cx.listener(|this, _, _, cx| {
                        this.target = None;
                        cx.notify();
                    })))
                    .when(new, |card| card.child(div().pl_6().child(Input::new(&self.name_input).id("name").disabled(busy)))),
            )
            .child(
                self.card(cx)
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Or add to an existing playlist"))
                    .child(self.quiet(
                        "The app copies the songs for you to paste into the playlist in the Spotify desktop app.",
                        cx,
                    ))
                    .child(list),
            )
            .child(
                row()
                    .child(Button::new("back").outline().icon(IconName::ArrowLeft).label("Back").on_click(cx.listener(|this, _, _, cx| this.go(Screen::Source, cx))))
                    .child(Button::new("review").primary().icon(IconName::Search).label("Find the songs").disabled(busy).on_click(cx.listener(|this, _, window, cx| this.review(window, cx)))),
            )
    }

    fn missing_list(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.plan.missing.is_empty() {
            return None;
        }
        let linkable = self.screen == Screen::Review;
        let busy = self.busy.is_some();
        let mut card = self.card(cx).child(
            row()
                .justify_between()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("{} not matched", songs(self.plan.missing.len()))))
                .child(Button::new("copy-missing").outline().small().icon(IconName::ClipboardCopy).label("Copy list").on_click(cx.listener(|this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(this.plan.missing_text()));
                }))),
        );
        card = card.child(self.quiet(if linkable {
            "Search for each one in Spotify, then paste its link here to include it."
        } else {
            "These weren't transferred. Search for each one in Spotify and add it yourself."
        }, cx));
        for (i, track) in self.plan.missing.iter().enumerate() {
            let url = plan::search_url(track);
            card = card.child(
                row()
                    .child(self.song(track, cx))
                    .child(Button::new(("search", i)).ghost().small().label("Search").on_click(move |_, _, cx| cx.open_url(&url)))
                    .when(linkable && self.linking != Some(i), |r| {
                        r.child(Button::new(("link", i)).outline().small().icon(IconName::Link).label("Link song").disabled(busy).on_click(cx.listener(
                            move |this, _, window, cx| this.start_link(Some(i), window, cx),
                        )))
                    }),
            );
            if linkable && self.linking == Some(i) {
                card = card
                    .child(
                        row()
                            .child(div().flex_1().child(Input::new(&self.song_input).id("song-link").disabled(busy)))
                            .child(Button::new("save-link").primary().label("Add").disabled(busy).on_click(cx.listener(|this, _, window, cx| this.save_link(window, cx))))
                            .child(Button::new("cancel-link").ghost().label("Cancel").on_click(cx.listener(|this, _, window, cx| this.start_link(None, window, cx)))),
                    )
                    .children(self.link_error.clone().map(|text| Alert::error("link-error", text)));
            }
        }
        Some(card)
    }

    /// Songs the user has to add, each with a link and its place in the playlist.
    fn manual_list(&self, cx: &mut Context<Self>) -> Option<Div> {
        let manual = self.plan.manual();
        if self.result.copied.is_some() || manual.is_empty() {
            return None;
        }
        let mut card = self
            .card(cx)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("{} to add yourself", songs(manual.len()))))
            .child(self.quiet("These are on Spotify, but ListenBrainz can't add them. The number is each song's place in the original playlist.", cx));
        for (i, (track, found)) in manual.iter().enumerate() {
            let url = plan::song_url(&found.id);
            card = card.child(
                row()
                    .child(self.quiet(track.position.to_string(), cx).w_8().flex_none())
                    .child(self.song(track, cx))
                    .child(Button::new(("open-song", i)).ghost().small().label("Open").on_click(move |_, _, cx| cx.open_url(&url))),
            );
        }
        Some(card)
    }

    /// ListenBrainz isn't allowed to upload pictures, so the user adds it.
    fn picture_card(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.target.is_some() || self.about.picture.is_none() {
            return None;
        }
        let place = "in Spotify, click the new playlist's cover and choose the saved file.";
        let note = match &self.picture_saved {
            Some(file) => format!("Saved as \"{file}\". Now {place}"),
            None => format!("ListenBrainz can't upload pictures. Save it here, then {place}"),
        };
        Some(
            self.card(cx).child(
                row()
                    .justify_between()
                    .child(column().flex_1().min_w_0().gap_1().child(div().font_weight(FontWeight::SEMIBOLD).child("Add the picture")).child(self.quiet(note, cx)))
                    .child(
                        Button::new("save-picture")
                            .icon(IconName::ImageDown)
                            .outline()
                            .small()
                            .label("Save picture")
                            .disabled(self.busy.is_some())
                            .on_click(cx.listener(|this, _, window, cx| this.save_picture(window, cx))),
                    ),
            ),
        )
    }

    fn song(&self, track: &Track, cx: &Context<Self>) -> Div {
        row().flex_1().min_w_0().child(self.cover(&track.artist, track.picture.as_deref(), 42., cx)).child(
            column()
                .flex_1()
                .min_w_0()
                .child(div().truncate().child(track.title.clone()))
                .child(self.quiet(track.artist.clone(), cx).truncate()),
        )
    }

    fn unread_note(&self) -> Option<AnyElement> {
        match self.plan.unread {
            // Public pages seem to stop at 300 songs.
            Some(0) if self.plan.total() >= 300 => Some(
                Alert::warning("unread", "Apple Music's page may only list the first 300 songs. If your playlist has more, split it into smaller ones first.").into_any_element(),
            ),
            Some(0) => None,
            Some(n) => Some(
                Alert::warning(
                    "unread",
                    format!(
                        "ListenBrainz couldn't identify {} in this playlist and doesn't say which. Compare it with the original afterwards.",
                        songs(n)
                    ),
                )
                .into_any_element(),
            ),
            None => Some(
                Alert::warning(
                    "unread",
                    "Some songs may be missing, and Apple Music doesn't say how many this playlist has. To get every song, publish the playlist in Apple Music, copy its share link and paste it on the first screen.",
                )
                .into_any_element(),
            ),
        }
    }

    fn review_screen(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.busy.is_some();
        let count = self.plan.ready.len();
        let automatic = self.plan.automatic().len();
        let pasting = self.target.is_some();
        let usable = if pasting { count } else { automatic };
        let action = if pasting { format!("Copy {}", songs(count)) } else { format!("Transfer {}", songs(automatic)) };
        let place = match &self.target {
            Some(t) => format!("\"{}\"", t.name),
            None => format!("a new private playlist called \"{}\"", self.new_name(cx)),
        };
        // When some songs need adding by hand, they get their own list, so the
        // headings agree with the number on the button.
        let split = !pasting && automatic < count;
        // Only pasting the whole list keeps the order when some songs can't be exported.
        let in_order = split && automatic > 0;
        let skipped = self.plan.already_there.len();
        column()
            .gap_4()
            .child(self.hero("Check before transferring", format!("Going to {place} in Spotify."), cx))
            .children(self.unread_note())
            .when(self.unchecked, |s| {
                s.child(Alert::warning("unchecked", "The app couldn't read the playlist you're adding to, so some of these songs may already be in it."))
            })
            .when(skipped > 0, |s| s.child(self.quiet(format!("{} already in the playlist will be skipped.", songs(skipped)), cx)))
            .child(
                row()
                    .child(Button::new("back").outline().icon(IconName::ArrowLeft).label("Back").disabled(busy).on_click(cx.listener(|this, _, _, cx| this.go(Screen::Destination, cx))))
                    .when(in_order, |r| {
                        r.child(
                            Button::new("copy-in-order")
                                .primary()
                                .icon(IconName::ListOrdered)
                                .label(format!("Copy all {count} in order"))
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, window, cx| this.copy_in_order(window, cx))),
                        )
                    })
                    .child(Button::new("transfer").icon(if pasting { IconName::ClipboardCopy } else { IconName::ArrowRight }).map(|b| if in_order { b.outline() } else { b.primary() }).label(action).disabled(busy || usable == 0).on_click(cx.listener(|this, _, window, cx| this.transfer(window, cx)))),
            )
            .when(in_order, |s| {
                s.child(self.quiet(
                    format!("Copying in order makes the playlist in Spotify with its title and description, then copies the songs for you to paste in. This needs the Spotify desktop app. Transferring doesn't, but leaves {} for you to add and move into place.", songs(count - automatic)),
                    cx,
                ))
            })
            .children(self.missing_list(cx))
            .when(split, |s| {
                let rest = count - automatic;
                let title = format!("{} a transfer can't add", songs(rest));
                let note = "These are on Spotify, but ListenBrainz can't add them. Copying in order includes them.";
                s.child(self.ready_list(title, Some(note), |found| !found.automatic, cx))
            })
            .when(split && automatic > 0, |s| {
                s.child(self.ready_list(format!("{} a transfer adds automatically", songs(automatic)), None, |found| found.automatic, cx))
            })
            .when(!split && count > 0, |s| s.child(self.ready_list(format!("{} ready", songs(count)), None, |_| true, cx)))
    }

    /// The matched songs that `include` accepts.
    fn ready_list(&self, title: String, note: Option<&'static str>, include: fn(&Found) -> bool, cx: &mut Context<Self>) -> Div {
        let busy = self.busy.is_some();
        let mut card = self.card(cx).child(div().font_weight(FontWeight::SEMIBOLD).child(title));
        if let Some(note) = note {
            card = card.child(self.quiet(note, cx));
        }
        for (i, (track, found)) in self.plan.ready.iter().enumerate().filter(|(_, (_, found))| include(found)) {
            card = card.child(row().child(self.song(track, cx)).when(found.by_user, |r| {
                r.child(self.quiet("Linked by you", cx)).child(Button::new(("unlink", i)).ghost().small().label("Remove link").disabled(busy).on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.plan.unlink(i);
                        this.start_link(None, window, cx);
                    }),
                ))
            }));
        }
        card
    }

    fn done_screen(&self, cx: &mut Context<Self>) -> Div {
        let result = &self.result;
        let detail = if result.steps.is_empty() { "New playlists can take a minute to appear." } else { "Follow these steps to finish:" };
        let mut steps = column().gap_3();
        for (i, text) in result.steps.iter().enumerate() {
            steps = steps.child(div().flex().gap_3().child(self.number(i + 1, cx)).child(div().flex_1().min_w_0().child(text.clone())));
        }
        let manual = self.plan.manual();
        // Copying the whole list already covers every song.
        let copied = result.copied.is_some();
        let left = if copied { 0 } else { manual.len() };
        let mut buttons = row();
        if let Some(links) = result.copied.clone() {
            buttons = buttons.child(Button::new("copy-again").primary().icon(IconName::ClipboardCopy).label("Copy again").on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(links.clone()));
            }));
        }
        if left > 0 {
            buttons = buttons.child(Button::new("copy-rest").primary().icon(IconName::ClipboardCopy).label(format!("Copy {}", songs(left))).on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(plan::spotify_links(&manual)));
            }));
        }
        if let Some((label, url)) = result.link.clone() {
            let button = Button::new("open-result").icon(IconName::ExternalLink).label(label);
            let button = if copied || left > 0 { button.outline() } else { button.primary() };
            buttons = buttons.child(button.on_click(move |_, _, cx| cx.open_url(&url)));
        }
        column()
            .gap_4()
            .child(self.hero(result.title.clone(), detail, cx))
            .children(result.warning.clone().map(|text| Alert::warning("result", text)))
            .child(steps)
            .child(buttons.child(Button::new("again").outline().icon(IconName::ListMusic).label("Transfer another playlist").on_click(cx.listener(
                |this, _, window, cx| {
                    this.go(Screen::Source, cx);
                    this.load_playlists(window, cx);
                },
            ))))
            .children(self.picture_card(cx))
            .children(self.unread_note())
            .children(self.manual_list(cx))
            .children(self.missing_list(cx))
    }
}

impl App {
    /// Shows which of the four steps this is.
    fn progress(&self, cx: &Context<Self>) -> Div {
        let mut steps = row().flex_none().gap_2().mr_4();
        for (screen, name) in [(Screen::Source, "Choose"), (Screen::Destination, "Where"), (Screen::Review, "Check"), (Screen::Done, "Finish")] {
            let theme = cx.theme();
            let (line, text) = match screen as usize {
                n if n == self.screen as usize => (theme.primary, theme.foreground),
                n if n < self.screen as usize => (theme.primary.opacity(0.45), theme.muted_foreground),
                _ => (theme.border, theme.muted_foreground),
            };
            steps = steps.child(column().w(px(58.)).gap_1().child(div().h(px(3.)).rounded_full().bg(line)).child(div().text_xs().text_color(text).child(name)));
        }
        steps
    }
}

impl Render for App {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let screen = match self.screen {
            Screen::Setup => self.setup(cx),
            Screen::Source => self.source_screen(window, cx),
            Screen::Destination => self.destination_screen(cx),
            Screen::Review => self.review_screen(cx),
            Screen::Done => self.done_screen(cx),
        };
        let header = row()
            .flex_none()
            .justify_between()
            .px(px(EDGE))
            .py_3()
            .bg(cx.theme().group_box)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .child(img(self.logo.clone()).flex_none().size(px(26.)))
                    .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(if self.demo { "Playlist Transfer (sample playlists)" } else { "Playlist Transfer" })),
            )
            .when(self.screen != Screen::Setup, |header| header.child(self.progress(cx)))
            .when(self.screen != Screen::Setup, |header| {
                // Leaving mid-transfer would hide whether it worked.
                let locked = self.busy.is_some() && self.screen == Screen::Review;
                header.child(Button::new("setup").ghost().small().icon(IconName::BookOpen).label("Setup guide").disabled(locked).on_click(cx.listener(|this, _, _, cx| this.go(Screen::Setup, cx))))
            })
            .when(self.screen == Screen::Setup && self.account.as_ref().is_some_and(|a| a.services.len() == 2), |header| {
                header.child(Button::new("playlists").ghost().small().label("Go to playlists").disabled(self.busy.is_some()).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.go(Screen::Source, cx);
                        this.load_playlists(window, cx);
                    },
                )))
            });
        let status = self.busy.clone().map(|text| {
            row().px(px(EDGE)).py_3().bg(cx.theme().muted).child(Spinner::new()).child(text)
        });
        let error = self.error.clone().map(|text| {
            row()
                .px(px(EDGE))
                .pt_4()
                .child(div().flex_1().min_w_0().child(Alert::error("error", text)))
                .when(self.service_error && self.screen != Screen::Setup, |r| r.child(link_button("fix", "Check connections", CONNECTIONS)))
        });
        column()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(header)
            .children(status)
            .children(error)
            .child(
                div().flex_1().min_h_0().child(
                    // A separate ID per screen starts each one at the top.
                    div().id(("screen", self.screen as usize)).size_full().p(px(EDGE)).overflow_y_scrollbar().child(screen.w_full().max_w(px(MAX_WIDTH)).mx_auto()),
                ),
            )
    }
}

//! The interface: setup guide, then source, destination, review and result.

use std::sync::Arc;

use anyhow::Result;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::radio::Radio;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::backend::{Backend, ExportError, ListenBrainz, create_checked};
use crate::demo::Demo;
use crate::model::{Account, Playlist, Service, Songs, Track};
use crate::plan::{self, Plan};
use crate::token;

const SIGN_UP: &str = "https://listenbrainz.org/login/";
const SETTINGS: &str = "https://listenbrainz.org/settings/";
const CONNECTIONS: &str = "https://listenbrainz.org/settings/music-services/details/";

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
    from: Service,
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
    name_input: Entity<InputState>,
}

#[derive(Clone, Default)]
struct Outcome {
    title: String,
    steps: Vec<String>,
    link: Option<(String, String)>,
    warning: Option<String>,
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
            from: Service::Spotify,
            playlists: vec![],
            source: None,
            targets: vec![],
            target: None,
            plan: Plan::default(),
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
        let from = self.from;
        let label = format!("Loading your {} playlists…", from.name());
        self.run(label, window, cx, move |b| b.playlists(from), |this, list, _, _| match list {
            Ok(list) => this.playlists = list,
            Err(e) => this.fail(e),
        });
    }

    fn choose_source(&mut self, playlist: Playlist, window: &mut Window, cx: &mut Context<Self>) {
        self.name_input.update(cx, |input, cx| input.set_value(playlist.name.clone(), window, cx));
        self.source = Some(playlist);
        self.target = None;
        self.targets.clear();
        self.screen = Screen::Destination;
        let to = self.from.other();
        let label = format!("Loading your {} playlists…", to.name());
        self.run(label, window, cx, move |b| b.playlists(to), |this, list, _, _| match list {
            Ok(list) => this.targets = list.into_iter().filter(|p| p.editable).collect(),
            Err(e) => this.fail(e),
        });
    }

    fn use_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.link_input.read(cx).value();
        let link = if self.from == Service::AppleMusic { plan::public_link(&text) } else { None };
        let id = plan::playlist_id(self.from, &text);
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
                });
                self.choose_source(playlist, window, cx);
            }
            None => {
                self.error = Some(match self.from {
                    Service::Spotify => "That isn't a Spotify playlist link. It should look like open.spotify.com/playlist/…".into(),
                    Service::AppleMusic => "That isn't an Apple Music playlist link. In Apple Music, open the playlist's menu and choose Share, then Copy Link.".into(),
                });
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
        let (from, to, target) = (self.from, self.from.other(), self.target.clone());
        let label = "Reading and matching the songs. A large playlist can take a few minutes…";
        let work = move |b: Arc<dyn Backend>| -> Result<(Plan, bool)> {
            let songs = b.tracks(from, &source)?;
            let existing: Result<Songs> = match &target {
                Some(t) if t.song_count != Some(0) => b.tracks(to, t),
                _ => Ok(Songs { tracks: vec![], total: None }),
            };
            let unchecked = existing.is_err();
            let existing = existing.map(|s| s.tracks).unwrap_or_default();
            let found = b.match_ids(to, &songs.tracks)?;
            Ok((plan::build(songs.tracks, found, songs.total, &existing), unchecked))
        };
        self.run(label, window, cx, work, |this, result, _, _| match result {
            Ok((plan, unchecked)) => {
                this.plan = plan;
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
        let to = self.from.other();
        match plan::song_id(to, &self.song_input.read(cx).value()) {
            Some(id) => {
                self.plan.link(index, id);
                self.start_link(None, window, cx);
            }
            None => {
                self.link_error = Some(format!(
                    "That isn't a link to a song on {}. Open the song's menu, choose Share, then {}.",
                    to.name(),
                    if to == Service::Spotify { "Copy Song Link" } else { "Copy Link" }
                ));
                cx.notify();
            }
        }
    }

    fn new_name(&self, cx: &Context<Self>) -> String {
        self.name_input.read(cx).value().trim().to_string()
    }

    fn transfer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let to = self.from.other();
        let target = self.target.clone();
        // ListenBrainz cannot add to an existing playlist. Spotify accepts pasted
        // links; Apple Music needs a helper playlist to copy the songs from.
        if let (Service::Spotify, Some(target)) = (to, &target) {
            cx.write_to_clipboard(ClipboardItem::new_string(plan::spotify_links(&self.plan.ready)));
            self.result = Outcome {
                title: format!("{} copied. One step left.", songs(self.plan.ready.len())),
                steps: vec![
                    format!("Open \"{}\" in the Spotify desktop app. This doesn't work on phones or in a browser.", target.name),
                    "Click an empty area of the playlist, not the search box.".into(),
                    format!("Press {}+V to add the songs.", if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" }),
                ],
                link: Some(("Open in Spotify".into(), format!("spotify:playlist:{}", target.id))),
                warning: None,
            };
            self.go(Screen::Done, cx);
            return;
        }
        let name = match &target {
            Some(t) => format!("{} (new songs)", t.name),
            None => self.new_name(cx),
        };
        let tracks: Vec<Track> = self.plan.automatic();
        let count = tracks.len();
        let sent_name = name.clone();
        self.run(
            format!("Creating \"{name}\" in {}…", to.name()),
            window,
            cx,
            move |b| create_checked(b.as_ref(), to, &sent_name, &tracks),
            move |this, result, _, _| {
                let steps = match &target {
                    Some(t) => vec![
                        format!("Open \"{name}\" in Apple Music on your computer. It holds only the songs \"{}\" doesn't have.", t.name),
                        "Click a song, then select them all with Ctrl+A, or Cmd+A on a Mac.".into(),
                        format!("Right-click, choose Add to Playlist, then \"{}\".", t.name),
                        format!("Delete \"{name}\" once you've checked that the songs are there."),
                    ],
                    None => vec![],
                };
                let rest = this.plan.manual().len();
                let steps = if to == Service::Spotify && rest > 0 {
                    vec![
                        format!("Click \"Copy {}\" below.", songs(rest)),
                        format!("Open \"{name}\" in the Spotify desktop app. This doesn't work on phones or in a browser."),
                        format!("Click an empty area of the playlist and press {}+V.", if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" }),
                    ]
                } else {
                    steps
                };
                match result {
                    Ok(url) => {
                        this.result = Outcome {
                            title: match &target {
                                Some(_) => format!("{} ready to add.", songs(count)),
                                None if to == Service::Spotify && rest > 0 => format!("{} sent. Add the other {rest} now.", songs(count)),
                                None => format!("{} sent to \"{name}\".", songs(count)),
                            },
                            steps,
                            link: Some((format!("Open in {}", to.name()), url)),
                            warning: None,
                        };
                        this.screen = Screen::Done;
                    }
                    Err(ExportError::Uncertain(message)) => {
                        this.result = Outcome {
                            title: "The transfer may be incomplete.".into(),
                            steps,
                            link: None,
                            warning: Some(message),
                        };
                        this.screen = Screen::Done;
                    }
                    Err(ExportError::Rejected(message)) => {
                        this.error = Some(format!("Nothing was created. {message}"));
                        this.service_error = true;
                    }
                }
            },
        );
    }
}

fn songs(n: usize) -> String {
    if n == 1 { "1 song".into() } else { format!("{n} songs") }
}

fn row() -> Div {
    div().flex().items_center().gap_3()
}

fn column() -> Div {
    div().flex().flex_col()
}

fn link_button(id: &'static str, label: &'static str, url: &'static str) -> Button {
    Button::new(id).label(label).outline().small().on_click(move |_, _, cx| cx.open_url(url))
}

impl App {
    fn card(&self, cx: &Context<Self>) -> Div {
        column().gap_3().p_4().rounded_lg().border_1().border_color(cx.theme().border)
    }

    fn quiet(&self, text: impl Into<SharedString>, cx: &Context<Self>) -> Div {
        div().text_sm().text_color(cx.theme().muted_foreground).child(text.into())
    }

    fn heading(&self, title: impl Into<SharedString>, detail: impl Into<SharedString>, cx: &Context<Self>) -> Div {
        column()
            .gap_1()
            .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(title.into()))
            .child(self.quiet(detail, cx))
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
            .child(self.heading(
                "Set up Playlist Transfer",
                "This takes about five minutes, and you only do it once. It's free, and you don't need Spotify Premium.",
                cx,
            ))
            .children(status)
            .child(
                self.step(
                    1,
                    "Create a free ListenBrainz account",
                    "ListenBrainz is a non-profit music service. It connects to Spotify and Apple Music so this app can move playlists between them.",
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

    fn source_screen(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.busy.is_some();
        let mut tabs = row();
        for service in Service::ALL {
            let button = Button::new(service.slug()).label(service.name()).disabled(busy);
            let button = if service == self.from { button.primary() } else { button.outline() };
            tabs = tabs.child(button.on_click(cx.listener(move |this, _, window, cx| {
                this.from = service;
                this.load_playlists(window, cx);
            })));
        }
        let mut list = column().gap_2();
        for (i, playlist) in self.playlists.iter().enumerate() {
            let chosen = playlist.clone();
            list = list.child(self.playlist_row(("source", i), playlist, cx).on_click(
                cx.listener(move |this, _, window, cx| {
                    this.choose_source(chosen.clone(), window, cx);
                }),
            ));
        }
        if self.playlists.is_empty() && !busy && self.error.is_none() {
            list = list.child(self.quiet(format!("No playlists found on {}.", self.from.name()), cx));
        }
        let hint = match self.from {
            Service::Spotify => "Playlists made by Spotify or other people may not work.",
            Service::AppleMusic => "To get every song, publish the playlist first by turning on \"Publish on profile and in search\" in Apple Music. If it isn't listed here, paste its share link.",
        };
        column()
            .gap_4()
            .child(self.heading("Where is the playlist now?", "Choose a service, then the playlist to transfer. The original is never changed.", cx))
            .child(tabs)
            .child(list)
            .child(self.quiet(hint, cx))
            .child(
                row()
                    .child(div().flex_1().child(Input::new(&self.link_input).id("link").disabled(busy)))
                    .child(Button::new("use-link").outline().label("Use link").disabled(busy).on_click(cx.listener(|this, _, window, cx| this.use_link(window, cx)))),
            )
    }

    fn playlist_row(&self, id: impl Into<ElementId>, playlist: &Playlist, cx: &Context<Self>) -> Button {
        let count = playlist.song_count.map(songs);
        let label = [Some(playlist.name.clone()), count.clone()].into_iter().flatten().collect::<Vec<_>>().join(", ");
        Button::new(id).outline().w_full().h(px(52.)).px_4().accessibility_label(label).disabled(self.busy.is_some()).child(
            row()
                .w_full()
                .justify_between()
                .child(div().flex_1().min_w_0().truncate().child(playlist.name.clone()))
                .children(count.map(|text| self.quiet(text, cx))),
        )
    }

    fn destination_screen(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.busy.is_some();
        let to = self.from.other();
        let name = self.source.as_ref().map(|p| p.name.clone()).unwrap_or_default();
        let new = self.target.is_none();
        let mut list = column().gap_2().pl_6();
        for (i, playlist) in self.targets.iter().enumerate() {
            let label = match playlist.song_count {
                Some(n) => format!("{} ({})", playlist.name, songs(n)),
                None => playlist.name.clone(),
            };
            let selected = self.target.as_ref().is_some_and(|t| t.id == playlist.id);
            let chosen = playlist.clone();
            list = list.child(Radio::new(("target", i)).label(label).checked(selected).disabled(busy).on_change(cx.listener(
                move |this, _, _, cx| {
                    this.target = Some(chosen.clone());
                    cx.notify();
                },
            )));
        }
        column()
            .gap_4()
            .child(self.heading(
                format!("Where should \"{name}\" go in {}?", to.name()),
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
                        match to {
                            Service::Spotify => "The app copies the songs for you to paste into the playlist in the Spotify desktop app.",
                            Service::AppleMusic => "The app makes a small helper playlist, and you move its songs across in Apple Music.",
                        },
                        cx,
                    ))
                    .child(list),
            )
            .child(
                row()
                    .child(Button::new("back").outline().label("Back").on_click(cx.listener(|this, _, _, cx| this.go(Screen::Source, cx))))
                    .child(Button::new("review").primary().label("Find the songs").disabled(busy).on_click(cx.listener(|this, _, window, cx| this.review(window, cx)))),
            )
    }

    fn missing_list(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.plan.missing.is_empty() {
            return None;
        }
        let to = self.from.other();
        let linkable = self.screen == Screen::Review;
        let busy = self.busy.is_some();
        let mut card = self.card(cx).child(
            row()
                .justify_between()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("{} not matched", songs(self.plan.missing.len()))))
                .child(Button::new("copy-missing").outline().small().label("Copy list").on_click(cx.listener(|this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(this.plan.missing_text()));
                }))),
        );
        card = card.child(self.quiet(if linkable {
            format!("Search for each one in {}, then paste its link here to include it.", to.name())
        } else {
            format!("These weren't transferred. Search for each one in {} and add it yourself.", to.name())
        }, cx));
        for (i, track) in self.plan.missing.iter().enumerate() {
            let url = plan::search_url(to, track);
            card = card.child(
                row()
                    .child(self.song(track, cx))
                    .child(Button::new(("search", i)).ghost().small().label("Search").on_click(move |_, _, cx| cx.open_url(&url)))
                    .when(linkable && self.linking != Some(i), |r| {
                        r.child(Button::new(("link", i)).outline().small().label("Link song").disabled(busy).on_click(cx.listener(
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

    /// Apple Music songs the user has to add, each with a link.
    fn manual_list(&self, cx: &mut Context<Self>) -> Option<Div> {
        let manual = self.plan.manual();
        if self.from.other() != Service::AppleMusic || manual.is_empty() {
            return None;
        }
        let mut card = self
            .card(cx)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("{} to add yourself", songs(manual.len()))))
            .child(self.quiet("These are on Apple Music, but ListenBrainz can't add them. Open each one and add it to the playlist.", cx));
        for (i, (track, found)) in manual.iter().enumerate() {
            let url = plan::song_url(Service::AppleMusic, &found.id);
            card = card.child(
                row()
                    .child(self.song(track, cx))
                    .child(Button::new(("open-song", i)).ghost().small().label("Open").on_click(move |_, _, cx| cx.open_url(&url))),
            );
        }
        Some(card)
    }

    fn song(&self, track: &Track, cx: &Context<Self>) -> Div {
        column()
            .flex_1()
            .min_w_0()
            .child(div().truncate().child(track.title.clone()))
            .child(self.quiet(track.artist.clone(), cx).truncate())
    }

    fn unread_note(&self) -> Option<AnyElement> {
        match self.plan.unread {
            // Public pages seem to stop at 300 songs.
            Some(0) if self.from == Service::AppleMusic && self.plan.total() >= 300 => Some(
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
        let to = self.from.other();
        let count = self.plan.ready.len();
        let automatic = self.plan.automatic().len();
        let pasting = to == Service::Spotify && self.target.is_some();
        let usable = if pasting { count } else { automatic };
        let action = match (to, &self.target) {
            (Service::Spotify, Some(_)) => format!("Copy {}", songs(count)),
            (_, Some(_)) => "Create the helper playlist".to_string(),
            (_, None) => format!("Transfer {}", songs(automatic)),
        };
        let place = match &self.target {
            Some(t) => format!("\"{}\"", t.name),
            None => format!("a new private playlist called \"{}\"", self.new_name(cx)),
        };
        let mut ready = self
            .card(cx)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("{} ready", songs(count))));
        for (i, (track, found)) in self.plan.ready.iter().enumerate() {
            ready = ready.child(row().child(self.song(track, cx)).when(found.by_user, |r| {
                r.child(self.quiet("Linked by you", cx)).child(Button::new(("unlink", i)).ghost().small().label("Remove link").disabled(busy).on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.plan.unlink(i);
                        this.start_link(None, window, cx);
                    }),
                ))
            }));
        }
        let skipped = self.plan.already_there.len();
        column()
            .gap_4()
            .child(self.heading("Check before transferring", format!("Going to {place} in {}.", to.name()), cx))
            .children(self.unread_note())
            .when(self.unchecked, |s| {
                s.child(Alert::warning("unchecked", "The app couldn't read the playlist you're adding to, so some of these songs may already be in it."))
            })
            .when(skipped > 0, |s| s.child(self.quiet(format!("{} already in the playlist will be skipped.", songs(skipped)), cx)))
            .child(
                row()
                    .child(Button::new("back").outline().label("Back").disabled(busy).on_click(cx.listener(|this, _, _, cx| this.go(Screen::Destination, cx))))
                    .child(Button::new("transfer").primary().label(action).disabled(busy || usable == 0).on_click(cx.listener(|this, _, window, cx| this.transfer(window, cx)))),
            )
            .when(!pasting && automatic < count, |s| {
                let rest = count - automatic;
                s.child(self.quiet(
                    match to {
                        Service::Spotify => format!("ListenBrainz found {} it can't add by itself. The next screen shows how to paste them in.", songs(rest)),
                        Service::AppleMusic => format!("ListenBrainz found {} it can't add by itself. The next screen has a link to each one.", songs(rest)),
                    },
                    cx,
                ))
            })
            .children(self.missing_list(cx))
            .when(count > 0, |s| s.child(ready))
    }

    fn done_screen(&self, cx: &mut Context<Self>) -> Div {
        let result = &self.result;
        let detail = if result.steps.is_empty() { "New playlists can take a minute to appear." } else { "Follow these steps to finish:" };
        let mut steps = column().gap_3();
        for (i, text) in result.steps.iter().enumerate() {
            steps = steps.child(div().flex().gap_3().child(self.number(i + 1, cx)).child(div().flex_1().min_w_0().child(text.clone())));
        }
        let to = self.from.other();
        let manual = self.plan.manual();
        // Pasting into an existing playlist already covers every song.
        let left = if to == Service::Spotify && self.target.is_some() { 0 } else { manual.len() };
        let mut buttons = row();
        if to == Service::Spotify && left > 0 {
            buttons = buttons.child(Button::new("copy-rest").primary().label(format!("Copy {}", songs(left))).on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(plan::spotify_links(&manual)));
            }));
        }
        if let Some((label, url)) = result.link.clone() {
            let button = Button::new("open-result").label(label);
            let button = if left > 0 && to == Service::Spotify { button.outline() } else { button.primary() };
            buttons = buttons.child(button.on_click(move |_, _, cx| cx.open_url(&url)));
        }
        column()
            .gap_4()
            .child(self.heading(result.title.clone(), detail, cx))
            .children(result.warning.clone().map(|text| Alert::warning("result", text)))
            .child(steps)
            .child(buttons.child(Button::new("again").outline().label("Transfer another playlist").on_click(cx.listener(
                |this, _, window, cx| {
                    this.go(Screen::Source, cx);
                    this.load_playlists(window, cx);
                },
            ))))
            .children(self.unread_note())
            .children(self.manual_list(cx))
            .children(self.missing_list(cx))
    }
}

impl Render for App {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let screen = match self.screen {
            Screen::Setup => self.setup(cx),
            Screen::Source => self.source_screen(cx),
            Screen::Destination => self.destination_screen(cx),
            Screen::Review => self.review_screen(cx),
            Screen::Done => self.done_screen(cx),
        };
        let header = row()
            .flex_none()
            .justify_between()
            .px_6()
            .py_3()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(if self.demo { "Playlist Transfer (sample playlists)" } else { "Playlist Transfer" }))
            .when(self.screen != Screen::Setup, |header| {
                // Leaving mid-transfer would hide whether it worked.
                let locked = self.busy.is_some() && self.screen == Screen::Review;
                header.child(Button::new("setup").ghost().small().label("Setup guide").disabled(locked).on_click(cx.listener(|this, _, _, cx| this.go(Screen::Setup, cx))))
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
            row().px_6().py_3().bg(cx.theme().muted).child(Spinner::new()).child(text)
        });
        let error = self.error.clone().map(|text| {
            row()
                .px_6()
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
                    div().id(("screen", self.screen as usize)).size_full().p_6().overflow_y_scrollbar().child(screen),
                ),
            )
    }
}

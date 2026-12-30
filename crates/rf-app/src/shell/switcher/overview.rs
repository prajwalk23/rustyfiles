//! The task view: everything that is open, over the whole work area. The windows of one virtual desktop as large live pictures,
//! and under them a strip of the desktops, each a small screen with its windows where they stand. Pointing at a desktop shows its
//! windows, a click goes to it, a card dragged onto a desktop moves the window there. The places are
//! `rf_win::switcher::overview`'s, the desktops `rf_win::vdesk`'s; the pictures are DWM's, drawn over anything of ours.
//!
//! As with the Alt+Tab switcher, nothing exists while it is closed: the window is made at each opening.
//!
//! ON MORE THAN ONE SCREEN it opens on every one of them, each with the windows that are on that screen and its own row of desktops,
//! as the user asked for: one view on the screen under the pointer showed every screen's windows, and the desktops' small screens
//! only that one screen's. The view under the pointer has the keyboard, and a click on another takes it there; pointing at a desktop
//! on any of them shows that desktop on all of them; whatever closes one closes all.
//!
//! MOTION, as in Windows' own (and only with Settings' animations on): at the opening each window's picture comes from where the
//! window is to its card while the cards and the desktops' row fade in, and at the closing it goes back; cards slide to their new
//! places when the list changes; a picture dragged towards the desktops shrinks, and dropped on one it goes into that desktop's tile.
//! DWM draws the pictures, so every frame of a motion places them again (`ThumbSet::place_card`); what is ours is drawn at the same
//! places by GPUI.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::*;
use rf_ui::FluentBuilder as _;
use rf_ui::IconName as L;
use rf_win::dock::Rect;
use rf_win::dock::icons::icon_bgra_chain;
use rf_win::dock::panel as geo;
use rf_win::dock::system::MonitorInfo;
use rf_win::switcher::activate::{self, Win32Ops};
use rf_win::switcher::chord::Dir;
use rf_win::switcher::overview::{Overview, ease_out, ghost_share, mix, mix_rect, neighbour, plan, scaled};
use rf_win::switcher::thumbs::{Dwm, Picture, ThumbSet};
use rf_win::switcher::{ComRoute, Options, SwitchItem, watch};
use rf_win::vdesk::{self, Desk};

use super::view::{cached_icon, pointer_rests, remember_icon, to_image};
use crate::fluent_menu::{self, Item, Menu, MenuIcon};
use crate::t;
use crate::theme::Palette as ThemePalette;

/// How often an open task view looks at the foreground and the mouse (as the switcher does).
const WATCH_EVERY: Duration = Duration::from_millis(50);
/// How long the pointer rests on a desktop before its windows are shown.
const PEEK_AFTER: Duration = Duration::from_millis(300);
/// How long the chosen window and desktop are waited for (as in the switcher, issue 5515).
const ARRIVE_LIMIT: Duration = Duration::from_millis(1500);
/// How far the pointer has to go with a card before it is a drag and no longer a click (logical px).
const DRAG_AFTER: f32 = 8.0;
/// The width of the picture that follows the pointer (logical px).
const GHOST_W: f32 = 200.0;
/// The side of a desktop's background picture as it is asked for.
const WALLPAPER_PX: u32 = 384;
/// How long the opening, the closing, and the cards' sliding (a drop on a desktop included) take, ms.
const OPEN_MS: u64 = 240;
const CLOSE_MS: u64 = 180;
const SLIDE_MS: u64 = 220;
/// How often a motion places the pictures again.
const FRAME: Duration = Duration::from_millis(8);
/// How far the desktops' row rises as it comes in (logical px).
const RISE: f32 = 24.0;
/// How far above the desktops' row a dragged picture starts to shrink (logical px), and how much of its size it keeps over the row.
const SHRINK_REACH: f32 = 220.0;
const GHOST_SMALL: f32 = 0.5;

/// The open views, the one with the keyboard first.
struct Active(Vec<WindowHandle<OverviewView>>);
impl Global for Active {}

fn views(cx: &App) -> Vec<WindowHandle<OverviewView>> {
    cx.try_global::<Active>().map(|a| a.0.clone()).unwrap_or_default()
}

/// How it closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    /// Escape, a click on the empty background, the Task View button: the window that was in front gets its place back.
    Cancel,
    /// Something else took over: the foreground is left alone.
    Leave,
    /// A window was chosen; `desk` is its desktop when that is not the one in front.
    Window { hwnd: isize, desk: Option<u128> },
    /// A desktop was chosen; `top` is its most recently used window.
    Desktop { id: u128, top: Option<isize> },
}

pub fn is_open(cx: &App) -> bool {
    cx.has_global::<Active>()
}

/// Opens the task view on every screen, the one under the pointer with the keyboard; `keep` is the button that opened it (empty:
/// none). True when it is open.
pub fn open(keep: Rect, cx: &mut App) -> bool {
    if is_open(cx) {
        return true;
    }
    let started = Instant::now();
    let Some(main) = rf_win::switcher::monitor_at_cursor() else {
        log::warn!("task view: no monitor under the pointer");
        return false;
    };
    let screens = screens_from(main, rf_win::dock::monitors::displays().into_iter().map(|d| d.info).collect());
    let world = World::read(&screens.iter().map(|m| m.handle).collect::<Vec<_>>());
    let shown = world.current();
    let previous = rf_win::dock::foreground_root();
    let dark = rf_win::accent::system_is_dark();
    let blur = crate::settings::materials_available();
    let mut opened: Vec<(WindowHandle<OverviewView>, isize, Rect)> = Vec::new();
    for mon in screens {
        let display = DisplayId::new(mon.handle as u64);
        let size_logical = size(px(mon.work.width() as f32 / mon.scale()), px(mon.work.height() as f32 / mon.scale()));
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(Some(display), size_logical, cx))),
            display_id: Some(display),
            titlebar: None,
            focus: false,
            show: false,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: if blur { WindowBackgroundAppearance::Blurred } else { WindowBackgroundAppearance::Opaque },
            inactive_frame_interval: None,
            ..Default::default()
        };
        // (the first view that could be made has the keyboard and the watch)
        let main = opened.is_empty();
        let world = world.clone();
        match cx.open_window_sync(opts, move |window, cx| cx.new(|cx| OverviewView::new(mon, main, world, shown, previous, dark, blur, keep, window, cx))) {
            Ok(h) => {
                if let Ok((hwnd, work)) = h.update(cx, |v, _, _| (v.hwnd, v.layout.window)) {
                    opened.push((h, hwnd, work));
                }
            }
            Err(e) => log::error!("task view: cannot make the window for a screen: {e:#}"),
        }
    }
    if opened.is_empty() {
        return false;
    }
    cx.set_global(Active(opened.iter().map(|o| o.0).collect()));
    // (showing and focusing a window send it messages: from a task, with nothing borrowed)
    cx.spawn(async move |cx| {
        // (the one with the keyboard last, so that it ends up in front)
        for &(_, hwnd, work) in opened.iter().rev() {
            rf_win::window::set_dark_mode(hwnd, dark);
            rf_win::switcher::mark_shell_window(hwnd);
            geo::show_at(hwnd, work);
            // (twice, for a monitor of another scale than the one the window was made at: issue 282)
            geo::show_at(hwnd, work);
        }
        rf_win::window::bring_to_front_quietly(opened[0].1);
        cx.update(|cx| {
            for (h, _, _) in &opened {
                let _ = h.update(cx, |v, window, cx| v.on_shown(window, cx));
            }
        });
        log::info!("task view: opened on {} screen(s) in {:?}", opened.len(), started.elapsed());
    })
    .detach();
    true
}

/// The screens to open on: `main` (the one under the pointer) first, then the others in the order given. `main` is there even when
/// the list of screens leaves it out, and no screen is there twice.
fn screens_from(main: MonitorInfo, all: Vec<MonitorInfo>) -> Vec<MonitorInfo> {
    let mut out = vec![main];
    for m in all {
        if !out.iter().any(|o| o.handle == m.handle) {
            out.push(m);
        }
    }
    out
}

/// The next card (Win+Tab again with no Explorer, as the switcher there does, issue 4366).
pub fn step(cx: &mut App) {
    let Some(handle) = views(cx).first().copied() else { return };
    let _ = handle.update(cx, |v, _, cx| v.step(false, cx));
}

/// Closes it. Does nothing when it is closed.
pub fn close(how: Exit, cx: &mut App) {
    let Some(handles) = cx.try_global::<Active>().map(|a| a.0.clone()) else { return };
    cx.remove_global::<Active>();
    // (every view at once, so that none starts anything more; something else that took over is not waited for)
    let animate = crate::settings::animations() && !matches!(how, Exit::Leave);
    for h in &handles {
        let _ = h.update(cx, |v, _, cx| {
            v.closing = true;
            v.peek = None;
            v.drag = None;
            if animate {
                let m = v.closing_motion(how);
                v.play(m, cx);
            }
        });
    }
    cx.spawn(async move |cx| {
        // (the view stays, and keeps the foreground, until the chosen desktop and window are there; on a thread of its own, as
        // bringing forward a window whose program hangs may take as long as the program does)
        let (desk, front) = match how {
            Exit::Window { hwnd, desk } => (desk, Some(hwnd)),
            Exit::Desktop { id, top } => (Some(id), top),
            Exit::Cancel | Exit::Leave => (None, None),
        };
        let arriving = (desk.is_some() || front.is_some()).then(|| {
            let (tx, rx) = futures::channel::oneshot::channel();
            std::thread::spawn(move || {
                if let Some(id) = desk {
                    vdesk::switch(id);
                }
                if let Some(hwnd) = front {
                    activate::activate(&mut Win32Ops, hwnd);
                }
                let _ = tx.send(());
            });
            rx
        });
        // (the chosen window comes forward under the views while their pictures go back to it)
        if animate {
            cx.background_executor().timer(Duration::from_millis(CLOSE_MS)).await;
        }
        if let Some(rx) = arriving {
            let limit = cx.background_executor().timer(ARRIVE_LIMIT);
            super::within(rx, limit).await;
        }
        // (read before the views go: one of them in front means the task view was, and the window before it gets its place back)
        let fg = rf_win::dock::foreground_root();
        let gone: Vec<(isize, isize)> = cx.update(|cx| {
            handles
                .iter()
                .filter_map(|h| {
                    h.update(cx, |v, window, cx| {
                        if fluent_menu::is_open_for(v.wid, cx) {
                            fluent_menu::close(window, cx);
                        }
                        let ids = (v.hwnd, v.previous);
                        v.teardown();
                        window.remove_window();
                        ids
                    })
                    .ok()
                })
                .collect()
        });
        if let (Some(&(hwnd, previous)), Exit::Cancel) = (gone.first(), how) {
            let fg = if gone.iter().any(|g| g.0 == fg) { hwnd } else { fg };
            if let Some(target) = geo::restore_to(previous, fg, hwnd, geo::exists(previous)) {
                geo::give_back(target);
            }
        }
    })
    .detach();
}

/// One open window: what the switcher lists of it, its desktop, where it stands and the screen whose view shows it.
#[derive(Clone)]
struct Win {
    item: SwitchItem,
    desk: usize,
    place: Option<(Rect, bool)>,
    screen: isize,
}

impl Win {
    fn shape(&self) -> (i32, i32) {
        self.place.map_or((16, 10), |(r, _)| (r.width(), r.height()))
    }

    /// Whether DWM is asked for a remembered picture only (nothing of a minimized or suspended window is drawn live).
    fn still(&self) -> bool {
        self.item.minimized || self.item.suspended
    }
}

/// The desktops and the windows, read once for all the views.
#[derive(Clone)]
struct World {
    /// Empty with no Explorer: there are no virtual desktops then.
    desks: Vec<Desk>,
    wins: Vec<Win>,
    /// Windows can be moved between desktops.
    can_move: bool,
}

impl World {
    /// `screens`: the views' monitors, the one with the keyboard first.
    fn read(screens: &[isize]) -> World {
        let explorer = rf_win::desktop::showdesktop::explorer_running();
        let desks = if explorer { vdesk::list() } else { Vec::new() };
        let wins = gather(&desks, screens);
        World { desks, wins, can_move: explorer && vdesk::direct() }
    }

    fn current(&self) -> usize {
        self.desks.iter().position(|d| d.current).unwrap_or(0)
    }
}

/// The view a window is shown in: the one of the monitor it is on (a minimized one: the monitor it comes back on), else the first,
/// which has the keyboard.
fn screen_of(on: Option<isize>, screens: &[isize]) -> isize {
    on.filter(|s| screens.contains(s)).or_else(|| screens.first().copied()).unwrap_or(0)
}

/// The open windows, each on its desktop and screen (most recently used first).
fn gather(desks: &[Desk], screens: &[isize]) -> Vec<Win> {
    let listing = rf_win::switcher::list(ComRoute::OwnThread, Options { other_desktops: true });
    let elsewhere: Vec<isize> = listing.items.iter().filter(|i| i.other_desktop).map(|i| i.hwnd).collect();
    let ids = vdesk::of_windows(elsewhere);
    let current = desks.iter().position(|d| d.current).unwrap_or(0);
    listing
        .items
        .into_iter()
        .filter_map(|item| {
            let desk = if item.other_desktop { desks.iter().position(|d| Some(&d.id) == ids.get(&item.hwnd))? } else { current };
            let place = vdesk::window_place(item.hwnd);
            let screen = screen_of(rf_win::dock::monitors::monitor_of_window(item.hwnd), screens);
            Some(Win { item, desk, place, screen })
        })
        .collect()
}

/// The windows of `desk` on `screen`, as places in `wins`; `places` holds each window's desktop and screen.
fn on_desk(places: impl Iterator<Item = (usize, isize)>, desk: usize, screen: isize) -> Vec<usize> {
    places.enumerate().filter(|&(_, p)| p == (desk, screen)).map(|(i, _)| i).collect()
}

/// One open view as the watch sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    hwnd: isize,
    rect: Rect,
    /// Its menu or an order of its own keeps it open.
    held: bool,
}

/// What the watch takes for the task view's one window.
#[derive(Clone, Copy, Debug, PartialEq)]
struct AsOne {
    hwnd: isize,
    foreground: isize,
    rect: Rect,
    held: bool,
}

/// All the views as one window for the watch (`watch::should_dismiss_for`): the first stands for them all, any of them in front is
/// the task view in front, a click inside any of them is a click inside, and what holds one holds all. `seen` is never empty.
fn as_one(seen: &[Seen], foreground: isize, cursor: Option<(i32, i32)>) -> AsOne {
    let first = seen[0];
    let ours = foreground != 0 && seen.iter().any(|s| s.hwnd == foreground);
    let under = cursor.and_then(|(x, y)| seen.iter().find(|s| s.rect.contains(x, y)));
    AsOne { hwnd: first.hwnd, foreground: if ours { first.hwnd } else { foreground }, rect: under.map_or(first.rect, |s| s.rect), held: seen.iter().any(|s| s.held) }
}

/// Every view shows the desktop `desk`.
fn show_desk_everywhere(desk: usize, cx: &mut App) {
    for h in views(cx) {
        let _ = h.update(cx, |v, _, cx| v.show(desk, cx));
    }
}

/// Reads the desktops and the windows again, once, for every view.
fn refresh_everywhere(cx: &mut App) {
    let handles = views(cx);
    let screens: Vec<isize> = handles.iter().filter_map(|h| h.read_with(cx, |v, _| v.mon.handle).ok()).collect();
    if screens.is_empty() {
        return;
    }
    let world = World::read(&screens);
    for h in &handles {
        let _ = h.update(cx, |v, _, cx| {
            if !v.closing {
                v.set_world(world.clone());
                v.rearrange(cx);
            }
        });
    }
}

/// A card under the pointer while the button is held.
struct Drag {
    /// The card (an index into `cards`).
    card: usize,
    from: (i32, i32),
    at: (i32, i32),
    /// It has gone far enough to be a drag.
    moving: bool,
    ghost: Option<ThumbSet<Dwm>>,
}

/// One card's way through a motion: its frame (the card and its title), its live picture's box when that has a way of its own
/// (from and to where the window stands on the screen), and how opaque each is.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Way {
    frame: (Rect, Rect),
    pic: Option<(Rect, Rect)>,
    alpha: (f32, f32),
    pic_alpha: (f32, f32),
}

impl Way {
    fn rests(&self) -> bool {
        self.frame.0 == self.frame.1 && self.pic.is_none_or(|(a, b)| a == b) && self.alpha.0 == self.alpha.1 && self.pic_alpha.0 == self.pic_alpha.1
    }
}

/// What moves, since when and for how long. Where it ends is the layout.
struct Motion {
    start: Instant,
    ms: f32,
    /// By card, in the order of `cards`.
    ways: Vec<Way>,
    /// The desktops' row and the small pictures on it: how opaque, and how far below its place (device px).
    strip: (f32, f32),
    strip_dy: (i32, i32),
    /// The background.
    back: (f32, f32),
    /// The picture of a window dropped on a desktop, on its way into that desktop's tile.
    ghost: Option<(Rect, Rect)>,
}

impl Motion {
    fn new(ms: u64, ways: Vec<Way>) -> Motion {
        Motion { start: Instant::now(), ms: ms as f32, ways, strip: (1.0, 1.0), strip_dy: (0, 0), back: (1.0, 1.0), ghost: None }
    }

    fn over(&self) -> bool {
        self.start.elapsed().as_secs_f32() * 1000.0 >= self.ms
    }

    /// How far along it is now, eased: 0 at the start, 1 at the end.
    fn t(&self) -> f32 {
        if self.over() { 1.0 } else { ease_out(self.start.elapsed().as_secs_f32() * 1000.0 / self.ms) }
    }
}

fn moved(r: Rect, dx: i32, dy: i32) -> Rect {
    Rect::new(r.left + dx, r.top + dy, r.right + dx, r.bottom + dy)
}

/// 0 to 1 as DWM takes an opacity.
fn opacity(a: f32) -> u8 {
    (a.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// How each card goes from the layout before to the layout now: one that was there slides from where it was, a new one grows in
/// where it now stands. `before` and `now`: each card's window and frame.
fn slide_ways(before: &[(isize, Rect)], now: &[(isize, Rect)]) -> Vec<Way> {
    now.iter()
        .map(|&(hwnd, rest)| match before.iter().find(|(b, _)| *b == hwnd) {
            Some(&(_, was)) => Way { frame: (was, rest), pic: None, alpha: (1.0, 1.0), pic_alpha: (1.0, 1.0) },
            None => Way { frame: (scaled(rest, 0.92), rest), pic: None, alpha: (0.0, 1.0), pic_alpha: (0.0, 1.0) },
        })
        .collect()
}

pub struct OverviewView {
    hwnd: isize,
    wid: WindowId,
    mon: MonitorInfo,
    /// It has the watch that closes them all (the first view made).
    main: bool,
    wins: Vec<Win>,
    /// Empty with no Explorer: there are no virtual desktops then.
    desks: Vec<Desk>,
    /// Windows can be moved between desktops.
    can_move: bool,
    /// The desktop whose windows are shown.
    shown: usize,
    /// The windows of that desktop which have a card, as places in `wins`.
    cards: Vec<usize>,
    selected: usize,
    layout: Overview,
    thumbs: Option<ThumbSet<Dwm>>,
    /// The small pictures on the desktops' tiles, as they were given to `thumbs` (first in it, before the cards').
    minis: Vec<Rect>,
    /// Where the client area starts in the window (its invisible frame): DWM places the pictures from the window's corner.
    origin: (i32, i32),
    /// Each card's window, for the next arrangement to find where it was.
    card_hwnds: Vec<isize>,
    /// Windows dropped on another desktop: no card here while that is being done (the next reading puts them where they are).
    gone: Vec<isize>,
    motion: Option<Motion>,
    /// The picture of a window dropped on a desktop, while it goes into the tile.
    ghost_fly: Option<ThumbSet<Dwm>>,
    _motion: Option<Task<()>>,
    /// Whether each card has a live picture.
    live: Vec<bool>,
    /// The window is on the screen: pictures can be registered.
    ready: bool,
    drag: Option<Drag>,
    /// The desktop the pointer rests on, and the wait before it is shown.
    peek: Option<(usize, Task<()>)>,
    /// Where the pointer was at the opening: it has to leave there before hovering shows a desktop.
    pointer_rest: Option<(i32, i32)>,
    previous: isize,
    dark: bool,
    blur: bool,
    keep: Rect,
    icons: HashMap<String, Arc<RenderImage>>,
    wallpapers: HashMap<PathBuf, Arc<RenderImage>>,
    /// While desktops are being changed the foreground moves about: losing it means nothing until then.
    hold_until: Option<Instant>,
    closing: bool,
    focus: FocusHandle,
    _guard: Option<Task<()>>,
    _tasks: Vec<Task<()>>,
    _subs: Vec<Subscription>,
}

impl OverviewView {
    #[allow(clippy::too_many_arguments)]
    fn new(mon: MonitorInfo, main: bool, world: World, shown: usize, previous: isize, dark: bool, blur: bool, keep: Rect, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // (the screen clicked takes the keyboard; losing it is the main view's watch's to judge, as another view taking it is no leaving)
        let sub = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                window.focus(&this.focus, cx);
                cx.notify();
            }
        });
        // Alt+F4 cancels; the window is not destroyed by the system
        window.on_window_should_close(cx, |_, cx| {
            cx.defer(|cx| close(Exit::Cancel, cx));
            false
        });
        let mut this = OverviewView {
            hwnd: crate::look::window::hwnd_of(window),
            wid: window.window_handle().window_id(),
            mon,
            main,
            wins: Vec::new(),
            desks: Vec::new(),
            can_move: false,
            shown: 0,
            cards: Vec::new(),
            selected: 0,
            layout: plan(&[], 0, mon.work, mon.rect, mon.scale()),
            thumbs: None,
            minis: Vec::new(),
            origin: (0, 0),
            card_hwnds: Vec::new(),
            gone: Vec::new(),
            motion: None,
            ghost_fly: None,
            _motion: None,
            live: Vec::new(),
            ready: false,
            drag: None,
            peek: None,
            pointer_rest: geo::cursor(),
            previous,
            dark,
            blur,
            keep,
            icons: HashMap::new(),
            wallpapers: HashMap::new(),
            hold_until: None,
            closing: false,
            focus: cx.focus_handle(),
            _guard: None,
            _tasks: Vec::new(),
            _subs: vec![sub],
        };
        this.set_world(world);
        this.shown = shown.min(this.desks.len().saturating_sub(1));
        this.arrange();
        this
    }

    fn on_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.ready = true;
        // (the window is where it goes now: its frame can be measured)
        self.origin = geo::client_origin_in_window(self.hwnd);
        self.show_pictures();
        let opening = self.opening();
        self.play(opening, cx);
        if self.main {
            window.focus(&self.focus, cx);
            self.start_guard(cx);
        }
        self.load(cx);
        cx.notify();
    }

    fn teardown(&mut self) {
        self.drag = None;
        self.peek = None;
        self._motion = None;
        self.motion = None;
        self.ghost_fly = None;
        self.thumbs = None;
        self._guard = None;
        self._tasks.clear();
        rf_win::switcher::unmark_shell_window(self.hwnd);
    }

    fn held(&self, cx: &App) -> bool {
        fluent_menu::is_open_for(self.wid, cx) || self.hold_until.is_some_and(|t| Instant::now() < t)
    }

    /// Takes the desktops and windows read for all the views.
    fn set_world(&mut self, world: World) {
        self.desks = world.desks;
        self.wins = world.wins;
        self.can_move = world.can_move;
        self.shown = self.shown.min(self.desks.len().saturating_sub(1));
        // (a fresh reading says where they are now)
        self.gone.clear();
    }

    /// Lays out the cards of the desktop shown: its windows on this screen.
    fn arrange(&mut self) {
        let mut cards = on_desk(self.wins.iter().map(|w| (w.desk, w.screen)), self.shown, self.mon.handle);
        cards.retain(|&i| !self.gone.contains(&self.wins[i].item.hwnd));
        let shapes: Vec<(i32, i32)> = cards.iter().map(|&i| self.wins[i].shape()).collect();
        self.layout = plan(&shapes, self.desks.len(), self.mon.work, self.mon.rect, self.mon.scale());
        cards.truncate(self.layout.cards.len());
        self.card_hwnds = cards.iter().map(|&i| self.wins[i].item.hwnd).collect();
        self.cards = cards;
        self.selected = self.selected.min(self.cards.len().saturating_sub(1));
        self.live = vec![false; self.cards.len()];
    }

    /// The live pictures: the small windows on the desktops' tiles, then the cards' (one set, so that an arrangement replaces all).
    fn show_pictures(&mut self) {
        self.thumbs = None;
        if !self.ready {
            return;
        }
        let mut wanted: Vec<(isize, bool, Rect)> = Vec::new();
        for desk in 0..self.desks.len() {
            // (least recently used first: the later picture is drawn on top, as the windows lie)
            for win in self.wins.iter().rev().filter(|w| w.desk == desk && w.screen == self.mon.handle && !w.item.minimized) {
                if let Some(at) = win.place.and_then(|(r, _)| self.layout.miniature(desk, self.mon.rect, r)) {
                    wanted.push((win.item.hwnd, false, at));
                }
            }
        }
        let small = wanted.len();
        self.minis = wanted.iter().map(|w| w.2).collect();
        wanted.extend(self.cards.iter().enumerate().map(|(card, &i)| (self.wins[i].item.hwnd, self.wins[i].still(), self.layout.picture(card))));
        let mut set = ThumbSet::new(Dwm, self.hwnd).with_origin(self.origin);
        self.live = set.show(&wanted).into_iter().skip(small).map(|p| matches!(p, Picture::Live(_))).collect();
        self.thumbs = Some(set);
    }

    /// Lays the cards out again; they slide there from where they were.
    fn rearrange(&mut self, cx: &mut Context<Self>) {
        self.drag = None;
        let before: Vec<(isize, Rect)> = self.card_hwnds.iter().copied().zip(self.layout.cards.iter().copied()).collect();
        self.arrange();
        self.show_pictures();
        self.load(cx);
        let now: Vec<(isize, Rect)> = self.card_hwnds.iter().copied().zip(self.layout.cards.iter().copied()).collect();
        let ways = slide_ways(&before, &now);
        if ways.iter().any(|w| !w.rests()) {
            self.play(Motion::new(SLIDE_MS, ways), cx);
        } else {
            self.motion = None;
            self._motion = None;
        }
        cx.notify();
    }

    // ---------------------------------------------------------------- motion

    /// Where window `w` (a place in `wins`) stands, in this view's client px; none for a minimized one.
    fn on_screen(&self, w: usize) -> Option<Rect> {
        let (r, minimized) = self.wins[w].place?;
        (!minimized).then(|| moved(r, -self.mon.work.left, -self.mon.work.top))
    }

    fn rise(&self) -> i32 {
        (RISE * self.layout.scale).round() as i32
    }

    /// The opening: each window's picture comes from where the window stands to its card; the cards and the desktops' row fade in,
    /// the row rising a little.
    fn opening(&self) -> Motion {
        let ways = (0..self.cards.len())
            .map(|i| {
                let rest = self.layout.cards[i];
                let from = self.on_screen(self.cards[i]);
                Way { frame: (rest, rest), pic: from.map(|f| (f, self.layout.picture(i))), alpha: (0.0, 1.0), pic_alpha: (if from.is_some() { 1.0 } else { 0.0 }, 1.0) }
            })
            .collect();
        Motion { strip: (0.0, 1.0), strip_dy: (self.rise(), 0), back: (0.0, 1.0), ..Motion::new(OPEN_MS, ways) }
    }

    /// The closing: the pictures go back to where their windows stand (the chosen one too), everything else fades. A desktop that is
    /// not the one in front only fades: its windows are not on the screen.
    fn closing_motion(&self, how: Exit) -> Motion {
        let home = self.desks.get(self.shown).is_none_or(|d| d.current) && !matches!(how, Exit::Desktop { .. });
        let ways = (0..self.cards.len())
            .map(|i| {
                let rest = self.layout.cards[i];
                let to = if home { self.on_screen(self.cards[i]) } else { None };
                Way { frame: (rest, rest), pic: to.map(|t| (self.layout.picture(i), t)), alpha: (1.0, 0.0), pic_alpha: (1.0, if to.is_some() { 1.0 } else { 0.0 }) }
            })
            .collect();
        Motion { strip: (1.0, 0.0), strip_dy: (0, self.rise()), back: (1.0, 0.0), ..Motion::new(CLOSE_MS, ways) }
    }

    /// Plays `m`. With animations off nothing moves: everything is at its place already.
    fn play(&mut self, m: Motion, cx: &mut Context<Self>) {
        if !crate::settings::animations() {
            self.motion = None;
            self._motion = None;
            self.ghost_fly = None;
            return;
        }
        self.motion = Some(m);
        self.frame();
        self._motion = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(FRAME).await;
                let more = this.update(cx, |this, cx| {
                    let more = this.frame();
                    cx.notify();
                    more
                });
                if !more.unwrap_or(false) {
                    break;
                }
            }
        }));
        cx.notify();
    }

    /// Puts the live pictures where the motion has them now. False once it is over: they are at their places then.
    fn frame(&mut self) -> bool {
        let Some(m) = self.motion.as_ref() else { return false };
        let (over, t) = (m.over(), m.t());
        let (a, dy) = (mix(m.strip.0, m.strip.1, t), mix(m.strip_dy.0 as f32, m.strip_dy.1 as f32, t).round() as i32);
        if let Some(set) = self.thumbs.as_mut() {
            for (j, r) in self.minis.iter().enumerate() {
                set.place_card(j, moved(*r, 0, dy), opacity(a));
            }
            for (i, w) in m.ways.iter().enumerate() {
                let frame = mix_rect(w.frame.0, w.frame.1, t);
                let pic = w.pic.map_or_else(|| self.layout.picture_in(frame), |(p, q)| mix_rect(p, q, t));
                set.place_card(self.minis.len() + i, pic, opacity(mix(w.pic_alpha.0, w.pic_alpha.1, t)));
            }
        }
        if let (Some((p, q)), Some(set)) = (m.ghost, self.ghost_fly.as_mut()) {
            // (it fades over the last third of its way, as it settles into the tile)
            set.place_card(0, mix_rect(p, q, t), opacity((1.0 - t) * 3.0));
        }
        if over {
            self.motion = None;
            self.ghost_fly = None;
        }
        !over
    }

    /// How far along the motion is (none: nothing moves).
    fn now_t(&self) -> Option<f32> {
        self.motion.as_ref().map(Motion::t)
    }

    /// Card `i` as it is drawn now: its frame and how opaque it is.
    fn card_at(&self, i: usize, t: Option<f32>) -> (Rect, f32) {
        let rest = self.layout.cards[i];
        match (self.motion.as_ref().and_then(|m| m.ways.get(i)), t) {
            (Some(w), Some(t)) => (mix_rect(w.frame.0, w.frame.1, t), mix(w.alpha.0, w.alpha.1, t)),
            _ => (rest, 1.0),
        }
    }

    /// The desktops' row now: how opaque, how far below its place; and the background's opacity.
    fn strip_and_back(&self, t: Option<f32>) -> (f32, i32, f32) {
        match (self.motion.as_ref(), t) {
            (Some(m), Some(t)) => (mix(m.strip.0, m.strip.1, t), mix(m.strip_dy.0 as f32, m.strip_dy.1 as f32, t).round() as i32, mix(m.back.0, m.back.1, t)),
            _ => (1.0, 0, 1.0),
        }
    }

    /// The icons of the apps and the desktops' backgrounds that are not known yet, on worker threads.
    fn load(&mut self, cx: &mut Context<Self>) {
        let side = self.icon_side();
        let mut icons: Vec<(String, bool, Vec<rf_win::dock::IconSource>)> = Vec::new();
        for win in &self.wins {
            let key = win.item.icon_key(side);
            if self.icons.contains_key(&key) || icons.iter().any(|(k, _, _)| *k == key) {
                continue;
            }
            let stable = win.item.icon_key_is_stable();
            if let Some(img) = stable.then(|| cached_icon(&key)).flatten() {
                self.icons.insert(key, img);
                continue;
            }
            icons.push((key, stable, win.item.icon_chain()));
        }
        for (key, stable, chain) in icons {
            let task = cx.spawn(async move |this, cx| {
                let bgra = cx.background_executor().spawn(async move { icon_bgra_chain(&chain, side).ok() }).await;
                if let Some(img) = bgra.and_then(to_image) {
                    if stable {
                        remember_icon(key.clone(), img.clone());
                    }
                    let _ = this.update(cx, |this, cx| {
                        this.icons.insert(key, img);
                        cx.notify();
                    });
                }
            });
            self._tasks.push(task);
        }
        let mut pictures: Vec<PathBuf> = self.desks.iter().filter_map(|d| d.wallpaper.clone()).filter(|p| !self.wallpapers.contains_key(p)).collect();
        pictures.sort();
        pictures.dedup();
        for path in pictures {
            let task = cx.spawn(async move |this, cx| {
                let from = path.clone();
                let bgra = cx.background_executor().spawn(async move { rf_win::thumbs::picture_only(&from, WALLPAPER_PX) }).await;
                if let Some(img) = bgra.and_then(to_image) {
                    let _ = this.update(cx, |this, cx| {
                        this.wallpapers.insert(path, img);
                        cx.notify();
                    });
                }
            });
            self._tasks.push(task);
        }
    }

    fn icon_side(&self) -> u32 {
        (48.0 * self.mon.scale()).round() as u32
    }

    /// While it is open: a click outside every view puts them away, and so does a foreground that stays somebody else's. Only the
    /// main view runs it, and it looks at all of them.
    fn start_guard(&mut self, cx: &mut Context<Self>) {
        let mut grace_since = Instant::now();
        let keep = self.keep;
        self._guard = Some(cx.spawn(async move |this, cx| {
            let mut was_down = geo::any_button_down();
            let mut been_front = false;
            loop {
                cx.background_executor().timer(WATCH_EVERY).await;
                if this.update(cx, |_, _| ()).is_err() {
                    break;
                }
                let seen: Vec<Seen> = cx.update(|cx| views(cx).iter().filter_map(|h| h.read_with(cx, |v, cx| Seen { hwnd: v.hwnd, rect: v.layout.window, held: v.held(cx) }).ok()).collect());
                if seen.is_empty() {
                    break;
                }
                let cursor = geo::cursor();
                let one = as_one(&seen, rf_win::dock::foreground_root(), cursor);
                if one.held {
                    been_front = false;
                    grace_since = Instant::now();
                }
                been_front |= !one.held && one.foreground == one.hwnd;
                let down = geo::any_button_down();
                let look = watch::Look {
                    hwnd: one.hwnd,
                    foreground: one.foreground,
                    been_front,
                    since_open_ms: grace_since.elapsed().as_millis() as u64,
                    was_down,
                    down,
                    cursor,
                    rect: one.rect,
                    keep,
                };
                was_down = down;
                if watch::should_dismiss_for(&look, false, one.held) {
                    let _ = this.update(cx, |this, cx| this.finish(Exit::Leave, cx));
                    break;
                }
            }
        }));
    }

    // ---------------------------------------------------------------- what happens

    fn finish(&mut self, how: Exit, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.closing = true;
        cx.defer(move |cx| close(how, cx));
    }

    fn step(&mut self, backwards: bool, cx: &mut Context<Self>) {
        let dir = if backwards { Dir::Left } else { Dir::Right };
        self.go_along(dir, cx);
    }

    fn go_along(&mut self, dir: Dir, cx: &mut Context<Self>) {
        self.selected = neighbour(&self.layout.cards[..self.cards.len()], self.selected, dir);
        cx.notify();
    }

    fn choose(&mut self, card: usize, cx: &mut Context<Self>) {
        let Some(win) = self.cards.get(card).map(|&i| &self.wins[i]) else { return };
        let desk = self.desks.get(win.desk).filter(|d| !d.current).map(|d| d.id);
        self.finish(Exit::Window { hwnd: win.item.hwnd, desk }, cx);
    }

    fn go_to(&mut self, desk: usize, cx: &mut Context<Self>) {
        let Some(d) = self.desks.get(desk) else { return };
        if d.current {
            return self.finish(Exit::Cancel, cx);
        }
        let top = self.wins.iter().find(|w| w.desk == desk && !w.item.minimized).map(|w| w.item.hwnd);
        self.finish(Exit::Desktop { id: d.id, top }, cx);
    }

    /// Shows the desktop `desk`, on every screen.
    fn show_desk(&mut self, desk: usize, cx: &mut Context<Self>) {
        self.peek = None;
        if desk < self.desks.len() && desk != self.shown {
            cx.defer(move |cx| show_desk_everywhere(desk, cx));
        }
    }

    /// This view's part of [`Self::show_desk`].
    fn show(&mut self, desk: usize, cx: &mut Context<Self>) {
        if self.closing || desk >= self.desks.len() || desk == self.shown {
            return;
        }
        self.shown = desk;
        self.selected = 0;
        self.rearrange(cx);
    }

    /// Gives the shell an order on a worker thread and reads everything again once it has been carried out.
    fn order(&mut self, job: impl FnOnce() + Send + 'static, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.peek = None;
        self.drag = None;
        self.hold_until = Some(Instant::now() + Duration::from_secs(6));
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().spawn(async move { job() }).await;
            // (Windows writes the desktops down, and a closed window goes, a moment after the answer)
            cx.background_executor().timer(Duration::from_millis(300)).await;
            let still = this.update(cx, |this, _| {
                if !this.closing {
                    this.hold_until = Some(Instant::now() + Duration::from_millis(400));
                    rf_win::window::bring_to_front_quietly(this.hwnd);
                }
                !this.closing
            });
            if still.unwrap_or(false) {
                cx.update(refresh_everywhere);
            }
        });
        self._tasks.push(task);
    }

    fn close_window(&mut self, card: usize, cx: &mut Context<Self>) {
        let Some(item) = self.cards.get(card).map(|&i| &self.wins[i].item) else { return };
        let (hwnd, pid) = (item.hwnd, item.pid);
        // (the switcher's own switch: a look at the new layout without closing anybody's window)
        let dry = std::env::var_os("RUSTYFILES_SWITCHER_DRY_CLOSE").is_some();
        self.order(
            move || {
                if !dry {
                    rf_win::dock::winops::close_window(rf_win::dock::winops::WinRef { hwnd, pid });
                }
            },
            cx,
        );
    }

    fn new_desktop(&mut self, cx: &mut Context<Self>) {
        self.order(
            || {
                vdesk::create();
            },
            cx,
        );
    }

    fn close_desktop(&mut self, desk: usize, cx: &mut Context<Self>) {
        if self.desks.len() < 2 {
            return;
        }
        let Some(id) = self.desks.get(desk).map(|d| d.id) else { return };
        let fallback = self.desks[if desk == 0 { 1 } else { desk - 1 }].id;
        self.order(
            move || {
                vdesk::remove(id, fallback);
            },
            cx,
        );
    }

    /// Puts a window on the desktop `desk`, or on a new one for the place after the last.
    fn move_to(&mut self, hwnd: isize, desk: usize, cx: &mut Context<Self>) {
        let to = self.desks.get(desk).map(|d| d.id);
        self.order(
            move || {
                if let Some(id) = to.or_else(vdesk::create) {
                    vdesk::move_window(hwnd, id);
                }
            },
            cx,
        );
    }

    fn desk_name(&self, desk: usize) -> SharedString {
        match self.desks.get(desk).and_then(|d| d.name.clone()) {
            Some(name) => name.into(),
            None => t!("Masaüstü {n}").replace("{n}", &(desk + 1).to_string()).into(),
        }
    }

    fn card_menu(&mut self, card: usize, pos: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let Some((hwnd, on)) = self.cards.get(card).map(|&i| (self.wins[i].item.hwnd, self.wins[i].desk)) else { return };
        self.selected = card;
        let me = cx.entity().downgrade();
        let mut items: Vec<Item> = Vec::new();
        if self.can_move {
            for desk in (0..=self.desks.len()).filter(|&d| d != on) {
                let label: SharedString = if desk == self.desks.len() {
                    t!("Yeni masaüstüne taşı").into()
                } else {
                    t!("“{ad}” masaüstüne taşı").replace("{ad}", &self.desk_name(desk)).into()
                };
                let me = me.clone();
                items.push(Item::action(label, MenuIcon::Lucide(L::AppWindow), move |_, cx| {
                    let _ = me.update(cx, |this, cx| this.move_to(hwnd, desk, cx));
                }));
            }
            items.push(Item::Separator);
        }
        items.push(Item::action(t!("Pencereyi kapat"), MenuIcon::Lucide(L::X), move |_, cx| {
            let _ = me.update(cx, |this, cx| {
                if let Some(card) = this.cards.iter().position(|&i| this.wins[i].item.hwnd == hwnd) {
                    this.close_window(card, cx);
                }
            });
        }));
        fluent_menu::show(Menu { quick: Vec::new(), items }, pos, window, cx);
        cx.notify();
    }

    fn key_down(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        if self.closing || fluent_menu::is_open_for(self.wid, cx) {
            return;
        }
        let m = &ev.keystroke.modifiers;
        let key = ev.keystroke.key.as_str();
        match key {
            "escape" => self.finish(Exit::Cancel, cx),
            "enter" | "space" if m.control || self.cards.is_empty() => self.go_to(self.shown, cx),
            "enter" | "space" => self.choose(self.selected, cx),
            "tab" => self.step(m.shift, cx),
            "left" | "right" if m.control && !self.desks.is_empty() => {
                let n = self.desks.len();
                let to = (self.shown + if key == "left" { n - 1 } else { 1 }) % n;
                self.show_desk(to, cx);
            }
            "left" => self.go_along(Dir::Left, cx),
            "right" => self.go_along(Dir::Right, cx),
            "up" => self.go_along(Dir::Up, cx),
            "down" => self.go_along(Dir::Down, cx),
            "delete" => self.close_window(self.selected, cx),
            "w" if m.control => self.close_window(self.selected, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The pointer's place in the window, device px.
    fn device(&self, p: Point<Pixels>) -> (i32, i32) {
        let k = self.layout.scale;
        ((f32::from(p.x) * k) as i32, (f32::from(p.y) * k) as i32)
    }

    fn ghost_box(&self, at: (i32, i32)) -> Rect {
        let reach = (SHRINK_REACH * self.layout.scale) as i32;
        let w = (GHOST_W * self.layout.scale * ghost_share(at.1, self.layout.strip_top(), reach, GHOST_SMALL)) as i32;
        let h = w * 5 / 8;
        Rect::from_xywh(at.0 - w / 2, at.1 - h / 2, w, h)
    }

    fn pointer_moved(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let at = self.device(ev.position);
        let over = self.layout.tile_at(at.0, at.1);
        // (a button released outside the window is never reported: the drag ends at the next move without one)
        if self.drag.is_some() && ev.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            cx.notify();
        }
        let far = (DRAG_AFTER * self.layout.scale) as i32;
        let ghost_box = self.ghost_box(at);
        if let Some(drag) = self.drag.as_mut() {
            drag.at = at;
            if !drag.moving && self.can_move && ((at.0 - drag.from.0).abs() > far || (at.1 - drag.from.1).abs() > far) {
                drag.moving = true;
                if let Some(win) = self.cards.get(drag.card).map(|&i| &self.wins[i]) {
                    // (registered after the others, so it is drawn over them)
                    let mut ghost = ThumbSet::new(Dwm, self.hwnd).with_origin(self.origin);
                    ghost.show(&[(win.item.hwnd, win.still(), ghost_box)]);
                    drag.ghost = Some(ghost);
                }
            }
            if drag.moving {
                if let Some(ghost) = drag.ghost.as_mut() {
                    ghost.move_one(ghost_box);
                }
                cx.notify();
            }
            return;
        }
        // hovering: a rest on a desktop shows its windows
        let slack = (12.0 * self.layout.scale) as i32;
        if self.pointer_rest.is_some() {
            if pointer_rests(self.pointer_rest, geo::cursor(), slack) {
                return;
            }
            self.pointer_rest = None;
        }
        let want = over.filter(|&d| d < self.desks.len() && d != self.shown);
        if want == self.peek.as_ref().map(|p| p.0) {
            return;
        }
        self.peek = want.map(|desk| {
            let task = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PEEK_AFTER).await;
                let _ = this.update(cx, |this, cx| this.show_desk(desk, cx));
            });
            (desk, task)
        });
    }

    /// The left button came up: a click on a card chooses it, a drag ends on a desktop's tile or nowhere.
    fn released(&mut self, ev: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else { return };
        if !drag.moving {
            return self.choose(drag.card, cx);
        }
        let at = self.device(ev.position);
        if let Some((win, desk)) = self.cards.get(drag.card).map(|&i| &self.wins[i]).zip(self.layout.tile_at(at.0, at.1))
            && win.desk != desk
        {
            let (hwnd, still, place) = (win.item.hwnd, win.still(), win.place);
            let from = self.ghost_box(at);
            // (into the tile where the window will stand on that desktop; the new-desktop tile: its middle)
            let tile = self.layout.tile_picture(desk);
            let to = place.and_then(|(r, _)| self.layout.miniature(desk, self.mon.rect, r)).unwrap_or_else(|| scaled(tile, 0.5));
            // its card goes at once, and the others slide into its place
            self.gone.push(hwnd);
            self.rearrange(cx);
            if crate::settings::animations() {
                // (registered after the cards' pictures, so it is drawn over them)
                let mut fly = ThumbSet::new(Dwm, self.hwnd).with_origin(self.origin);
                fly.show(&[(hwnd, still, from)]);
                self.ghost_fly = Some(fly);
                let m = self.motion.take().unwrap_or_else(|| Motion::new(SLIDE_MS, Vec::new()));
                self.play(Motion { ghost: Some((from, to)), ..m }, cx);
            }
            self.move_to(hwnd, desk, cx);
        }
        // (the dragged picture goes only now, once the one going into the tile is on the screen)
        drop(drag);
        cx.notify();
    }
}

fn with_alpha(mut c: Hsla, a: f32) -> Hsla {
    c.a = a;
    c
}

impl Render for OverviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = if self.dark { ThemePalette::dark() } else { ThemePalette::light() };
        let scale = self.layout.scale;
        let lg = move |v: i32| px(v as f32 / scale);
        let ink: Hsla = if self.dark { rgb(0xFFFFFF).into() } else { rgb(0x000000).into() };
        let under: Hsla = if self.dark { rgb(0x101010).into() } else { rgb(0xF2F2F2).into() };
        let fill = with_alpha(under, if self.blur { 0.55 } else { 1.0 });
        let wash = with_alpha(ink, 0.08);
        let letterbox = with_alpha(rgb(0x000000).into(), if self.dark { 0.30 } else { 0.10 });
        let place = move |d: Div, r: Rect| d.absolute().left(lg(r.left)).top(lg(r.top)).w(lg(r.width())).h(lg(r.height()));
        // (a ring is a layer of its own: a border would move the children, and DWM's pictures stay at the layout's places)
        let ring = |color: Hsla, radius: f32| div().absolute().top_0().left_0().size_full().rounded(px(radius)).border_2().border_color(color);
        let dragging = self.drag.as_ref().filter(|d| d.moving).map(|d| (d.card, self.layout.tile_at(d.at.0, d.at.1)));
        let t = self.now_t();
        let (strip_alpha, strip_dy, back) = self.strip_and_back(t);
        let fill = with_alpha(fill, fill.a * back);
        // (on more than one screen the keyboard is in one view: only that one shows its selection)
        let keyboard = self.focus.is_focused(window);

        let mut root = div()
            .id("task-view")
            .relative()
            .size_full()
            .bg(fill)
            .text_color(theme.text)
            .text_size(px(13.))
            .track_focus(&self.focus)
            .key_context("TaskView")
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| this.key_down(ev, cx)))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| this.pointer_moved(ev, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, ev: &MouseUpEvent, _, cx| this.released(ev, cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, ev: &MouseUpEvent, _, cx| this.released(ev, cx)))
            // (a click on the empty background puts it away, as in Windows' own)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                if !fluent_menu::is_open_for(this.wid, cx) {
                    this.finish(Exit::Cancel, cx);
                }
            }));

        if self.cards.is_empty() {
            let area = self.layout.area;
            root = root.child(
                place(div(), area).flex().items_center().justify_center().text_size(px(16.)).text_color(theme.text_secondary).child(t!("Bu masaüstünde açık pencere yok")),
            );
        }

        for (card, &i) in self.cards.iter().enumerate() {
            let win = &self.wins[i];
            let (rect, alpha) = self.card_at(card, t);
            let within = |r: Rect| Rect::new(r.left - rect.left, r.top - rect.top, r.right - rect.left, r.bottom - rect.top);
            let selected = keyboard && card == self.selected;
            let icon = self.icons.get(&win.item.icon_key(self.icon_side())).cloned();
            let live = self.live.get(card).copied().unwrap_or(false);
            let title: SharedString = if win.item.title.trim().is_empty() { t!("(adsız)").into() } else { win.item.title.clone().into() };
            let head = place(div(), within(self.layout.title_in(rect)))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().size(px(18.)).flex_shrink_0().when_some(icon.clone(), |d, img| d.child(gpui::img(img).size(px(18.)))))
                .child(div().flex_1().min_w_0().truncate().child(title))
                .child(
                    div()
                        .id(("task-view-x", card))
                        .size(px(24.))
                        .flex_shrink_0()
                        .rounded(px(5.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(if selected { 1.0 } else { 0.0 })
                        .group_hover("task-card", |s| s.opacity(1.0))
                        .hover(|s| s.bg(theme.danger).text_color(gpui::white()))
                        .child(rf_ui::Icon::new(L::X).size(px(14.)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.close_window(card, cx);
                        })),
                );
            // (a live picture is drawn over this box by DWM; the large icon is for the windows that have none)
            let body = place(div(), within(self.layout.picture_in(rect)))
                .rounded(px(6.))
                .bg(letterbox)
                .flex()
                .items_center()
                .justify_center()
                .when(!live, |d| d.when_some(icon, |d, img| d.child(gpui::img(img).size(px(48.)))));
            root = root.child(
                place(div(), rect)
                    .id(("task-view-card", card))
                    .when(alpha < 1.0, |d| d.opacity(alpha))
                    .rounded(px(10.))
                    .bg(wash)
                    .group("task-card")
                    .cursor_pointer()
                    .hover(|s| s.bg(with_alpha(theme.accent, 0.18)))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        if fluent_menu::is_open_for(this.wid, cx) {
                            return;
                        }
                        let at = this.device(ev.position);
                        this.selected = card;
                        this.peek = None;
                        this.drag = Some(Drag { card, from: at, at, moving: false, ghost: None });
                        cx.notify();
                    }))
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, _, cx| this.close_window(card, cx)))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.card_menu(card, ev.position, window, cx);
                    }))
                    .child(head)
                    .child(body)
                    .when(selected, |d| d.child(ring(theme.accent, 10.))),
            );
        }

        for (desk, &rest) in self.layout.tiles.iter().enumerate() {
            let rect = moved(rest, 0, strip_dy);
            let within = |r: Rect| Rect::new(r.left - rect.left, r.top - rect.top, r.right - rect.left, r.bottom - rect.top);
            let new = desk == self.desks.len();
            let current = self.desks.get(desk).is_some_and(|d| d.current);
            let target = dragging.is_some_and(|(_, over)| over == Some(desk));
            let name: SharedString = if new { t!("Yeni masaüstü").into() } else { self.desk_name(desk) };
            let picture = self.desks.get(desk).and_then(|d| d.wallpaper.as_ref()).and_then(|p| self.wallpapers.get(p)).cloned();
            let closable = !new && self.desks.len() > 1;
            let head = place(div(), within(moved(self.layout.tile_title(desk), 0, strip_dy)))
                .flex()
                .items_center()
                .gap(px(4.))
                .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).child(name))
                .when(closable, |d| {
                    d.child(
                        div()
                            .id(("task-view-desk-x", desk))
                            .size(px(20.))
                            .flex_shrink_0()
                            .rounded(px(4.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .opacity(0.0)
                            .group_hover("task-desk", |s| s.opacity(1.0))
                            .hover(|s| s.bg(theme.danger).text_color(gpui::white()))
                            .child(rf_ui::Icon::new(L::X).size(px(12.)))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.close_desktop(desk, cx);
                            })),
                    )
                });
            let body = place(div(), within(moved(self.layout.tile_picture(desk), 0, strip_dy)))
                .rounded(px(4.))
                .overflow_hidden()
                .bg(letterbox)
                .flex()
                .items_center()
                .justify_center()
                .when_some(picture, |d, img| d.child(gpui::img(img).size_full().object_fit(ObjectFit::Cover)))
                .when(new, |d| d.child(rf_ui::Icon::new(L::Plus).size(px(28.))));
            root = root.child(
                place(div(), rect)
                    .id(("task-view-desk", desk))
                    .when(strip_alpha < 1.0, |d| d.opacity(strip_alpha))
                    .rounded(px(8.))
                    .bg(if target { with_alpha(theme.accent, 0.45) } else if desk == self.shown { with_alpha(ink, 0.16) } else { wash })
                    .group("task-desk")
                    .cursor_pointer()
                    .hover(|s| s.bg(with_alpha(theme.accent, 0.24)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if desk == this.desks.len() {
                            this.new_desktop(cx);
                        } else {
                            this.go_to(desk, cx);
                        }
                    }))
                    .child(head)
                    .child(body)
                    .when(current, |d| d.child(ring(theme.accent, 8.))),
            );
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::{MonitorInfo, Rect, Seen, Way, as_one, on_desk, screen_of, screens_from, slide_ways, watch};

    #[test]
    fn each_desktop_gets_its_own_windows_in_their_order() {
        let desks = [1, 0, 1, 2].map(|d| (d, 7));
        assert_eq!(on_desk(desks.into_iter(), 1, 7), vec![0, 2]);
        assert_eq!(on_desk(desks.into_iter(), 0, 7), vec![1]);
        assert!(on_desk(desks.into_iter(), 3, 7).is_empty());
    }

    #[test]
    fn each_screen_shows_only_the_windows_on_it() {
        let places = [(0, 1), (0, 2), (1, 2), (0, 1)];
        assert_eq!(on_desk(places.into_iter(), 0, 1), vec![0, 3]);
        assert_eq!(on_desk(places.into_iter(), 0, 2), vec![1]);
        // a window on no screen that has a view goes to the first view, which has the keyboard
        assert_eq!(screen_of(Some(2), &[1, 2]), 2);
        assert_eq!(screen_of(Some(9), &[1, 2]), 1);
        assert_eq!(screen_of(None, &[1, 2]), 1);
        assert_eq!(screen_of(None, &[]), 0);
    }

    #[test]
    fn the_screen_under_the_pointer_comes_first_and_none_twice() {
        let mon = |handle, left| MonitorInfo { handle, rect: Rect::from_xywh(left, 0, 1920, 1080), work: Rect::from_xywh(left, 0, 1920, 1040), dpi: 96 };
        let order = |main, all: Vec<MonitorInfo>| screens_from(main, all).iter().map(|m| m.handle).collect::<Vec<_>>();
        assert_eq!(order(mon(2, 1920), vec![mon(1, 0), mon(2, 1920)]), [2, 1]);
        assert_eq!(order(mon(1, 0), vec![mon(1, 0), mon(2, 1920)]), [1, 2]);
        assert_eq!(order(mon(3, 0), Vec::new()), [3], "a list that cannot be read still has the screen under the pointer");
    }

    #[test]
    fn cards_slide_from_where_they_were_and_new_ones_grow_in() {
        let (a, b, c) = (Rect::new(0, 0, 100, 80), Rect::new(120, 0, 220, 80), Rect::new(240, 0, 340, 80));
        // window 2 went: 3 slides into its place, 4 is new
        let ways = slide_ways(&[(1, a), (2, b), (3, c)], &[(1, a), (3, b), (4, c)]);
        assert!(ways[0].rests(), "the first stays");
        assert_eq!(ways[1].frame, (c, b));
        assert_eq!((ways[1].alpha, ways[1].pic_alpha), ((1.0, 1.0), (1.0, 1.0)));
        assert_eq!(ways[2].frame.1, c);
        assert!(c.covers(&ways[2].frame.0) && ways[2].frame.0 != c, "grows from a little smaller");
        assert_eq!(ways[2].alpha, (0.0, 1.0));
        assert!(slide_ways(&[(1, a)], &[(1, a)]).iter().all(Way::rests), "nothing moved: nothing to play");
    }

    #[test]
    fn the_views_are_one_window_for_the_watch() {
        let seen = [
            Seen { hwnd: 10, rect: Rect::new(0, 0, 1920, 1040), held: false },
            Seen { hwnd: 20, rect: Rect::new(1920, 442, 3840, 1462), held: false },
        ];
        // the other view in front is the task view in front; a click on it is inside
        let one = as_one(&seen, 20, Some((2500, 800)));
        assert_eq!((one.hwnd, one.foreground, one.rect, one.held), (10, 10, seen[1].rect, false));
        let look = watch::Look { hwnd: one.hwnd, foreground: one.foreground, been_front: true, since_open_ms: 5_000, was_down: false, down: true, cursor: Some((2500, 800)), rect: one.rect, keep: Rect::default() };
        assert!(!watch::should_dismiss_for(&look, false, one.held));
        // somebody else's window, or a click outside both, closes it
        let other = as_one(&seen, 99, Some((100, 1060)));
        assert_eq!(other.foreground, 99);
        let look = watch::Look { foreground: other.foreground, rect: other.rect, cursor: Some((100, 1060)), ..look };
        assert!(watch::should_dismiss_for(&look, false, other.held));
        // a menu on the other screen holds both
        let held = [seen[0], Seen { held: true, ..seen[1] }];
        assert!(as_one(&held, 99, None).held);
        // (no window in front for a moment is nobody else's)
        assert_eq!(as_one(&seen, 0, None).foreground, 0);
    }
}

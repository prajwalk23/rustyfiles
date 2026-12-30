//! The bell's panel: what opens above the right island when its bell is clicked (`panel.rs` opens, places and closes it; this is what
//! is inside). About 380 logical px wide, on HyperGlass, in the look of the control centre's.
//!
//! WHAT IT SHOWS. The notifications other programs have posted, as Windows lists them (`rf_win::toasts`, read through the WinRT
//! `UserNotificationListener`, which works for a program with no package identity): the newest first, a program's neighbours in that
//! order under one heading (so a program can have several, with others' between them). A group's heading has its icon (the dock's
//! icon code, on the shell thread) and its name; each notification its title, up to three lines of text and its age ("şimdi", "5 dk", "2 sa", "dün", or the date). A
//! click on a notification starts its program (by its AppUserModelID, as the Start panel does). A small x removes that one from
//! Windows' list and "Tümünü temizle" clears it, while `rf_win::toasts::RemoveWatch` has not caught Windows ignoring them (see there).
//! With no notification: "Bildirim yok". Without the user's permission for notification access: one line and a button to Windows'
//! privacy page; the panel never asks for the permission itself.
//!
//! STACKS AND PICTURES. A program's cards that follow each other in time are a group (`rf_win::toasts::group`). A group with
//! several cards shows the newest one with the edges of the others under it; a click on it (or the "+2 more" of its heading) opens
//! the stack. A notification with a picture shows it. Snipping Tool keeps only one
//! notification, so that one carries the earlier screenshots of its folder (`rf_win::toasts::picture`), each a card with its
//! own time, in its own place in the list; a click on one opens the file. The small pictures are made off the interface thread
//! and dropped with the panel.
//! A card dragged to the right and let go far enough (`notif_model::SWIPE_CLEAR`) removes its notification, as its x does.
//!
//! WHAT RUNS, AND WHEN. Opening the panel starts one reader thread (`rf_win::toasts::listener::watch`) that reads the list at once and
//! every 2 s (Windows' push event needs package identity: it is not available), and closing it ends the thread. The panel keeps the
//! notifications' TEXTS only while it is open: hiding the window drops them, the pictures of the lists, and the keyboard cursor; what
//! stays is the COUNT (`notif_state.rs`, for the bell's dot). Nothing here is logged or written to a file.
//!
//! NO FLICKER. A poll that finds the same list (`rf_win::toasts::diff` is empty) redraws nothing; one that finds a different list
//! keeps the keyboard cursor on its notification (`rf_win::toasts::keep_cursor`) and the scroll where it was.
//!
//! WHAT MOVES. A notification that is removed slides to the side and fades before Windows is asked to remove it; with "Tümünü
//! temizle" they go one after the other (`notif_model::leave_delay`). The panel then has less to show and its glass goes to the new
//! size on a spring (`rf_win::dock::grow::Resize`, in `grow_host.rs`), as it does when a notification arrives. With animations off
//! (the app's setting, or Windows') both happen at once, as before.
//!
//! THE KEYBOARD. Up and Down walk the notifications, Enter opens the stack under the cursor or starts the program of the one there,
//! Right and Left open and close its stack, Delete removes it (when removing is offered), Escape closes, Tab visits the buttons.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use rf_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use rf_ui::{FluentBuilder as _, h_flex, v_flex};
use rf_win::apps::App as AppEntry;
use rf_win::dock::IconSource;
use rf_win::dock::clock;
use rf_win::dock::panel::{self as geo, CloseCause};
use rf_win::dock::startapps;
use rf_win::thumbs::Kind;
use rf_win::toasts::listener::{self, Watch};
use rf_win::toasts::picture::{self, Picture};
use rf_win::toasts::{self, Access, Group, Snapshot, Toast};

use super::cc_model::Words;
use super::icons::{self, IconCache};
use super::look::Env;
use super::notif_model::{self, Card, Content, EDGE_H, GROUP_H, PREVIEW_GAP, PREVIEW_H};
use super::notif_state;
use super::panel_parts::{self, Look};
use crate::glass_watch::{self, PopupGlass};
use crate::t;

/// The panel's width, logical px.
pub const WIDTH: f32 = notif_model::WIDTH;
/// A group's heading shows its program's icon at this size, logical px.
const ICON: f32 = 22.0;
/// Maximum number of notification app icons kept across hides so the GPU sprite atlas stays bounded.
const MAX_ICONS: usize = 64;
/// The x on a notification and the x on a program's heading, logical px: one size, so the two read as the same button, and its glyph
/// (half of it) is the 14 px of the panels' small icons. At 24 and 22 the glyph was 12 and 11 px, small to see and to hit.
const X_SIZE: f32 = 28.0;
/// How often the ages ("5 dk") are written again while the panel is open (they change at most once a minute).
const AGE_EVERY: Duration = Duration::from_secs(20);

/// Cache key for a notification app icon at a given physical pixel size.
fn icon_key(app_id: &str, px_size: u32) -> String {
    format!("n:{app_id}@{px_size}")
}

/// A card's picture: being made, made, or not to be had.
enum Preview {
    Loading,
    Ready(Arc<RenderImage>),
    Failed,
}

pub struct NotifView {
    hwnd: isize,
    popup: Option<PopupGlass>,
    _watch: Option<Task<()>>,
    /// On the screen or easing out (false while hidden: nothing is built, nothing is kept).
    shown: bool,
    closing: bool,
    anim: Option<(Instant, bool)>,
    focus: FocusHandle,
    stops: RefCell<HashMap<(&'static str, usize), FocusHandle>>,

    /// The reader; it exists only while the panel is open.
    live: Option<Watch>,
    _tasks: Vec<Task<()>>,
    /// What the last reading found (the user's texts: dropped when the panel is hidden).
    snapshot: Option<Snapshot>,
    groups: Vec<Group>,
    /// The ids in the order they are drawn.
    order: Vec<u32>,
    /// The notifications of the stacks the user has opened; closed again with the panel.
    expanded: notif_model::Open,
    /// The cards' pictures, by their file; dropped with the panel.
    previews: HashMap<PathBuf, Preview>,
    /// The notification the keyboard is on.
    cursor: Option<u32>,
    scroll: ScrollHandle,
    icons: IconCache,
    /// The user's date pattern and AM / PM words, for the date of an old notification.
    date_pattern: String,
    am: String,
    pm: String,
    /// The height last given to the window (logical px).
    reported: f32,
    /// The notifications on their way out, each with the moment its own leaving starts and a generation token
    /// so an older fallback timer cannot clear a re-dismissed id (issue 5158).
    leaving: Vec<(u32, Instant, u64)>,
    leave_gen: u64,
    /// The card under the pointer's drag (kept after a release that cleared it, so it leaves from where it was let go).
    swipe: Option<Swipe>,
    /// Windows' banners are off ("Do not disturb"), read when the panel opens and after each press of the mute button.
    muted: bool,
    /// Bumped on every open, hide and toggle so a stale background COM read cannot overwrite a newer state.
    mute_gen: u64,
    /// True while a `toggle_mute` COM call is in flight on the background executor.
    mute_busy: bool,
}

/// A card being dragged to the right.
struct Swipe {
    id: u32,
    /// The pointer's x when the card was pressed.
    from: f32,
    /// How far the card is from its place.
    dx: f32,
    /// The pointer went further than a click does, so the release is not one.
    far: bool,
    /// The button is still held.
    down: bool,
}

/// What is removed when a leaving has been shown.
#[derive(Clone)]
enum Gone {
    One(u32),
    Group(Vec<u32>),
    All,
}

impl NotifView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        NotifView {
            hwnd: crate::look::window::hwnd_of(window),
            popup: None,
            _watch: None,
            shown: false,
            closing: false,
            anim: None,
            focus: cx.focus_handle(),
            stops: RefCell::new(HashMap::new()),
            live: None,
            _tasks: Vec::new(),
            snapshot: None,
            groups: Vec::new(),
            order: Vec::new(),
            expanded: HashSet::new(),
            previews: HashMap::new(),
            cursor: None,
            scroll: ScrollHandle::new(),
            icons: IconCache::default(),
            date_pattern: "dd.MM.yyyy".into(),
            am: "AM".into(),
            pm: "PM".into(),
            reported: 0.0,
            leaving: Vec::new(),
            leave_gen: 0,
            swipe: None,
            muted: false,
            mute_gen: 0,
            mute_busy: false,
        }
    }

    fn stop(&self, key: &'static str, i: usize, cx: &mut Context<Self>) -> FocusHandle {
        self.stops.borrow_mut().entry((key, i)).or_insert_with(|| cx.focus_handle().tab_stop(true)).clone()
    }

    // ------------------------------------------------------------------ what is shown

    fn content(&self, cx: &App) -> Content {
        match &self.snapshot {
            None => Content::Loading { items: notif_state::last_count(cx) },
            Some(s) if !s.access.may_read() => Content::NoAccess,
            Some(s) if s.toasts.is_empty() => Content::Empty,
            Some(s) => notif_model::content(&self.groups, &s.toasts, &self.expanded, |p| !matches!(self.previews.get(&p.path), Some(Preview::Failed))),
        }
    }

    /// The window's height now, logical px.
    pub fn height(&self, cx: &App) -> f32 {
        notif_model::height(self.content(cx))
    }

    fn refit(&mut self, cx: &mut Context<Self>) {
        if !self.shown {
            return;
        }
        let h = self.height(cx);
        if (h - self.reported).abs() > 0.5 {
            self.reported = h;
            super::panel::relayout_sized(super::panel::NOTIFICATIONS, (WIDTH, h), cx);
        }
    }

    /// Whether the x and "clear all" are offered (for the keyboard and clicks, outside drawing: `render` has its own answer from the
    /// snapshot it draws).
    fn can_remove(&self) -> bool {
        self.snapshot.as_ref().is_some_and(Snapshot::removal_offered)
    }

    // ------------------------------------------------------------------ opening and closing (called by panel.rs)

    /// About to be shown: start the reader and begin easing in.
    pub fn on_open(&mut self, _dark: bool, _window: &mut Window, cx: &mut Context<Self>) {
        self.shown = true;
        self.closing = false;
        self.anim = Some((Instant::now(), true));
        self.snapshot = None;
        self.groups.clear();
        self.order.clear();
        self.expanded.clear();
        self.cursor = None;
        self.mute_busy = false;
        self.mute_gen = self.mute_gen.wrapping_add(1);
        let mute_gen = self.mute_gen;
        cx.spawn(async move |this, cx| {
            let muted = cx.background_executor().spawn(async { !rf_win::toasts::mute::banners_enabled() }).await;
            let _ = this.update(cx, |me, cx| {
                if me.shown && me.mute_gen == mute_gen && !me.mute_busy {
                    me.muted = muted;
                    cx.notify();
                }
            });
        })
        .detach();
        let f = clock::system_formats();
        (self.date_pattern, self.am, self.pm) = (f.date, f.am, f.pm);
        self.reported = self.height(cx);
        self.start_live(cx);
        notif_state::panel_open(true, cx);
        cx.notify();
    }

    /// The button was pressed again while the panel was shrinking back into its island (`grow_host.rs`): the motion turns round and the
    /// panel is open again as it was (its reader never stopped).
    pub fn on_reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shown = true;
        self.closing = false;
        self.anim = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn on_shown(&mut self, dark: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.popup.is_none() && self.shown {
            // an island growing into this panel: its glass is a shape in the window that the growth moves (grow_host.rs)
            self.popup = Some(match super::grow_host::shape_for_attach(super::panel::NOTIFICATIONS, cx) {
                Some((shape, radius)) => PopupGlass::start_dock_panel_shaped(self.hwnd, dark, shape, radius),
                None => PopupGlass::start_dock_panel(self.hwnd, dark),
            });
            self._watch = Some(glass_watch::watch(cx, |this: &mut Self| this.popup.as_mut()));
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn on_close(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.closing = true;
        self.anim = Some((Instant::now(), false));
        cx.notify();
    }

    /// Hidden: the glass comes off, the reader ends and the user's texts are dropped. The count was told to the dot at each reading.
    pub fn on_hidden(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let scale = cx.try_global::<Env>().map_or(1.0, |e| e.scale);
        let px_size = (ICON * scale.max(1.0)).ceil() as u32;
        let keep: HashSet<String> = self
            .groups
            .iter()
            .filter(|g| !g.app_id.is_empty())
            .map(|g| icon_key(&g.app_id, px_size))
            .collect();
        self.shown = false;
        self.anim = None;
        self.popup = None;
        self._watch = None;
        self.live = None;
        self._tasks.clear();
        self.snapshot = None;
        self.groups = Vec::new();
        self.order = Vec::new();
        self.expanded = HashSet::new();
        self.cursor = None;
        self.leaving.clear();
        self.swipe = None;
        let pictures = self.previews.drain().filter_map(|(_, p)| match p { Preview::Ready(i) => Some(i), _ => None }).collect();
        super::tray_strip::retire(pictures, cx);
        self.mute_busy = false;
        self.mute_gen = self.mute_gen.wrapping_add(1);
        // keep only active groups' icons at the current scale (capped) and retire evicted pictures from GPUI's atlas
        let evicted = self.icons.prune_returning(MAX_ICONS, |k| keep.contains(k));
        super::tray_strip::retire(evicted, cx);
        notif_state::panel_open(false, cx);
        cx.notify();
    }

    fn start_live(&mut self, cx: &mut Context<Self>) {
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Snapshot>();
        self.live = Some(listener::watch(toasts::POLL_EVERY, move |s| {
            let _ = tx.unbounded_send(s.clone());
        }));
        let events = cx.spawn(async move |this, cx| {
            while let Some(s) = rx.next().await {
                if this.update(cx, |me, cx| me.apply(s, cx)).is_err() {
                    break;
                }
            }
        });
        // the ages are written again now and then (a reading that finds the same list tells nobody)
        let ages = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(AGE_EVERY).await;
                if this.update(cx, |me, cx| if me.shown { cx.notify() }).is_err() {
                    break;
                }
            }
        });
        self._tasks = vec![events, ages];
    }

    /// A reading arrived. A list that differs in nothing from the one shown redraws nothing.
    fn apply(&mut self, snap: Snapshot, cx: &mut Context<Self>) {
        if !self.shown {
            return;
        }
        let same = self.snapshot.as_ref().is_some_and(|old| old.access == snap.access && old.remove_refused == snap.remove_refused && toasts::diff(&old.toasts, &snap.toasts).is_empty());
        if same {
            return;
        }
        let groups = toasts::group(&snap.toasts);
        let order = notif_model::order(&groups, &snap.toasts, &self.expanded);
        let cursor = notif_model::cursor_on_top(&groups, &snap.toasts, &order, self.cursor);
        self.cursor = toasts::keep_cursor(&self.order, cursor, &order);
        // (the pictures of notifications that are gone are let go)
        let listed: HashSet<&Path> = snap.toasts.iter().flat_map(|t| t.pictures.iter().map(|p| p.path.as_path())).collect();
        let mut old = Vec::new();
        self.previews.retain(|path, p| {
            let keep = listed.contains(path.as_path());
            if !keep && let Preview::Ready(i) = p {
                old.push(i.clone());
            }
            keep
        });
        super::tray_strip::retire(old, cx);
        notif_state::told_by_panel(snap.access, toasts::card_count(&snap.toasts), cx);
        // (a notification that left and is no longer listed is done with)
        self.leaving.retain(|(id, _, _)| snap.toasts.iter().any(|t| t.id == *id));
        if self.swipe.as_ref().is_some_and(|w| !snap.toasts.iter().any(|t| t.id == w.id)) {
            self.swipe = None;
        }
        self.groups = groups;
        self.order = order;
        self.snapshot = Some(snap);
        self.refit(cx);
        cx.notify();
    }

    // ------------------------------------------------------------------ doing things (each is the user's own click or key)

    fn live_now(&self) -> bool {
        self.shown && !self.closing
    }

    /// Starts the program of a notification and puts the panel away.
    fn open_app(&mut self, id: u32, cx: &mut Context<Self>) {
        if !self.live_now() {
            return;
        }
        // (one that is on its way out is not there to be clicked)
        if self.is_leaving(id) {
            return;
        }
        let Some(t) = self.snapshot.as_ref().and_then(|s| s.toasts.iter().find(|t| t.id == id)) else { return };
        if t.app_id.trim().is_empty() {
            return;
        }
        let app = AppEntry { name: t.app.clone(), id: t.app_id.clone() };
        let remove_after = self.can_remove();
        if remove_after {
            picture::dismissed(&app.id);
        }
        self.closing = true;
        cx.background_executor()
            .spawn(async move {
                // Run the notification's own activation (protocol URI, CustomActivator, or packaged launch args) before removing
                // it from Windows' database so its XML payload is still readable (issues 6479, 6481). When it has no launch
                // action of its own, fall back to focusing a running window or starting the app (so Chrome does not open an
                // extra blank tab for notifications without an activator).
                if !rf_win::toasts::activate::activate_toast(id, &app.id) {
                    let groups = rf_win::dock::identity::running_groups();
                    if let Some(hwnd) = window_of(&groups, &app.id) {
                        rf_win::dock::launch::activate(hwnd);
                    } else if let Err(e) = startapps::launch(&app) {
                        log::debug!("notifications: a program could not be started: {e:#}");
                    }
                }
                if remove_after {
                    rf_win::toasts::listener::remove_one(id);
                }
            })
            .detach();
        cx.defer(|cx| super::panel::close(CloseCause::Chosen, cx));
    }

    fn remove(&mut self, id: u32, cx: &mut Context<Self>) {
        if self.live_now() && self.can_remove() && !self.is_leaving(id) {
            self.leave(vec![id], Gone::One(id), cx);
        }
    }

    /// Takes earlier screenshots out of the list. They are files, not notifications: Windows has nothing to remove, so they are
    /// only left out here, until the program is started again.
    fn hide_shots(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if !self.live_now() || paths.is_empty() {
            return;
        }
        picture::hide(&paths);
        let Some(mut snap) = self.snapshot.clone() else { return };
        for t in &mut snap.toasts {
            t.pictures.retain(|p| p.created == 0 || !paths.contains(&p.path));
        }
        self.apply(snap, cx);
    }

    /// Opens or closes the stack the card `at` (see [`notif_model::key`]) is in.
    fn set_open(&mut self, at: (u32, i64), open: bool, cx: &mut Context<Self>) {
        if !self.live_now() {
            return;
        }
        let Some(s) = &self.snapshot else { return };
        let Some(g) = self.groups.iter().find(|g| g.cards.iter().any(|&c| notif_model::key(c, &s.toasts) == at)) else { return };
        if notif_model::is_open(g, &s.toasts, &self.expanded) == open {
            return;
        }
        for &c in &g.cards {
            if open {
                self.expanded.insert(notif_model::key(c, &s.toasts));
            } else {
                self.expanded.remove(&notif_model::key(c, &s.toasts));
            }
        }
        let order = notif_model::order(&self.groups, &s.toasts, &self.expanded);
        let cursor = notif_model::cursor_on_top(&self.groups, &s.toasts, &order, self.cursor);
        self.cursor = toasts::keep_cursor(&self.order, cursor, &order);
        self.order = order;
        self.refit(cx);
        cx.notify();
    }

    /// The stack of the keyboard's notification ([`notif_model::stack_of`]): the card that names it, whether it is open, and
    /// whether the notification's own card is in it.
    fn cursor_stack(&self) -> Option<((u32, i64), bool, bool)> {
        let (s, id) = (self.snapshot.as_ref()?, self.cursor?);
        let (g, own) = notif_model::stack_of(&self.groups, &s.toasts, id)?;
        Some((notif_model::key(g.cards[0], &s.toasts), notif_model::is_open(g, &s.toasts, &self.expanded), own))
    }

    /// Opens an earlier screenshot (its notification is not touched) and puts the panel away.
    fn open_shot(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !self.live_now() {
            return;
        }
        self.closing = true;
        rf_win::look::win::allow_any_foreground();
        std::thread::spawn(move || panel_parts::open_now("notifications: a screenshot could not be opened", move || rf_win::shell::open(&path)));
        cx.defer(|cx| super::panel::close(CloseCause::Chosen, cx));
    }

    /// Makes a card's small picture off the interface thread.
    fn load_preview(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.previews.contains_key(&path) {
            return;
        }
        self.previews.insert(path.clone(), Preview::Loading);
        let scale = cx.try_global::<Env>().map_or(1.0, |e| e.scale);
        let side = ((WIDTH - 2.0 * notif_model::PAD - 24.0) * scale.max(1.0)).ceil() as u32;
        cx.spawn(async move |this, cx| {
            let file = path.clone();
            let image = cx.background_executor().spawn(async move { preview_of(&file, side) }).await;
            let _ = this.update(cx, |me, cx| {
                // (hidden or gone meanwhile: the picture is dropped)
                let Some(slot) = me.previews.get_mut(&path) else { return };
                match image {
                    Some(i) => *slot = Preview::Ready(i),
                    None => {
                        *slot = Preview::Failed;
                        me.refit(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The box of a card's picture: kept while the picture is being made, so the list does not jump; none when it cannot be had.
    fn preview_box(&self, p: Option<&Picture>, look: &Look) -> Option<AnyElement> {
        let p = p?;
        let frame = div().w_full().h(px(PREVIEW_H)).mt(px(PREVIEW_GAP)).flex_shrink_0().rounded(px(6.)).overflow_hidden();
        match self.previews.get(&p.path) {
            Some(Preview::Failed) => None,
            Some(Preview::Ready(i)) => Some(frame.child(gpui::img(i.clone()).size_full().object_fit(ObjectFit::Contain)).into_any_element()),
            _ => Some(frame.bg(look.pal.placeholder_fill().hsla()).into_any_element()),
        }
    }

    /// The mute button: Windows' own "Do not disturb" (banners and sounds off; the notifications still collect in the list).
    fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        if !self.live_now() || self.mute_busy {
            return;
        }
        self.mute_busy = true;
        self.mute_gen = self.mute_gen.wrapping_add(1);
        let mute_gen = self.mute_gen;
        let banners_on = self.muted;
        cx.spawn(async move |this, cx| {
            let muted = cx
                .background_executor()
                .spawn(async move {
                    if !rf_win::toasts::mute::set_banners_enabled(banners_on) {
                        log::warn!("notifications: the \"do not disturb\" value could not be changed");
                    }
                    !rf_win::toasts::mute::banners_enabled()
                })
                .await;
            let _ = this.update(cx, |me, cx| {
                if me.mute_gen == mute_gen {
                    me.mute_busy = false;
                    me.muted = muted;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn clear_all(&mut self, cx: &mut Context<Self>) {
        if self.live_now() && self.can_remove() {
            let Some(s) = &self.snapshot else { return };
            // (from the top down, those under a closed stack included)
            let ids: Vec<u32> = toasts::draw_order(&s.toasts, &self.groups).into_iter().filter(|id| !self.is_leaving(*id)).collect();
            self.leave(ids, Gone::All, cx);
        }
    }

    fn remove_group(&mut self, ids: Vec<u32>, cx: &mut Context<Self>) {
        if !self.live_now() || !self.can_remove() {
            return;
        }
        let ids: Vec<u32> = ids.into_iter().filter(|id| !self.is_leaving(*id)).collect();
        if !ids.is_empty() {
            self.leave(ids.clone(), Gone::Group(ids), cx);
        }
    }

    fn is_leaving(&self, id: u32) -> bool {
        self.leaving.iter().any(|(l, _, _)| *l == id)
    }

    /// Ask Windows to remove `ids` immediately while they animate out, keeping them hidden until confirmed or `LEAVE_HOLD_MS`
    /// elapses (issue 5158). A generation token ensures an older timer cannot clear a later dismissal of the same id.
    fn leave(&mut self, ids: Vec<u32>, what: Gone, cx: &mut Context<Self>) {
        let ask = move |me: &Self| {
            if let Some(l) = &me.live {
                match what {
                    Gone::One(id) => l.remove(id),
                    Gone::Group(ref ids) => l.remove_many(ids.clone()),
                    Gone::All => l.clear(),
                }
            }
        };
        if let Some(s) = &self.snapshot {
            s.toasts.iter().filter(|t| ids.contains(&t.id)).for_each(|t| picture::dismissed(&t.app_id));
        }
        if !crate::settings::animations() || ids.is_empty() {
            ask(self);
            return;
        }
        self.leave_gen = self.leave_gen.wrapping_add(1);
        let leave_gen = self.leave_gen;
        let (now, n) = (Instant::now(), ids.len());
        for (i, id) in ids.iter().enumerate() {
            self.leaving.push((*id, now + Duration::from_millis(u64::from(notif_model::leave_delay(i, n))), leave_gen));
        }
        // Start Windows removal immediately alongside the animation instead of waiting behind it.
        ask(self);
        let hold = Duration::from_millis(u64::from(notif_model::leave_total(n) + notif_model::LEAVE_HOLD_MS));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(hold).await;
            // (still listed: it was not removed, so it is shown again)
            let _ = this.update(cx, |me, cx| {
                let before = me.leaving.len();
                me.leaving.retain(|(id, _, g)| !(*g == leave_gen && ids.contains(id)));
                if me.swipe.as_ref().is_some_and(|w| !w.down && ids.contains(&w.id)) {
                    me.swipe = None;
                }
                if me.leaving.len() != before {
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// The pointer moved with a card pressed.
    fn swipe_to(&mut self, x: f32, button: Option<MouseButton>, cx: &mut Context<Self>) {
        let Some(w) = self.swipe.as_mut().filter(|w| w.down) else { return };
        // (let go somewhere that did not say so)
        if button != Some(MouseButton::Left) {
            self.swipe_end(cx);
            return;
        }
        let dx = x - w.from;
        w.far |= dx.abs() > notif_model::SWIPE_SLOP;
        let dx = if w.far { dx.max(0.0) } else { 0.0 };
        if dx != w.dx {
            w.dx = dx;
            cx.notify();
        }
    }

    /// The button was let go: far enough to the right clears the notification, anything less puts the card back.
    fn swipe_end(&mut self, cx: &mut Context<Self>) {
        let Some(w) = self.swipe.as_mut().filter(|w| w.down) else { return };
        w.down = false;
        let (id, clear) = (w.id, w.dx >= notif_model::SWIPE_CLEAR);
        if clear {
            self.remove(id, cx);
        }
        if !(clear && self.is_leaving(id))
            && let Some(w) = self.swipe.as_mut()
        {
            w.dx = 0.0;
        }
        cx.notify();
    }

    /// How a notification is drawn at this moment: its opacity, horizontal slide, whether its leaving is still moving,
    /// and whether it has finished leaving and should collapse out of layout.
    fn leave_state(&self, id: u32, now: Instant) -> (f32, f32, bool, bool) {
        let (held, from) = self.swipe.as_ref().filter(|w| w.id == id).map_or((1.0, 0.0), |w| notif_model::swipe_frame(w.dx));
        let Some((_, start, _)) = self.leaving.iter().find(|(l, _, _)| *l == id) else { return (held, from, false, false) };
        let since = if now >= *start { now.duration_since(*start).as_millis() as i64 } else { -(start.duration_since(now).as_millis() as i64) };
        let (alpha, slide) = notif_model::leave_frame(since);
        (held * alpha, from + slide, since < i64::from(notif_model::LEAVE_MS), notif_model::is_hidden_leaving(since))
    }

    fn open_privacy(&mut self, cx: &mut Context<Self>) {
        if !self.live_now() {
            return;
        }
        self.closing = true;
        panel_parts::open_uri(toasts::PRIVACY_PAGE);
        cx.defer(|cx| super::panel::close(CloseCause::Chosen, cx));
    }

    fn move_cursor(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(next) = notif_model::step_cursor(&self.order, self.cursor, down) else { return };
        self.cursor = Some(next);
        if let Some(s) = &self.snapshot
            && let Some(child) = notif_model::child_index(&self.groups, &s.toasts, &self.expanded, next)
        {
            self.scroll.scroll_to_item(child);
        }
        cx.notify();
    }

    // ------------------------------------------------------------------ drawing the parts

    /// A program's picture at `logical` px, a first-letter box until it has arrived.
    fn picture(&mut self, app_id: &str, name: &str, look: &Look, cx: &mut Context<Self>) -> AnyElement {
        let scale = cx.try_global::<Env>().map_or(1.0, |e| e.scale);
        let px_size = (ICON * scale.max(1.0)).ceil() as u32;
        let key = icon_key(app_id, px_size);
        if !app_id.is_empty() {
            if let Some(img) = self.icons.get(&key) {
                return gpui::img(img).size(px(ICON)).into_any_element();
            }
            if self.icons.start_loading(&key, Instant::now()) {
                let (k, src) = (key.clone(), IconSource::Packaged(app_id.to_string()));
                cx.spawn(async move |this, cx| {
                    let srcs = vec![src];
                    let bgra = cx.background_executor().spawn(async move { icons::load_bgra(&srcs, px_size) }).await;
                    let retry = this.update(cx, |me, cx| {
                        let retry = me.icons.finish(&k, bgra.and_then(icons::to_image), Instant::now());
                        cx.notify();
                        retry
                    });
                    if matches!(retry, Ok(true)) {
                        cx.background_executor().timer(icons::RETRY_AFTER).await;
                        let _ = this.update(cx, |_, cx| cx.notify());
                    }
                })
                .detach();
            }
        }
        div()
            .size(px(ICON))
            .flex_shrink_0()
            .rounded(px(ICON * 0.24))
            .bg(look.pal.placeholder_fill().hsla())
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(ICON * 0.5))
            .child(super::plan::initial(name))
            .into_any_element()
    }

    /// The date of an old notification in the user's own format.
    fn date_text(&self, created: i64) -> String {
        toasts::local_clock(created).map(|t| clock::format_pattern(&self.date_pattern, &t, &self.am, &self.pm)).unwrap_or_default()
    }

    /// `removable` comes from the snapshot being drawn (which `render` has taken out of `self` for the drawing: asking `self` here would
    /// always say no and the x would never be drawn).
    /// `stacked`: this card is the top of a closed stack, and a click opens it instead of the program.
    fn render_item(&self, t: &Toast, stacked: bool, removable: bool, (now, today): (i64, i64), look: &Look, words: Words, cx: &mut Context<Self>) -> AnyElement {
        let (id, created) = (t.id, t.created);
        let selected = self.cursor == Some(id);
        let (hover, pressed, ring) = (look.pal.hover_fill().hsla(), look.pal.pressed_fill().hsla(), look.accent);
        let secondary = look.pal.text_secondary().hsla();
        // (a notification Windows gave no time has no age; it is not "1 January 1970")
        let when = toasts::age_of(t.created, now, today, || toasts::local_day(t.created)).map(|age| notif_model::time_text(age, &self.date_text(t.created), words)).unwrap_or_default();
        let x = panel_parts::round_button(("notif-x", id as usize), L::X, X_SIZE, look, None, Some(t!("Bu bildirimi kaldır")), true)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                // (the click is the x's: the row under it must not start the program)
                cx.stop_propagation();
                this.remove(id, cx);
            }));
        let body = toasts::body_lines(&t.body);
        let (alpha, slide, _, _) = self.leave_state(id, Instant::now());
        v_flex()
            .id(("notif", id as usize))
            .group("notif-row")
            .w_full()
            .flex_shrink_0()
            // (on its way out: it slides to the side and fades)
            .when(alpha < 1.0 || slide > 0.0, |d| d.relative().left(px(slide)).opacity(alpha))
            .px(px(10.))
            .py(px(8.))
            .rounded(px(10.))
            .border_2()
            .border_color(if selected { ring } else { transparent_black() })
            .bg(look.pal.field_fill().hsla())
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(pressed))
            .child(
                h_flex()
                    .w_full()
                    .gap(px(8.))
                    .items_start()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                h_flex()
                                    .gap(px(8.))
                                    .items_baseline()
                                    .child(div().flex_1().min_w_0().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).child(t.title.clone()))
                                    .child(div().flex_shrink_0().text_xs().text_color(secondary).child(when)),
                            )
                            .when(!body.is_empty(), |d| d.child(div().w_full().line_clamp(3).text_ellipsis().text_xs().text_color(secondary).child(body))),
                    )
                    .when(removable, |d| d.child(div().flex_shrink_0().opacity(if selected { 1.0 } else { 0.0 }).group_hover("notif-row", |s| s.opacity(1.0)).child(x))),
            )
            // (under the text and the x, so it is as wide as an earlier screenshot's)
            .children(self.preview_box(t.pictures.first(), look))
            .when(removable, |d| {
                d.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, _, _| {
                        if !this.is_leaving(id) {
                            this.swipe = Some(Swipe { id, from: f32::from(e.position.x), dx: 0.0, far: false, down: true });
                        }
                    }),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                // (the end of a drag is not a click)
                if this.swipe.as_ref().is_some_and(|w| w.id == id && w.far) {
                    return;
                }
                if stacked { this.set_open((id, created), true, cx) } else { this.open_app(id, cx) }
            }))
            .into_any_element()
    }

    /// An earlier screenshot of a notification: its file's name, its age and its picture. `stacked` as for [`Self::render_item`].
    fn render_shot(&self, id: u32, shot: usize, p: &Picture, stacked: bool, (now, today): (i64, i64), look: &Look, words: Words, cx: &mut Context<Self>) -> AnyElement {
        let (hover, pressed) = (look.pal.hover_fill().hsla(), look.pal.pressed_fill().hsla());
        let secondary = look.pal.text_secondary().hsla();
        let name = p.path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let when = toasts::age_of(p.created, now, today, || toasts::local_day(p.created)).map(|age| notif_model::time_text(age, &self.date_text(p.created), words)).unwrap_or_default();
        let (alpha, slide, _, _) = self.leave_state(id, Instant::now());
        let (path, created) = (p.path.clone(), p.created);
        v_flex()
            .id(("notif-shot", id as usize * picture::SHOTS_MAX + shot))
            .w_full()
            .flex_shrink_0()
            .when(alpha < 1.0 || slide > 0.0, |d| d.relative().left(px(slide)).opacity(alpha))
            .px(px(10.))
            .py(px(8.))
            .rounded(px(10.))
            .border_2()
            .border_color(transparent_black())
            .bg(look.pal.field_fill().hsla())
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(pressed))
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_baseline()
                    .child(div().flex_1().min_w_0().truncate().text_xs().child(name))
                    .child(div().flex_shrink_0().text_xs().text_color(secondary).child(when)),
            )
            .children(self.preview_box(Some(p), look))
            .on_click(cx.listener(move |this, _, _, cx| {
                if stacked { this.set_open((id, created), true, cx) } else { this.open_shot(path.clone(), cx) }
            }))
            .into_any_element()
    }

    fn render_list(&mut self, snap: &Snapshot, removable: bool, look: &Look, words: Words, cx: &mut Context<Self>) -> AnyElement {
        let (now, secondary) = (toasts::now_unix(), look.pal.text_secondary().hsla());
        let today = toasts::local_day(now);
        let groups = self.groups.clone();
        let mut column = v_flex().id("notif-list").w_full().flex_1().min_h_0().gap(px(notif_model::GAP)).overflow_y_scroll().track_scroll(&self.scroll);
        let at = Instant::now();
        for (gi, g) in groups.iter().enumerate() {
            let open = notif_model::is_open(g, &snap.toasts, &self.expanded);
            let (cards, under) = notif_model::shown(g, &snap.toasts, open, |id| self.is_leaving(id), |id| self.leave_state(id, at).3);
            if cards.is_empty() {
                continue;
            }
            for c in &cards {
                if let Some(p) = snap.toasts[c.toast].pictures.get(c.shot) {
                    self.load_preview(p.path.clone(), cx);
                }
            }
            let top = notif_model::key(g.cards[0], &snap.toasts);
            let stackable = under > 0 || (open && cards.len() > 1);
            let name = if g.app.trim().is_empty() { notif_model::unknown_app(words).to_string() } else { g.app.clone() };
            let picture = self.picture(&g.app_id, &name, look, cx);
            // (the x takes the notifications whose own cards are here; earlier screenshots of one further up are only left out)
            let group_ids: Vec<u32> = g.cards.iter().filter(|c| c.shot == 0).map(|c| snap.toasts[c.toast].id).collect();
            let group_shots: Vec<PathBuf> = g.cards.iter().filter(|c| c.shot > 0 && !group_ids.contains(&snap.toasts[c.toast].id)).filter_map(|c| snap.toasts[c.toast].pictures.get(c.shot)).map(|p| p.path.clone()).collect();
            // (a group's heading goes with the last of its notifications)
            let heading = cards.iter().map(|c| self.leave_state(snap.toasts[c.toast].id, at).0).fold(0.0f32, f32::max);
            let group_x = panel_parts::round_button(("notif-group-x", gi), L::X, X_SIZE, look, None, Some(t!("Temizle")), true)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.remove_group(group_ids.clone(), cx);
                    this.hide_shots(group_shots.clone(), cx);
                }));
            column = column.child(
                h_flex()
                    .id(("notif-group", gi))
                    .group("notif-group-head")
                    .h(px(GROUP_H))
                    .flex_shrink_0()
                    .when(heading < 1.0, |d| d.opacity(heading))
                    .px(px(6.))
                    .gap(px(8.))
                    .items_center()
                    .child(picture)
                    .child(div().flex_1().min_w_0().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(secondary).child(name))
                    .when(stackable, |d| d.child(self.render_toggle(gi, top, open, under, look, cx)))
                    .when(removable, |d| d.child(div().flex_shrink_0().opacity(0.0).group_hover("notif-group-head", |s| s.opacity(1.0)).child(group_x))),
            );
            for Card { toast, shot } in cards {
                let t = &snap.toasts[toast];
                let card = match t.pictures.get(shot).filter(|_| shot > 0) {
                    Some(p) => self.render_shot(t.id, shot, p, under > 0, (now, today), look, words, cx),
                    None => self.render_item(t, under > 0, removable, (now, today), look, words, cx),
                };
                if under == 0 {
                    column = column.child(card);
                    continue;
                }
                // the edges of the cards under the top one, each narrower than the one above it
                let alpha = self.leave_state(t.id, at).0;
                let line = secondary.opacity(0.35);
                column = column.child(v_flex().w_full().flex_shrink_0().child(card).children((0..under.min(2)).map(|k| {
                    div()
                        .h(px(EDGE_H))
                        .mx(px(10. * (k + 1) as f32))
                        .flex_shrink_0()
                        .rounded_b(px(8.))
                        .border_b_1()
                        .border_l_1()
                        .border_r_1()
                        .border_color(line)
                        .bg(look.pal.field_fill().hsla())
                        .opacity(alpha * (1.0 - 0.3 * k as f32))
                })));
            }
        }
        column.into_any_element()
    }

    /// The button of a stack's heading: how many lie under the top card, or closing it again.
    fn render_toggle(&self, gi: usize, top: (u32, i64), open: bool, under: usize, look: &Look, cx: &mut Context<Self>) -> AnyElement {
        let (hover, pressed) = (look.pal.hover_fill().hsla(), look.pal.pressed_fill().hsla());
        let label = if open { t!("Daha az").to_string() } else { t!("+{n} daha").replace("{n}", &under.to_string()) };
        h_flex()
            .id(("notif-stack-toggle", gi))
            .h(px(24.))
            .px(px(8.))
            .gap(px(4.))
            .flex_shrink_0()
            .items_center()
            .rounded(px(6.))
            .cursor_pointer()
            .text_xs()
            .text_color(look.pal.text_secondary().hsla())
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(pressed))
            .child(label)
            .child(Icon::new(if open { L::ChevronUp } else { L::ChevronDown }).size(icon::SM))
            .on_click(cx.listener(move |this, _, _, cx| this.set_open(top, !open, cx)))
            .into_any_element()
    }

    fn render_header(&self, look: &Look, show_clear: bool, cx: &mut Context<Self>) -> AnyElement {
        let focus = self.stop("notif-clear", 0, cx);
        let mute_focus = self.stop("notif-mute", 0, cx);
        let muted = self.muted;
        let (hover, pressed, ring) = (look.pal.hover_fill().hsla(), look.pal.pressed_fill().hsla(), look.accent);
        h_flex()
            .h(px(notif_model::HEADER_H))
            .flex_shrink_0()
            .items_center()
            .px(px(4.))
            .child(div().flex_1().min_w_0().truncate().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(t!("Bildirimler")))
            .child(
                div()
                    .id("notif-mute")
                    .h(px(30.))
                    .px(px(10.))
                    .mr(px(4.))
                    .flex()
                    .items_center()
                    .rounded(px(8.))
                    .border_2()
                    .border_color(transparent_black())
                    .cursor_pointer()
                    .text_sm()
                    .track_focus(&mute_focus)
                    .focus_visible(move |s| s.border_color(ring))
                    .hover(move |s| s.bg(hover))
                    .active(move |s| s.bg(pressed))
                    .tooltip(|_, cx| rf_ui::tooltip::label(t!("Rahatsız etmeyin"), cx))
                    // only the bell: crossed out while the notifications are muted
                    .child(Icon::new(if muted { L::BellOff } else { L::Bell }).size(icon::MD))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_mute(cx))),
            )
            .when(show_clear, |d| {
                d.child(
                    div()
                        .id("notif-clear")
                        .h(px(30.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .rounded(px(8.))
                        .border_2()
                        .border_color(transparent_black())
                        .cursor_pointer()
                        .text_sm()
                        .track_focus(&focus)
                        .focus_visible(move |s| s.border_color(ring))
                        .hover(move |s| s.bg(hover))
                        .active(move |s| s.bg(pressed))
                        .child(t!("Tümünü temizle"))
                        .on_click(cx.listener(|this, _, _, cx| this.clear_all(cx))),
                )
            })
            .into_any_element()
    }

    fn render_message(&self, look: &Look, words: Words, access: Option<Access>, cx: &mut Context<Self>) -> AnyElement {
        let secondary = look.pal.text_secondary().hsla();
        let Some(a) = access else {
            // no notification
            return v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .child(Icon::new(L::Bell).size(px(28.)).text_color(secondary))
                .child(div().text_sm().text_color(secondary).child(t!("Bildirim yok")))
                .into_any_element();
        };
        let focus = self.stop("notif-privacy", 0, cx);
        let (hover, pressed, ring) = (look.pal.hover_fill().hsla(), look.pal.pressed_fill().hsla(), look.accent);
        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .px(px(12.))
            .child(div().text_sm().text_center().text_color(secondary).child(notif_model::access_line(a, words)))
            .child(
                div()
                    .id("notif-privacy")
                    .h(px(34.))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .rounded(px(10.))
                    .border_2()
                    .border_color(transparent_black())
                    .bg(look.pal.field_fill().hsla())
                    .cursor_pointer()
                    .text_sm()
                    .track_focus(&focus)
                    .focus_visible(move |s| s.border_color(ring))
                    .hover(move |s| s.bg(hover))
                    .active(move |s| s.bg(pressed))
                    .child(t!("Bildirim ayarlarını aç"))
                    .on_click(cx.listener(|this, _, _, cx| this.open_privacy(cx))),
            )
            .into_any_element()
    }
}

impl Render for NotifView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // hidden: nothing to build, nothing of the user's is held
        if !self.shown {
            return div().size_full().into_any_element();
        }
        let pal = super::panel::palette(cx);
        let look = Look::of(pal);
        let words = Words::current();
        // The island's glass is growing into this panel (`grow_host.rs`): the motion decides what is seen, the 120 ms easing stays out of it.
        let grown = super::grow_host::view_frame(super::panel::NOTIFICATIONS, window, cx);
        let fill = glass_watch::dock_panel_fill(look.dark, grown.map_or_else(|| self.popup.as_ref().is_none_or(|g| g.fallback()), |g| g.plain));
        let frame = match (self.anim, grown) {
            (_, Some(_)) | (None, None) => geo::Frame { opacity: 1.0, drop_px: 0.0, done: true },
            (Some((t, opening)), None) => geo::frame(t.elapsed().as_millis() as u32, opening, crate::settings::animations()),
        };
        let now = Instant::now();
        let leaving = self.leaving.iter().any(|(id, _, _)| self.leave_state(*id, now).2);
        if !frame.done || grown.is_some_and(|g| g.moving) || leaving {
            window.request_animation_frame();
        }

        // (the snapshot is taken out for the drawing, which needs `self` for the pictures, and put back)
        let snap = self.snapshot.take();
        // (one answer for the header's "clear all" and every row's x, from the snapshot in hand)
        let removable = snap.as_ref().is_some_and(Snapshot::removal_offered);
        let header = self.render_header(&look, removable, cx);
        let content = match &snap {
            None => {
                let secondary = look.pal.text_secondary().hsla();
                v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .child(Icon::new(L::Bell).size(px(28.)).text_color(secondary))
                    .child(div().text_sm().text_color(secondary).child(t!("Yükleniyor…")))
                    .into_any_element()
            }
            Some(s) if !s.access.may_read() => self.render_message(&look, words, Some(s.access), cx),
            Some(s) if s.toasts.is_empty() => self.render_message(&look, words, None, cx),
            Some(s) => self.render_list(s, removable, &look, words, cx),
        };
        self.snapshot = snap;

        let body = v_flex().size_full().p(px(notif_model::PAD)).gap(px(notif_model::GAP)).opacity(frame.opacity).mt(px(frame.drop_px)).child(header).child(content);
        let font = super::host::dock_font(cx);
        div()
            .id("notifications-panel")
            .relative()
            .size_full()
            .when_some(font, |d, f| d.font_family(f))
            .when(grown.is_none(), |d| d.bg(fill))
            .children(grown.map(|g| super::grow_view::wash(&g, fill)))
            .children(grown.and_then(|g| super::grow_view::hairline(&g, look.pal)))
            .text_color(look.pal.text().hsla())
            .text_size(px(13.))
            .track_focus(&self.focus)
            // (the drag of a card is followed on the whole panel: the pointer outruns the card)
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| this.swipe_to(f32::from(e.position.x), e.pressed_button, cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.swipe_end(cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.swipe_end(cx)))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| match ev.keystroke.key.as_str() {
                "escape" => {
                    cx.stop_propagation();
                    cx.defer(|cx| super::panel::close(CloseCause::Escape, cx));
                }
                "tab" => {
                    cx.stop_propagation();
                    if ev.keystroke.modifiers.shift {
                        window.focus_prev(cx);
                    } else {
                        window.focus_next(cx);
                    }
                }
                "down" | "up" => {
                    cx.stop_propagation();
                    this.move_cursor(ev.keystroke.key == "down", cx);
                }
                "enter" => {
                    if let Some(id) = this.cursor {
                        cx.stop_propagation();
                        match this.cursor_stack() {
                            Some((at, false, true)) => this.set_open(at, true, cx),
                            _ => this.open_app(id, cx),
                        }
                    }
                }
                "right" | "left" => {
                    if let Some((at, _, _)) = this.cursor_stack() {
                        cx.stop_propagation();
                        this.set_open(at, ev.keystroke.key == "right", cx);
                    }
                }
                "delete" | "backspace" => {
                    if let Some(id) = this.cursor {
                        cx.stop_propagation();
                        this.remove(id, cx);
                    }
                }
                _ => {}
            }))
            .child(match grown {
                Some(g) => super::grow_view::body(&g, body).into_any_element(),
                None => body.into_any_element(),
            })
            .into_any_element()
    }
}

/// A picture's small copy, at most `side` pixels on its longer side. Blocking: never on the interface thread.
fn preview_of(path: &Path, side: u32) -> Option<Arc<RenderImage>> {
    let b = rf_win::thumbs::get_image(path, side, Kind::ThumbnailOnly).ok()?;
    let mut buf = image::RgbaImage::from_raw(b.width, b.height, b.data)?;
    // (Windows may hand over more pixels than asked)
    if buf.width().max(buf.height()) > side {
        buf = image::DynamicImage::ImageRgba8(buf).thumbnail(side, side).to_rgba8();
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
}

/// The window to bring forward for a notification of `app_id`: the first (frontmost) window of the running app with that id.
fn window_of(groups: &[(String, Vec<rf_win::tasklist::Task>)], app_id: &str) -> Option<isize> {
    let id = app_id.trim();
    groups.iter().find(|(g, _)| g.eq_ignore_ascii_case(id)).and_then(|(_, tasks)| tasks.first()).map(|t| t.hwnd)
}

#[cfg(test)]
mod open_tests {
    use super::window_of;
    use rf_win::tasklist::Task;

    fn task(hwnd: isize) -> Task {
        Task { hwnd, title: String::new(), pid: 1, exe: None, app_id: None, minimized: false, relaunch: None }
    }

    #[test]
    fn a_notification_brings_its_running_app_forward_and_starts_it_only_when_none_runs() {
        let groups = vec![("Chrome".to_string(), vec![task(7), task(8)]), ("Discord".to_string(), vec![task(9)])];
        assert_eq!(window_of(&groups, "chrome"), Some(7), "the frontmost window of the app, id in any case");
        assert_eq!(window_of(&groups, "Spotify"), None, "not running: started");
        assert_eq!(window_of(&[("Chrome".to_string(), Vec::new())], "Chrome"), None);
    }
}

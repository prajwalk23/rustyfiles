//! What the bell's panel says and measures, as pure functions (`notif_view.rs` puts them on the screen): the panel's height for what
//! it shows, the words for the age of a notification and for a missing access, which cards a program's stack shows, and how the
//! keyboard cursor walks along the list.
//! The data side (grouping, order, the three-line clamp, the age, the difference between two polls) is `rf_win::toasts`.
//!
//! The words are passed a translator (`Words`), as in `cc_model.rs`, so a test can ask for both languages; every Turkish text used
//! here has its English pair in `i18n_en` (a test checks that).

use std::collections::HashSet;

use rf_win::toasts::picture::Picture;
use rf_win::toasts::{Access, Ago, Group, Toast};

use super::cc_model::Words;

// ------------------------------------------------------------------ measures (logical px)

pub const WIDTH: f32 = 380.0;
/// The space between the window's edge and the content.
pub const PAD: f32 = 12.0;
pub const HEADER_H: f32 = 44.0;
/// A program's heading in the list.
pub const GROUP_H: f32 = 32.0;
/// What a notification is tall at most: 8 px of padding above and below, the 2 px ring on both sides, the title's line (20), 2 px, and
/// up to three lines of text (16 each). It was 84, a row of three lines did not fit, and even one notification scrolled (Discord,
/// 2026-11-23: "even with a single notification I have to scroll").
pub const ITEM_H: f32 = 92.0;
/// A card's picture, and the space above it.
pub const PREVIEW_H: f32 = 150.0;
pub const PREVIEW_GAP: f32 = 4.0;
/// An earlier screenshot's card without its picture: its title's line, the padding and the ring.
pub const SHOT_H: f32 = 40.0;
/// What shows of each card lying under the top one of a stack (two at most).
pub const EDGE_H: f32 = 6.0;
/// The space between the header and the list, and between the rows of the list.
pub const GAP: f32 = 4.0;
const MIN_H: f32 = 190.0;
const MAX_H: f32 = 600.0;

// ------------------------------------------------------------------ a card dragged away

/// How far right a card is dragged, and let go, to clear its notification (logical px).
pub const SWIPE_CLEAR: f32 = 96.0;
/// A press that moved no further than this is still a click.
pub const SWIPE_SLOP: f32 = 4.0;

/// A card dragged `dx` right of where it was taken: how opaque it is and how far it has moved (logical px). It does not go left,
/// and it fades at once past the point where letting go clears it, so that point can be seen.
pub fn swipe_frame(dx: f32) -> (f32, f32) {
    let slide = dx.max(0.0);
    let alpha = if slide >= SWIPE_CLEAR { 0.4 } else { 1.0 - 0.25 * slide / SWIPE_CLEAR };
    (alpha, slide)
}

// ------------------------------------------------------------------ a notification leaving

/// How long one notification takes to leave (it slides to the side and fades), ms.
pub const LEAVE_MS: u32 = 220;
/// With "clear all" they leave one after the other, this long apart (ms)...
pub const LEAVE_APART_MS: u32 = 55;
/// ...but the last one starts no later than this after the first, however many there are (forty notifications do not take two seconds).
pub const LEAVE_SPREAD_MS: u32 = 440;
/// How far a leaving notification slides, logical px.
pub const LEAVE_SLIDE: f32 = 72.0;
/// How long the panel keeps a notification out of sight after asking Windows to remove it.
/// Must stay above `POLL_EVERY` (2 s) plus debounced removal read and WinRT latency so items do not snap back (issue 5158).
pub const LEAVE_HOLD_MS: u32 = 4000;

/// Whether a leaving notification has finished its slide-out animation and should be collapsed out of the list
/// instead of occupying an empty invisible row while waiting for Windows to confirm removal (issue 5158).
pub fn is_hidden_leaving(since_ms: i64) -> bool {
    since_ms >= i64::from(LEAVE_MS)
}

/// When notification `i` of `n` that leave together starts to go, ms after the first.
///
/// WHY: clearing should animate the notifications away one by one. They all vanished in the same frame, the moment
/// Windows had removed them.
pub fn leave_delay(i: usize, n: usize) -> u32 {
    if n <= 1 {
        return 0;
    }
    let apart = (LEAVE_SPREAD_MS / (n as u32 - 1)).min(LEAVE_APART_MS);
    apart * i as u32
}

/// How long the whole leaving of `n` takes, ms: when the last one has gone.
pub fn leave_total(n: usize) -> u32 {
    if n == 0 { 0 } else { leave_delay(n - 1, n) + LEAVE_MS }
}

/// A leaving notification `since_ms` after its own start: how opaque it is and how far it has slid (logical px). It picks up speed
/// as it goes (it is let go, not pushed); before its start it stands as it was, after `LEAVE_MS` it is gone.
pub fn leave_frame(since_ms: i64) -> (f32, f32) {
    let t = (since_ms as f32 / LEAVE_MS as f32).clamp(0.0, 1.0);
    (1.0 - t * t, LEAVE_SLIDE * t * t * t)
}

/// What the panel shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Content {
    /// The list has not been read yet (its size is guessed from the last count).
    Loading { items: usize },
    /// Access is not granted: one line and a button.
    NoAccess,
    /// "Bildirim yok".
    Empty,
    /// Program headings, notification cards, earlier screenshots' cards, the pictures on them and the edges under closed stacks.
    List { groups: usize, items: usize, shots: usize, previews: usize, edges: usize },
}

/// The window's height for what it shows: the header, the content as estimated, the padding; held between a small and a large size
/// (the list scrolls inside). The panel is placed with this, 8 px above its island, and grows upwards.
pub fn height(c: Content) -> f32 {
    let body = match c {
        Content::Loading { items: 0 } | Content::Empty => 96.0,
        Content::NoAccess => 120.0,
        // (a guess of two notifications to a program, so one closed stack each, until the list has come)
        Content::Loading { items } => list(items.div_ceil(2), items.div_ceil(2), 0) + items.div_ceil(2) as f32 * EDGE_H,
        Content::List { groups, items, shots, previews, edges } => list(groups, items, shots) + previews as f32 * (PREVIEW_H + PREVIEW_GAP) + edges as f32 * EDGE_H,
    };
    (HEADER_H + GAP + body + 2.0 * PAD).clamp(MIN_H, MAX_H)
}

/// The list's height: the headings, the cards and the gaps between them all.
fn list(groups: usize, items: usize, shots: usize) -> f32 {
    let rows = groups + items + shots;
    groups as f32 * GROUP_H + items as f32 * ITEM_H + shots as f32 * SHOT_H + rows.saturating_sub(1) as f32 * GAP
}

// ------------------------------------------------------------------ stacks

pub use rf_win::toasts::Card;

/// The cards of the stacks the user has opened, by their notification's number and their own time: one notification's cards can
/// lie in several stacks, and its screenshots move up a place when others are taken out.
pub type Open = HashSet<(u32, i64)>;

/// What tells a card apart in [`Open`].
pub fn key(c: Card, toasts: &[Toast]) -> (u32, i64) {
    (toasts[c.toast].id, c.created(toasts))
}

/// Whether the user has opened this stack. A stack stays open when another card joins it or the one on top goes.
pub fn is_open(g: &Group, toasts: &[Toast], open: &Open) -> bool {
    g.cards.iter().any(|&c| open.contains(&key(c, toasts)))
}

/// The stack Left and Right act on for the keyboard's notification `id`: the one its own card is in, else (it stands alone) the
/// first with its earlier screenshots. `true` beside it: its own card is in it.
pub fn stack_of<'a>(groups: &'a [Group], toasts: &[Toast], id: u32) -> Option<(&'a Group, bool)> {
    let g = groups.iter().find(|g| g.cards.len() > 1 && g.cards.iter().any(|c| toasts[c.toast].id == id))?;
    Some((g, g.cards.iter().any(|c| c.shot == 0 && toasts[c.toast].id == id)))
}

/// The cards of a group that are drawn, and how many lie under the top one. A group with several is a stack until the user
/// opens it: only its newest shows. `going`: a notification is on its way out; `gone`: it has finished leaving.
pub fn shown(g: &Group, toasts: &[Toast], open: bool, going: impl Fn(u32) -> bool, gone: impl Fn(u32) -> bool) -> (Vec<Card>, usize) {
    let mut all = g.cards.clone();
    let total = all.len();
    // (a whole stack on its way out goes as one: the ones under the top do not show one after the other)
    if !open && total > 1 && all.iter().all(|c| going(toasts[c.toast].id)) {
        return if gone(toasts[all[0].toast].id) { (Vec::new(), 0) } else { (vec![all[0]], total - 1) };
    }
    all.retain(|c| !gone(toasts[c.toast].id));
    if open || all.len() < 2 {
        return (all, 0);
    }
    let under = all.len() - 1;
    all.truncate(1);
    (all, under)
}

/// The notifications the keyboard walks, in the order they are drawn (not those under a closed stack).
pub fn order(groups: &[Group], toasts: &[Toast], open: &Open) -> Vec<u32> {
    groups.iter().flat_map(|g| shown(g, toasts, is_open(g, toasts, open), |_| false, |_| false).0).filter(|c| c.shot == 0).map(|c| toasts[c.toast].id).collect()
}

/// The cursor after the stacks changed: a notification that went under a stack's top hands the cursor to that top.
pub fn cursor_on_top(groups: &[Group], toasts: &[Toast], order: &[u32], cursor: Option<u32>) -> Option<u32> {
    let c = cursor?;
    if order.contains(&c) {
        return Some(c);
    }
    let own = |g: &&Group| g.cards.iter().any(|k| k.shot == 0 && toasts[k.toast].id == c);
    let top = groups.iter().find(own).and_then(|g| g.cards.iter().find(|k| k.shot == 0)).map(|k| toasts[k.toast].id);
    top.or(Some(c))
}

/// What the list shows, counted. `has_picture`: whether a picture gets its place on the card (one that could not be read does not).
pub fn content(groups: &[Group], toasts: &[Toast], open: &Open, has_picture: impl Fn(&Picture) -> bool) -> Content {
    let (mut items, mut shots, mut previews, mut edges) = (0, 0, 0, 0);
    for g in groups {
        let (cards, under) = shown(g, toasts, is_open(g, toasts, open), |_| false, |_| false);
        edges += under.min(2);
        for c in cards {
            if c.shot == 0 {
                items += 1;
            } else {
                shots += 1;
            }
            previews += usize::from(toasts[c.toast].pictures.get(c.shot).is_some_and(&has_picture));
        }
    }
    Content::List { groups: groups.len(), items, shots, previews, edges }
}

// ------------------------------------------------------------------ words

/// The age as the right end of a notification says it: "şimdi", "5 dk", "2 sa", "dün", or the date `date` (already written in the
/// user's own format).
pub fn time_text(ago: Ago, date: &str, w: Words) -> String {
    let tr = w.tr;
    match ago {
        Ago::Now => tr("şimdi").to_string(),
        Ago::Minutes(n) => format!("{n} {}", tr("dk")),
        Ago::Hours(n) => format!("{n} {}", tr("sa")),
        Ago::Yesterday => tr("dün").to_string(),
        Ago::Date => date.to_string(),
    }
}

/// The one line the panel says when the list cannot be read, with the button under it.
pub fn access_line(a: Access, w: Words) -> &'static str {
    let tr = w.tr;
    match a {
        Access::Unavailable => tr("Bildirimler okunamadı."),
        _ => tr("Bildirimlere erişim kapalı. Windows'ta izin verin."),
    }
}

/// A program's heading when Windows would not say its name.
pub fn unknown_app(w: Words) -> &'static str {
    (w.tr)("Bilinmeyen uygulama")
}

// ------------------------------------------------------------------ the keyboard

/// The cursor after an arrow key. No cursor yet: Down takes the first, Up the last. The ends hold (no wrapping: the list is short
/// and a key that goes round loses the user's place).
pub fn step_cursor(order: &[u32], cursor: Option<u32>, down: bool) -> Option<u32> {
    if order.is_empty() {
        return None;
    }
    let at = cursor.and_then(|c| order.iter().position(|&i| i == c));
    let next = match (at, down) {
        (None, true) => 0,
        (None, false) => order.len() - 1,
        (Some(i), true) => (i + 1).min(order.len() - 1),
        (Some(i), false) => i.saturating_sub(1),
    };
    Some(order[next])
}

/// The position of the notification `id` among the children of the list's column (each group's heading is a child, then its
/// cards; a closed stack is one child), for scrolling the cursor into view.
pub fn child_index(groups: &[Group], toasts: &[Toast], open: &Open, id: u32) -> Option<usize> {
    let mut at = 0;
    for g in groups {
        at += 1;
        for c in shown(g, toasts, is_open(g, toasts, open), |_| false, |_| false).0 {
            if c.shot == 0 && toasts[c.toast].id == id {
                return Some(at);
            }
            at += 1;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifications_leave_one_after_the_other_and_many_of_them_do_not_take_longer() {
        use super::{LEAVE_APART_MS, LEAVE_MS, LEAVE_SLIDE, LEAVE_SPREAD_MS, leave_delay, leave_frame, leave_total};
        // one: at once
        assert_eq!((leave_delay(0, 1), leave_total(1)), (0, LEAVE_MS));
        // a few: each a fixed time after the one before
        assert_eq!([leave_delay(0, 4), leave_delay(1, 4), leave_delay(3, 4)], [0, LEAVE_APART_MS, 3 * LEAVE_APART_MS]);
        // many: closer together, so the last starts within the spread
        assert!(leave_delay(39, 40) <= LEAVE_SPREAD_MS && leave_delay(39, 40) > LEAVE_SPREAD_MS - 40, "{}", leave_delay(39, 40));
        assert!(leave_delay(1, 40) > 0 && leave_delay(1, 40) < LEAVE_APART_MS);
        assert!(leave_total(40) <= LEAVE_SPREAD_MS + LEAVE_MS);
        assert_eq!(leave_total(0), 0);
        // one notification: whole and in its place until its turn, gone and slid away at the end, and never the other way round
        assert_eq!(leave_frame(-30), (1.0, 0.0));
        assert_eq!(leave_frame(0), (1.0, 0.0));
        assert_eq!(leave_frame(i64::from(LEAVE_MS)), (0.0, LEAVE_SLIDE));
        assert_eq!(leave_frame(9_000), (0.0, LEAVE_SLIDE));
        let mut last = (1.0f32, 0.0f32);
        for ms in (0..=i64::from(LEAVE_MS)).step_by(10) {
            let f = leave_frame(ms);
            assert!(f.0 <= last.0 && f.1 >= last.1, "at {ms} ms");
            last = f;
        }
    }

    use rf_win::toasts::group;

    fn tr_tr(s: &'static str) -> &'static str {
        s
    }

    fn tr_en(s: &'static str) -> &'static str {
        crate::i18n_en::EN.iter().find(|(k, _)| *k == s).map(|(_, v)| *v).unwrap_or_else(|| panic!("no English pair for {s:?}"))
    }

    const TR: Words = Words { tr: tr_tr, pct: |p| format!("%{p}") };
    const EN: Words = Words { tr: tr_en, pct: |p| format!("{p}%") };

    fn toast(id: u32, app_id: &str, created: i64) -> Toast {
        Toast { id, app_id: app_id.into(), app: app_id.into(), title: String::new(), body: String::new(), created, pictures: Vec::new() }
    }

    #[test]
    fn the_age_is_said_in_both_languages() {
        let say = |a, w| time_text(a, "12.11.2026", w);
        assert_eq!(say(Ago::Now, TR), "şimdi");
        assert_eq!(say(Ago::Now, EN), "now");
        assert_eq!(say(Ago::Minutes(5), TR), "5 dk");
        assert_eq!(say(Ago::Minutes(5), EN), "5 min");
        assert_eq!(say(Ago::Hours(2), TR), "2 sa");
        assert_eq!(say(Ago::Hours(2), EN), "2 h");
        assert_eq!(say(Ago::Yesterday, TR), "dün");
        assert_eq!(say(Ago::Yesterday, EN), "yesterday");
        assert_eq!(say(Ago::Date, TR), "12.11.2026");
        assert_eq!(say(Ago::Date, EN), "12.11.2026", "the date is already in the user's own format");
    }

    #[test]
    fn the_missing_access_is_one_line_in_both_languages() {
        for a in [Access::Denied, Access::NotAsked, Access::Unavailable] {
            for w in [TR, EN] {
                let line = access_line(a, w);
                assert!(!line.is_empty() && !line.contains('\n'), "{a:?}: {line:?}");
            }
        }
        assert_ne!(access_line(Access::Denied, TR), access_line(Access::Unavailable, TR));
        assert_eq!(access_line(Access::Denied, EN), "Notification access is off. Allow it in Windows.");
        assert_eq!(unknown_app(EN), "Unknown app");
        // the other words of the panel
        for k in ["Bildirimler", "Bildirim yok", "Tümünü temizle", "Bu bildirimi kaldır", "Bu uygulamanın bildirimlerini temizle", "Bildirim ayarlarını aç"] {
            assert!(!tr_en(k).is_empty());
        }
    }

    #[test]
    fn the_panels_height_follows_what_it_shows_and_stays_between_its_limits() {
        let h = |c| height(c);
        assert_eq!(h(Content::Empty), h(Content::Loading { items: 0 }));
        assert!(h(Content::Empty) >= MIN_H);
        assert!(h(Content::NoAccess) >= h(Content::Empty));
        let l = |groups, items| h(Content::List { groups, items, shots: 0, previews: 0, edges: 0 });
        assert!(l(1, 1) > h(Content::Empty) - 1.0);
        assert!(l(2, 3) > l(1, 1));
        assert_eq!(l(30, 90), MAX_H, "a long list scrolls inside the largest panel");
        // the guess before the first reading is a closed stack of two for each program
        assert_eq!(h(Content::Loading { items: 4 }), h(Content::List { groups: 2, items: 2, shots: 0, previews: 0, edges: 2 }));
        assert!(l(3, 6) <= MAX_H);
        // a picture makes the panel taller
        assert!(h(Content::List { groups: 1, items: 1, shots: 0, previews: 1, edges: 1 }) >= l(1, 1) + PREVIEW_H);
        // one notification of three lines fits without scrolling: header, gap, heading, gap, the row, the padding
        assert!(l(1, 1) >= HEADER_H + GAP + GROUP_H + GAP + (16.0 + 4.0 + 20.0 + 2.0 + 3.0 * 16.0) + 2.0 * PAD);
    }

    #[test]
    fn the_arrows_walk_the_list_and_stop_at_its_ends() {
        let o = [5, 6, 7];
        assert_eq!(step_cursor(&o, None, true), Some(5));
        assert_eq!(step_cursor(&o, None, false), Some(7));
        assert_eq!(step_cursor(&o, Some(5), true), Some(6));
        assert_eq!(step_cursor(&o, Some(7), true), Some(7), "no wrapping");
        assert_eq!(step_cursor(&o, Some(5), false), Some(5));
        assert_eq!(step_cursor(&o, Some(7), false), Some(6));
        assert_eq!(step_cursor(&o, Some(99), true), Some(5), "a cursor that is gone starts over");
        assert_eq!(step_cursor(&[], Some(1), true), None);
    }

    #[test]
    fn the_scroll_target_counts_the_headings() {
        let list = vec![toast(1, "a", 100), toast(2, "b", 300), toast(3, "a", 200)];
        let g = group(&list);
        // b (300): heading, id 2. a: heading, id 3 (200), id 1 (100)
        let open: Open = [(3, 200)].into();
        assert_eq!(child_index(&g, &list, &open, 2), Some(1));
        assert_eq!(child_index(&g, &list, &open, 3), Some(3));
        assert_eq!(child_index(&g, &list, &open, 1), Some(4));
        assert_eq!(child_index(&g, &list, &open, 9), None);
        assert_eq!(child_index(&g, &list, &HashSet::new(), 1), None, "under a closed stack");
    }

    #[test]
    fn several_of_a_program_are_a_stack_until_it_is_opened() {
        let list = vec![toast(1, "a", 100), toast(2, "a", 300), toast(3, "a", 200), toast(4, "b", 50)];
        let g = group(&list);
        let none = HashSet::new();
        let open: Open = [(1, 100)].into();
        let no = |_| false;
        assert_eq!(shown(&g[0], &list, false, no, no), (vec![Card { toast: 1, shot: 0 }], 2));
        assert_eq!(shown(&g[0], &list, true, no, no).0.len(), 3);
        assert_eq!(shown(&g[1], &list, false, no, no), (vec![Card { toast: 3, shot: 0 }], 0), "one alone is no stack");
        assert_eq!(order(&g, &list, &none), [2, 4]);
        assert_eq!(order(&g, &list, &open), [2, 3, 1, 4]);
        // closing the stack over the cursor leaves it on the top
        assert_eq!(cursor_on_top(&g, &list, &[2, 4], Some(1)), Some(2));
        assert_eq!(cursor_on_top(&g, &list, &[2, 4], Some(4)), Some(4));
        // the top one removed: the next shows once it has gone
        assert_eq!(shown(&g[0], &list, false, |id| id == 2, |id| id == 2), (vec![Card { toast: 2, shot: 0 }], 1));
        // all of them removed: the top one leaves alone, then nothing
        assert_eq!(shown(&g[0], &list, false, |_| true, no), (vec![Card { toast: 1, shot: 0 }], 2));
        assert_eq!(shown(&g[0], &list, false, |_| true, |id| id == 2), (Vec::new(), 0));
    }

    #[test]
    fn a_notification_with_earlier_screenshots_is_a_stack_of_its_own() {
        let picture = |created| Picture { path: std::path::PathBuf::from(format!("{created}.png")), created };
        let mut t = toast(7, "snip", 100);
        t.pictures = vec![picture(0), picture(90), picture(80), picture(70)];
        let list = vec![t];
        let g = group(&list);
        assert_eq!(content(&g, &list, &HashSet::new(), |_| true), Content::List { groups: 1, items: 1, shots: 0, previews: 1, edges: 2 });
        let open: Open = [(7, 100)].into();
        assert_eq!(content(&g, &list, &open, |_| true), Content::List { groups: 1, items: 1, shots: 3, previews: 4, edges: 0 });
        assert_eq!(content(&g, &list, &open, |p| p.created == 0), Content::List { groups: 1, items: 1, shots: 3, previews: 1, edges: 0 });
        assert_eq!(order(&g, &list, &open), [7], "the keyboard walks notifications, not their earlier screenshots");
    }

    #[test]
    fn another_programs_notification_splits_earlier_screenshots_off_into_their_own_stack() {
        let picture = |created| Picture { path: std::path::PathBuf::from(format!("{created}.png")), created };
        let mut t = toast(7, "snip", 400);
        t.pictures = vec![picture(0), picture(200), picture(100)];
        let list = vec![t, toast(8, "web", 300)];
        let g = group(&list);
        assert_eq!(content(&g, &list, &HashSet::new(), |_| true), Content::List { groups: 3, items: 2, shots: 1, previews: 2, edges: 1 });
        assert_eq!(order(&g, &list, &HashSet::new()), [7, 8]);
        // Right on the screenshot just taken opens the older ones further down; Enter does not (they are not under it)
        let (stack, own) = stack_of(&g, &list, 7).unwrap();
        assert!(!own);
        assert_eq!(key(stack.cards[0], &list), (7, 200));
        assert!(is_open(stack, &list, &[(7, 200)].into()) && !is_open(&g[0], &list, &[(7, 200)].into()));
        assert!(stack_of(&g, &list, 8).is_none());
    }

    #[test]
    fn a_stack_is_of_neighbours_in_time_and_stays_open_when_two_become_one() {
        let list = vec![toast(1, "a", 400), toast(2, "b", 300), toast(3, "a", 200), toast(4, "a", 100)];
        let g = group(&list);
        assert_eq!(g.iter().map(|g| g.cards.len()).collect::<Vec<_>>(), [1, 1, 2], "b lies between a's");
        // the lower stack is open; b goes, and a's become one, open as well
        let open: Open = [(3, 200)].into();
        let left: Vec<Toast> = list.iter().filter(|t| t.id != 2).cloned().collect();
        let g = group(&left);
        assert_eq!(g.len(), 1);
        assert!(is_open(&g[0], &left, &open));
        assert_eq!(order(&g, &left, &open), [1, 3, 4]);
    }

    #[test]
    fn a_card_is_dragged_only_to_the_right_and_shows_when_letting_go_clears_it() {
        assert_eq!(swipe_frame(-40.0), (1.0, 0.0), "not to the left");
        assert_eq!(swipe_frame(0.0), (1.0, 0.0));
        let (near, far) = (swipe_frame(SWIPE_CLEAR - 1.0), swipe_frame(SWIPE_CLEAR));
        assert!(near.0 > far.0 + 0.2, "{near:?} {far:?}");
        assert_eq!(far.1, SWIPE_CLEAR);
    }

    #[test]
    fn a_notification_that_has_slid_out_leaves_the_layout() {
        // Slide-out completion hides the row from layout.
        assert!(!is_hidden_leaving(0));
        assert!(!is_hidden_leaving(i64::from(LEAVE_MS) - 1));
        assert!(is_hidden_leaving(i64::from(LEAVE_MS)));
        assert!(LEAVE_HOLD_MS > 2000);
    }
}

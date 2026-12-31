//! The control centre's decisions, with no window in them: which tiles and sections a machine gets, how tall the panel is for them,
//! the words on each tile for a snapshot (Turkish or English), which symbol a state gets, and the slider's pointer arithmetic. The
//! view (`control_centre.rs`) only puts these on the screen.
//!
//! The words are passed a translator (`Words`) instead of reading the app's language, so a test can ask for both languages in the
//! same run without touching the global one; every Turkish text used here has its English pair in `i18n_en` (a test checks that).

use rf_ui::IconName as L;
use rf_win::sysstatus::audio::{AudioSnapshot, VolumeGlyph};
use rf_win::sysstatus::bluetooth::{BluetoothSnapshot, Power};
use rf_win::sysstatus::inuse::InUse;
use rf_win::sysstatus::toggles::PowerMode;
use rf_win::sysstatus::media::{MediaSession, Timeline};
use rf_win::sysstatus::network::{DnsOwner, Link, NetworkGlyph, NetworkSnapshot, Reach, SIGN_IN_PAGE, dns_owner, router_page, wifi_steps};
use rf_win::sysstatus::power::BatterySnapshot;
use rf_win::sysstatus::wifi::{Listing, WifiSnapshot};

// ------------------------------------------------------------------ measures (logical px)

pub const WIDTH: f32 = 360.0;
/// The space between the window's edge and the cards.
pub const PAD: f32 = 12.0;
pub const CARD_HORIZONTAL_PADDING: f32 = 24.0;
pub const GAP: f32 = 10.0;
pub const TILE_H: f32 = 64.0;
pub const MEDIA_H: f32 = 88.0;
pub const SOUND_H: f32 = 72.0;
pub const BRIGHTNESS_H: f32 = 72.0;
pub const BOTTOM_H: f32 = 36.0;
/// The tall cards of the panel's edit mode ([`Size::Tall`]): media with the large artwork and its controls under it, the sound card
/// with a row for the speaker and one for the microphone, the brightness card with a row for each display.
pub const MEDIA_TALL_H: f32 = 172.0;
pub const SOUND_TALL_H: f32 = 128.0;
/// A tall card's row (its round button and its slider) and the line under the card's rows; the padding of a card.
pub const TALL_ROW_H: f32 = 28.0;
pub const TALL_LINE_H: f32 = 20.0;
pub const CARD_PAD: f32 = 12.0;

/// The tall brightness card's height for `displays` displays: a row each, the gaps between them, the line, the padding.
pub fn brightness_tall_height(displays: usize) -> f32 {
    let n = displays.max(1) as f32;
    2.0 * CARD_PAD + n * TALL_ROW_H + (n - 1.0) * ROW_GAP + TALL_LINE_H
}
/// A round button at the head of a slider (the speaker, the microphone, a display's number): what an item of a row that opens one
/// item at a time is while it is not the open one.
pub const HEAD: f32 = 28.0;
/// The gap between two things of a card's row.
pub const ROW_GAP: f32 = 8.0;
/// The inner width of a card (the panel less its padding and the card's own).
pub const CARD_INNER: f32 = WIDTH - 2.0 * PAD - CARD_HORIZONTAL_PADDING;
/// The line that says who is using the microphone or the camera.
pub const IN_USE_H: f32 = 20.0;
/// A detail (the outputs, a tile's list) is one card: this padding round it, a head (its name, and a radio's switch), rows.
pub const DETAIL_PAD: f32 = 8.0;
pub const DETAIL_HEAD_H: f32 = 32.0;
pub const DETAIL_ROW_H: f32 = 30.0;
/// The rows a detail's card shows without the panel growing for it, when it has that many: see [`sections`].
pub const DETAIL_USABLE_ROWS: usize = 5;
/// A press on a radio's button is the state its tile shows for this long, while Windows has not yet said so.
pub const RADIO_PENDING_MS: u64 = 4_000;
/// The spring a detail opens out and folds back with: the time the motion is felt to take, and how far it swings past its end
/// (`rf_win::dock::spring`; a little bounce, so that it is seen to be a spring and comes to rest at once).
pub const UNFOLD_MS: f32 = 380.0;
pub const UNFOLD_BOUNCE: f32 = 0.25;
/// A click on the speaker is the "latest" state for this long, while the audio thread has not yet answered with a snapshot.
pub const MUTE_PENDING_MS: u64 = 1_000;
/// Minimum spacing between two volume-preview beeps during rapid wheel scrolling or held arrow keys.
pub const VOLUME_CHIME_COOLDOWN_MS: u64 = 180;
/// A slider's width in its card (the card's inner width less the buttons at its ends).
pub const SLIDER_W: f32 = 240.0;

// ------------------------------------------------------------------ what is shown

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tile {
    Wifi,
    Network,
    Bluetooth,
    Battery,
}

/// The connectivity tiles this machine gets, in their order. A tile whose source is not there (no Wi-Fi or Bluetooth radio, no
/// battery, no network source) is left out, not shown dead; a source that has not answered yet (`None`) gets none either.
///
/// A machine with a Wi-Fi radio has a Wi-Fi tile (also on a PC on a cable whose Wi-Fi is off): the two radios first, then the network tile for a connection that is NOT Wi-Fi (the cable). There the network tile
/// has nothing to say while the machine is on Wi-Fi or on nothing, and is left out. Without a Wi-Fi radio the network tile is the
/// network's one tile and comes first, as before.
pub fn tiles(net: Option<&NetworkSnapshot>, wifi: Option<&WifiSnapshot>, bt: Option<&BluetoothSnapshot>, battery: Option<&BatterySnapshot>) -> Vec<Tile> {
    let mut v = Vec::new();
    let has_wifi = wifi.is_some_and(|w| w.available);
    let has_bt = bt.is_some_and(|b| b.available);
    let net = net.filter(|n| n.available);
    if has_wifi {
        v.push(Tile::Wifi);
        if has_bt {
            v.push(Tile::Bluetooth);
        }
        if net.is_some_and(|n| !matches!(n.link, Link::WiFi { .. } | Link::Disconnected)) {
            v.push(Tile::Network);
        }
    } else {
        if net.is_some() {
            v.push(Tile::Network);
        }
        if has_bt {
            v.push(Tile::Bluetooth);
        }
    }
    if battery.is_some_and(|b| b.present) {
        v.push(Tile::Battery);
    }
    v
}

/// A part of the panel that opens out, one at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
    /// The output devices: opens out UPWARDS from the sound card.
    Outputs,
    /// The input devices: opens out UPWARDS from the microphone's card.
    Inputs,
    /// Every output device in use with its own slider, and under it the programs that play there, each with a slider for its own
    /// level: opens out UPWARDS from the sound card, by a button of its own (issue 22: under the output devices it was two clicks and
    /// a scroll away).
    Mixer,
    /// Every display's brightness together, and each on its own: opens out UPWARDS from the brightness card.
    Screens,
    /// A tile's own list: opens out DOWNWARDS from the tiles.
    Wifi,
    Bluetooth,
    Network,
}

impl Detail {
    /// It opens out upwards, from a card under it (the others open downwards, from the tiles).
    pub fn upwards(self) -> bool {
        matches!(self, Detail::Outputs | Detail::Inputs | Detail::Mixer | Detail::Screens)
    }
}

/// The detail a tile opens (the battery's has none: it opens Windows' page).
pub fn detail_of(tile: Tile) -> Option<Detail> {
    match tile {
        Tile::Wifi => Some(Detail::Wifi),
        Tile::Bluetooth => Some(Detail::Bluetooth),
        Tile::Network => Some(Detail::Network),
        Tile::Battery => None,
    }
}

/// How tall a detail's card is for `rows` rows under its head.
pub fn detail_height(rows: usize) -> f32 {
    2.0 * DETAIL_PAD + DETAIL_HEAD_H + rows as f32 * DETAIL_ROW_H
}

/// What decides the sections of the panel.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Shown {
    /// A program is using the microphone or the camera: the line that says so.
    pub in_use: bool,
    pub tiles: usize,
    /// A media session exists.
    pub media: bool,
    /// A sound device exists, an output or a microphone: the one sound card (they share its row: [`Swap`]).
    pub sound: bool,
    /// How many displays answer: they share the one brightness card's row (0: no card).
    pub brightness: usize,
    /// What is opened out, and how many rows it has; `None` while nothing is.
    pub detail: Option<(Detail, usize)>,
    /// The sections in the order and at the sizes the user arranged them in the panel's edit mode ([`plan`]); `None`: the
    /// panel's own order from the fields above, everything at its normal size.
    pub order: Option<Order>,
    /// The run of tiles (its number in the plan) that holds the tile whose list is opened out: a tile's list opens out under the
    /// run it stands in.
    pub detail_run: usize,
}

/// The most sections a plan can have: the line, three cards and the runs of tiles between them.
pub const MAX_SECTIONS: usize = 12;

/// The sections of a plan, kept in a plain value so that [`Shown`] stays one.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Order {
    list: [Option<Section>; MAX_SECTIONS],
}

impl Order {
    pub fn of(sections: &[Section]) -> Order {
        let mut list = [None; MAX_SECTIONS];
        for (slot, s) in list.iter_mut().zip(sections) {
            *slot = Some(*s);
        }
        Order { list }
    }

    pub fn sections(&self) -> impl Iterator<Item = Section> + '_ {
        self.list.iter().map_while(|s| *s)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Section {
    InUse,
    /// A run of tiles, two to a row (a wide one takes a row alone): the number of rows, and which run it is (its place in
    /// [`Plan::runs`]; the panel's own order has one run, 0).
    Tiles(usize, usize),
    /// What plays; `true` is the tall card, with the large artwork.
    Media(bool),
    /// What is opened out, as one card of this height, IN THE PLACE of the sections it covers. (Made by [`sections`] alone, which
    /// is the layout in the form the tests read; the view draws from [`layout`].)
    #[cfg_attr(not(test), allow(dead_code))]
    Detail(Detail, f32),
    /// The speaker and the microphone, in one row; `true` is the tall card, a row and a slider for each.
    Sound(bool),
    /// The brightness card: how many displays share its row; `true` is the tall card, a row and a slider for each display.
    Brightness(usize, bool),
    /// The quick buttons and the panel's own three, in one row.
    Bottom,
}

/// The place a detail opens out in.
#[derive(Clone, Debug, PartialEq)]
pub struct Area {
    pub kind: Detail,
    /// The card's height when it is fully opened out.
    pub height: f32,
    /// The sections it takes the place of (top to bottom) and the room they have, gaps included.
    pub covered: Vec<Section>,
    pub room: f32,
    /// It opens out upwards, its bottom edge staying (the outputs, from the sound card); else downwards, its top edge staying (a
    /// tile's list, from the tiles).
    pub upwards: bool,
}

impl Area {
    /// The height of the area's place in the panel while the detail is opened out by `t` (0 folded, 1 open): the room of what it
    /// covers, growing to the card's height where that is more. Never past its ends, whatever the spring does.
    pub fn place(&self, t: f32) -> f32 {
        self.room + (self.height - self.room) * t.clamp(0.0, 1.0)
    }

    /// The card's own height then: it GROWS from nothing at the edge that stays, and the spring may carry it a little past.
    pub fn card(&self, t: f32) -> f32 {
        (self.height * t).max(0.0)
    }

    /// The part of a gap this place does not need yet. A detail that takes the place of NOTHING (a machine where nothing stands
    /// above the sound card, or nothing under the tiles) is a section more than the panel had, and with it a gap more: the gap
    /// comes with the card as it opens, so that the folded panel is exactly the panel without a detail.
    pub fn spare_gap(&self, t: f32) -> f32 {
        if self.room > 0.0 { 0.0 } else { GAP * (1.0 - t.clamp(0.0, 1.0)) }
    }
}

/// The panel from top to bottom: sections, the place of the detail that is opened out (if one is), sections.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub before: Vec<Section>,
    pub area: Option<Area>,
    pub after: Vec<Section>,
}

/// The sections a machine gets, top to bottom, without the bottom row (which is always there) and with nothing opened out: who
/// uses the microphone, the tiles, what plays, the sound, the brightness.
///
/// ONE ROW FOR THE THINGS OF ONE KIND (the panel had a card for the speaker, one for the microphone
/// and a slider for each display, which took too much room with several monitors): the speaker and the microphone are one card, the displays are one card,
/// and in each the one that was pressed has the slider while the others are a round button ([`Swap`]). The quick buttons stand in
/// the bottom row, in the room beside the panel's own three.
fn base(s: &Shown) -> Vec<Section> {
    if let Some(order) = &s.order {
        return order.sections().collect();
    }
    [
        s.in_use.then_some(Section::InUse),
        (s.tiles > 0).then(|| Section::Tiles(s.tiles.div_ceil(2), 0)),
        s.media.then_some(Section::Media(false)),
        s.sound.then_some(Section::Sound(false)),
        (s.brightness > 0).then_some(Section::Brightness(s.brightness, false)),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The panel's layout.
///
/// A DETAIL TAKES THE PLACE OF OTHER SECTIONS, it is not added to them (so the panel does not grow; a tile's detail opens downwards the same
/// way). A list of devices opens out UPWARDS from its card (the outputs from the sound card, the inputs
/// from the microphone's): its card stands where everything above that card was, and the card that was pressed stays where it
/// is. The displays' card does the same from the brightness card. A tile's list opens out DOWNWARDS: its card stands where everything under the tiles was, and the tiles stay. The card is as
/// tall as the room it takes, so the panel keeps its height; its rows scroll when they are more than fit. ONLY when that room is
/// too small to be a list at all is the card taller than the room: as tall as its rows want, up to `DETAIL_USABLE_ROWS` of them,
/// and the panel grows by the difference while the card opens. A detail whose owner is not there (no sound device, no tiles) is
/// not laid out.
pub fn layout(s: &Shown) -> Layout {
    let mut all = base(s);
    let owner = s.detail.and_then(|(d, rows)| {
        // (the outputs and the inputs both open out of the sound card, which has the speaker and the microphone)
        let at = all.iter().position(|sec| match d {
            Detail::Screens => matches!(sec, Section::Brightness(..)),
            d if d.upwards() => matches!(sec, Section::Sound(_)),
            _ => matches!(sec, Section::Tiles(_, run) if *run == s.detail_run),
        })?;
        Some((d, rows, at))
    });
    let Some((kind, rows, at)) = owner else {
        return Layout { before: all, area: None, after: vec![Section::Bottom] };
    };
    let upwards = kind.upwards();
    // (upwards: everything above the owner is covered and the owner leads what stays; downwards: the owner stays above and
    // everything under it is covered)
    let cut = if upwards { at } else { at + 1 };
    let tail = all.split_off(cut);
    let (before, covered, mut after) = if upwards { (Vec::new(), all, tail) } else { (all, tail, Vec::new()) };
    after.push(Section::Bottom);
    let room = covered.iter().map(section_height).sum::<f32>() + GAP * covered.len().saturating_sub(1) as f32;
    let area = Area { kind, height: room.max(detail_height(rows.min(DETAIL_USABLE_ROWS))), covered, room, upwards };
    Layout { before, area: Some(area), after }
}

/// The sections from top to bottom with the detail fully opened out (its card as one section). The layout as the tests read it.
#[cfg(test)]
pub fn sections(s: &Shown) -> Vec<Section> {
    let l = layout(s);
    l.before.into_iter().chain(l.area.map(|a| Section::Detail(a.kind, a.height))).chain(l.after).collect()
}

pub fn section_height(s: &Section) -> f32 {
    match s {
        Section::InUse => IN_USE_H,
        Section::Tiles(rows, _) => *rows as f32 * TILE_H + rows.saturating_sub(1) as f32 * GAP,
        Section::Media(tall) => if *tall { MEDIA_TALL_H } else { MEDIA_H },
        Section::Detail(_, h) => *h,
        Section::Sound(tall) => if *tall { SOUND_TALL_H } else { SOUND_H },
        Section::Brightness(n, tall) => if *tall { brightness_tall_height(*n) } else { BRIGHTNESS_H },
        Section::Bottom => BOTTOM_H,
    }
}

/// The panel's height: the sections, the gaps between them and the padding round them. (The bottom row is always there.) The
/// view asks [`height_at`]; this is its end, as the tests read it.
#[cfg(test)]
pub fn height(s: &Shown) -> f32 {
    height_at(s, 1.0)
}

/// The panel's height while the detail is opened out by `t` (see [`Area::place`]): the panel grows and shrinks WITH the card where
/// it has to grow at all.
pub fn height_at(s: &Shown, t: f32) -> f32 {
    let l = layout(s);
    let parts = l.before.len() + l.after.len() + usize::from(l.area.is_some());
    let sum: f32 = l.before.iter().chain(&l.after).map(section_height).sum::<f32>() + l.area.as_ref().map_or(0.0, |a| a.place(t) - a.spare_gap(t));
    2.0 * PAD + sum + GAP * parts.saturating_sub(1) as f32
}

/// How far a detail is opened out, moving on a spring: 0 folded, 1 open, a little past either on the way (the bounce). A motion
/// that is turned round in mid flight keeps its speed. Pure: the time is the caller's, in ms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unfold {
    from: f32,
    vel: f32,
    to: f32,
    started_ms: u64,
    settle_ms: u32,
}

impl Unfold {
    /// At rest, folded.
    pub const fn folded() -> Unfold {
        Unfold { from: 0.0, vel: 0.0, to: 0.0, started_ms: 0, settle_ms: 0 }
    }

    /// At rest, open (a detail that is there when the panel opens does not open out a second time).
    pub const fn open() -> Unfold {
        Unfold { from: 1.0, vel: 0.0, to: 1.0, started_ms: 0, settle_ms: 0 }
    }

    fn spring() -> rf_win::dock::spring::Spring {
        rf_win::dock::spring::Spring::new(UNFOLD_MS, UNFOLD_BOUNCE)
    }

    fn state(&self, now_ms: u64) -> (f32, f32) {
        let elapsed = now_ms.saturating_sub(self.started_ms);
        if elapsed >= u64::from(self.settle_ms) {
            return (self.to, 0.0);
        }
        let (e, v) = Self::spring().at(self.from - self.to, self.vel, elapsed as f32);
        (self.to + e, v)
    }

    /// Sets it going towards open or folded from where it is and as fast as it is; without animations it is there at once.
    pub fn go(&mut self, open: bool, now_ms: u64, animate: bool) {
        let to = if open { 1.0 } else { 0.0 };
        if !animate {
            *self = Unfold { from: to, vel: 0.0, to, started_ms: now_ms, settle_ms: 0 };
            return;
        }
        if self.to == to {
            return;
        }
        let (x, v) = self.state(now_ms);
        let settle = Self::spring().settle_ms(x - to, v, 0.002).ceil().min(3_000.0) as u32;
        *self = Unfold { from: x, vel: v, to, started_ms: now_ms, settle_ms: settle };
    }

    pub fn value(&self, now_ms: u64) -> f32 {
        self.state(now_ms).0
    }

    /// Where it is going: open.
    pub fn opening(&self) -> bool {
        self.to == 1.0
    }

    /// Grown panels animate their glass on a spring inside a fixed window, so the host only needs the endpoint; plain pop-ups follow `value(now_ms)` (issue 3295).
    pub fn host_height(&self, shown: &Shown, growing: bool, now_ms: u64) -> f32 {
        let t = if growing {
            if self.opening() { 1.0 } else { 0.0 }
        } else {
            self.value(now_ms)
        };
        height_at(shown, t)
    }

    pub fn remaining_ms(&self, now_ms: u64) -> u64 {
        u64::from(self.settle_ms).saturating_sub(now_ms.saturating_sub(self.started_ms))
    }

    /// It has come to rest.
    pub fn settled(&self, now_ms: u64) -> bool {
        self.remaining_ms(now_ms) == 0
    }
}

/// How many rows a detail has under its head, for what the sources say now (the view builds the same rows: a line that says why
/// there is no list, the list, and the way to Windows' page as the last row).
pub fn detail_rows(d: Detail, audio: Option<&AudioSnapshot>, mic: Option<&AudioSnapshot>, wifi: Option<&WifiSnapshot>, bt: Option<&BluetoothSnapshot>, net: Option<&NetworkSnapshot>) -> usize {
    match d {
        Detail::Outputs => audio.map_or(0, |a| a.devices.len()) + 1,
        Detail::Inputs => mic.map_or(0, |a| a.devices.len()) + 1,
        // (the programs' rows and the displays' are the panel's own to count: `mixer_rows`, `screen_rows`)
        Detail::Mixer | Detail::Screens => 0,
        Detail::Wifi => match wifi {
            Some(w) if w.power == Power::On && w.listing == Listing::Denied => 3,
            Some(w) if w.power == Power::On && !w.networks.is_empty() => w.networks.len() + 1,
            _ => 2,
        },
        Detail::Bluetooth => match bt {
            Some(b) if b.power == Power::On && !b.devices.is_empty() => b.devices.len() + 1,
            _ => 2,
        },
        Detail::Network => net.map_or(0, |n| network_rows(n, Words { tr: |s| s, pct: |_| String::new() }).len()) + 1,
    }
}

/// The state a radio's button shows: what the last press asked for (`ask`: on or off, and how many ms ago) while Windows has not
/// yet said so, for at most `RADIO_PENDING_MS`; else what Windows says. A radio that cannot be switched shows that, whatever was
/// pressed - except in the moments right after a press: a button is only pressed while the radio is not `Disabled`, and an adapter
/// that is coming up can say "disabled" (or leave the radio listing, which reads as disabled) for a moment before it answers, so
/// that word must not take the pressed state back (issue 3228: Bluetooth turned on from the dock vanished or fell back to off until it
/// had settled).
pub fn shown_power(actual: Power, ask: Option<(bool, u64)>) -> Power {
    match (actual, ask) {
        (_, Some((on, age))) if age < RADIO_PENDING_MS => {
            if on {
                Power::On
            } else {
                Power::Off
            }
        }
        (p, _) => p,
    }
}

// ------------------------------------------------------------------ a row that opens one item at a time

/// Which item of a row has the slider, and the motion while another takes its place: the one that was pressed grows from a round
/// button to the row's width while the one that was open shrinks to a button, on the spring a detail opens with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Swap {
    from: usize,
    to: usize,
    motion: Unfold,
}

impl Swap {
    /// At rest, with item `i` open.
    pub const fn at(i: usize) -> Swap {
        Swap { from: i, to: i, motion: Unfold::open() }
    }

    /// The item that is open, or opening.
    pub fn open(&self) -> usize {
        self.to
    }

    /// Opens item `to` in the place of the open one. The same item again changes nothing.
    pub fn go(&mut self, to: usize, now_ms: u64, animate: bool) {
        if to == self.to {
            return;
        }
        (self.from, self.to) = (self.to, to);
        self.motion = Unfold::folded();
        self.motion.go(true, now_ms, animate);
    }

    /// How far item `i` is opened out: 1 for the open one, 0 for the others, in between (and a little past, as a spring goes) for
    /// the two that are changing places. The two shares always add up to 1.
    pub fn share(&self, i: usize, now_ms: u64) -> f32 {
        let t = self.motion.value(now_ms);
        if i == self.to {
            t
        } else if i == self.from {
            1.0 - t
        } else {
            0.0
        }
    }

    pub fn settled(&self, now_ms: u64) -> bool {
        self.motion.settled(now_ms)
    }
}

/// The width of an item whose share is `share`: a round button when 0, `open` when 1.
pub fn swap_width(share: f32, open: f32) -> f32 {
    (HEAD + (open - HEAD) * share).max(0.0)
}

/// The rows of the displays' card: the slider for all of them, one for each of `screens` displays, and the way to Windows' page.
pub fn screen_rows(screens: usize) -> usize {
    screens + 2
}

/// The rows of the mixer's detail, for output devices with `apps[i]` programs playing on device `i`: each device is a section, as in
/// EarTrumpet's flyout (its name, its own slider, then a row for each of its programs); no device at all is one line that says so.
/// The way to Windows' own page is the last row.
pub fn mixer_rows(apps: &[usize]) -> usize {
    let sections: usize = apps.iter().map(|a| MIXER_DEVICE_ROWS + a).sum();
    sections.max(1) + 1
}

/// The rows a device's section has before its programs': its name, and its own slider.
pub const MIXER_DEVICE_ROWS: usize = 2;

/// What the mixer's slider `slot` is (the sliders counted from the top, each device's own before its programs'), for devices with
/// `apps[i]` programs each: the device, and the program on it (`None`: the device's own slider). `None` past the last one.
pub fn mixer_slot(apps: &[usize], slot: usize) -> Option<(usize, Option<usize>)> {
    let mut at = slot;
    for (d, &n) in apps.iter().enumerate() {
        if at == 0 {
            return Some((d, None));
        }
        if at <= n {
            return Some((d, Some(at - 1)));
        }
        at -= n + 1;
    }
    None
}

/// A slider of the mixer was set to `level`: it is kept beside the levels of the other sliders set since the list was last read
/// (the list is read only every few seconds: with one place for all of them, moving the next slider drew the one before at its old
/// level again until then).
pub fn mixer_set<K: PartialEq>(set: &mut Vec<(K, f32)>, key: K, level: f32) {
    set.retain(|(k, _)| *k != key);
    set.push((key, level));
}

/// The width the open item of a row of `items` has, when the row is `room` wide: what the others, as round buttons, leave it.
pub fn open_width(items: usize, room: f32) -> f32 {
    (room - items.saturating_sub(1) as f32 * (HEAD + ROW_GAP)).max(0.0)
}

pub fn card_inner_width(panel_width: f32) -> f32 {
    (panel_width - 2.0 * PAD - CARD_HORIZONTAL_PADDING).max(0.0)
}

pub fn open_slider(open: f32, room: f32) -> f32 {
    let max_width = SLIDER_W + (room - CARD_INNER).max(0.0);
    (open - HEAD - ROW_GAP).clamp(0.0, max_width)
}

/// The size of the round buttons of the bottom row and the gap between two of them, for `count` buttons in a row `room` wide: the
/// full size while they fit, smaller and closer when the user shows more than fit.
pub fn bottom_buttons(count: usize, room: f32) -> (f32, f32) {
    let room = room.max(0.0);
    let fits = |size: f32, gap: f32| count as f32 * size + count.saturating_sub(1) as f32 * gap <= room;
    if fits(BOTTOM_H, 6.0) {
        return (BOTTOM_H, 6.0);
    }
    let compact_gap = if room >= count as f32 * 16.0 + count.saturating_sub(1) as f32 * 4.0 {
        4.0
    } else {
        0.0
    };
    (
        ((room - count.saturating_sub(1) as f32 * compact_gap) / count.max(1) as f32).floor().clamp(0.0, BOTTOM_H),
        compact_gap,
    )
}

// ------------------------------------------------------------------ the quick buttons, and what can be hidden

/// One of the quick buttons of the bottom row. Most switch something themselves: Windows' dark mode, keeping the PC awake, the power
/// mode, night light, "Do not disturb", airplane mode and the mobile hotspot (the last three asked of Windows the way its own quick
/// settings ask: `rf_win::sysstatus::{nightlight, airplane, hotspot}`, `rf_win::toasts::mute`). "Project" opens Windows' own panel,
/// and "Cast" Windows' page, as Windows has no switch a program may press for them. A switch Windows does not answer for on this PC
/// (no night light record, no radio manager, a connection that cannot be shared) opens its page instead. A right click on a button
/// opens its page (Windows' own quick settings do the same).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quick {
    Dark,
    Awake,
    Power,
    NightLight,
    Focus,
    Airplane,
    Hotspot,
    Project,
    Cast,
}

/// What the switching buttons are at now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct QuickState {
    pub dark: bool,
    pub awake: bool,
    /// `None`: Windows tells no power mode here, and there is no such button.
    pub power: Option<PowerMode>,
    /// Windows' energy saver (battery saver before it) is on. It holds the power mode at best power efficiency: a mode asked for
    /// then is taken and at once undone, and Windows' own Settings do not let the mode be changed while it is on.
    pub saver: bool,
    /// Night light, airplane mode, the mobile hotspot: `None` where Windows does not answer for it here (the button opens its page).
    pub night: Option<bool>,
    pub airplane: Option<bool>,
    pub hotspot: Option<bool>,
    /// The devices connected to the hotspot now (its tile says how many).
    pub hotspot_clients: u32,
    /// "Do not disturb" is on.
    pub focus: bool,
}

impl Quick {
    pub const ALL: [Quick; 9] = [Quick::Dark, Quick::Awake, Quick::Power, Quick::NightLight, Quick::Focus, Quick::Airplane, Quick::Hotspot, Quick::Project, Quick::Cast];

    /// Its name in the settings' list of what is hidden.
    pub fn key(self) -> &'static str {
        match self {
            Quick::Dark => "quick.dark",
            Quick::Awake => "quick.awake",
            Quick::Power => "quick.power",
            Quick::NightLight => "quick.nightlight",
            Quick::Focus => "quick.focus",
            Quick::Airplane => "quick.airplane",
            Quick::Hotspot => "quick.hotspot",
            Quick::Project => "quick.project",
            Quick::Cast => "quick.cast",
        }
    }

    pub fn name(self, w: Words) -> &'static str {
        (w.tr)(match self {
            Quick::Dark => "Koyu tema",
            Quick::Awake => "Uyanık tut",
            Quick::Power => "Güç modu",
            Quick::NightLight => "Gece ışığı",
            Quick::Focus => "Rahatsız etmeyin",
            Quick::Airplane => "Uçak modu",
            Quick::Hotspot => "Mobil etkin nokta",
            Quick::Project => "Yansıt",
            Quick::Cast => "Yayınla",
        })
    }

    /// The page of Windows where the thing is set: what a right click opens, and a press where the button cannot switch it here
    /// ([`Quick::page_at`]). `None` for dark mode and keeping the PC awake, which have none worth going to, and for "project",
    /// which is a panel of Windows started as a program.
    pub fn page(self) -> Option<&'static str> {
        match self {
            Quick::NightLight => Some("ms-settings:nightlight"),
            Quick::Focus => Some("ms-settings:notifications"),
            Quick::Airplane => Some("ms-settings:network-airplanemode"),
            Quick::Hotspot => Some("ms-settings:network-mobilehotspot"),
            Quick::Power => Some("ms-settings:powersleep"),
            Quick::Cast => Some("ms-settings-connectabledevices:devicediscovery"),
            Quick::Dark | Quick::Awake | Quick::Project => None,
        }
    }

    /// The page a press opens now, `None` where the press switches the thing itself: "Cast" always opens its page; night light,
    /// airplane mode and the hotspot open theirs only where Windows does not answer for them here; and the power mode, while
    /// energy saver holds it, opens Windows' page of energy saver, where it is turned off. (Before, the press asked for the next
    /// mode, Windows put efficiency back, and the button seemed to do nothing.)
    pub fn page_at(self, s: &QuickState) -> Option<&'static str> {
        match self {
            Quick::Power if s.saver => Some("ms-settings:batterysaver"),
            Quick::NightLight if s.night.is_none() => self.page(),
            Quick::Airplane if s.airplane.is_none() => self.page(),
            Quick::Hotspot if s.hotspot.is_none() => self.page(),
            Quick::Cast => self.page(),
            _ => None,
        }
    }

    pub fn icon(self, s: &QuickState) -> L {
        match self {
            Quick::Dark => L::Moon,
            Quick::Awake => L::Coffee,
            Quick::Power => match s.power {
                _ if s.saver => L::Leaf,
                Some(PowerMode::Efficiency) => L::Leaf,
                Some(PowerMode::Performance) => L::Zap,
                _ => L::Gauge,
            },
            Quick::NightLight => L::Sunset,
            Quick::Focus => L::BellOff,
            Quick::Airplane => L::Plane,
            Quick::Hotspot => L::RadioTower,
            Quick::Project => L::Projector,
            Quick::Cast => L::Cast,
        }
    }

    /// Lit: the thing is on (a power mode that is not the balanced one counts as on).
    pub fn lit(self, s: &QuickState) -> bool {
        match self {
            Quick::Dark => s.dark,
            Quick::Awake => s.awake,
            Quick::Power => s.saver || s.power.is_some_and(|m| m != PowerMode::Balanced),
            Quick::NightLight => s.night == Some(true),
            Quick::Focus => s.focus,
            Quick::Airplane => s.airplane == Some(true),
            Quick::Hotspot => s.hotspot == Some(true),
            Quick::Project | Quick::Cast => false,
        }
    }

    /// The state a press asks for, for the buttons that switch something Windows keeps (night light, "Do not disturb", airplane
    /// mode, the hotspot): the other side of what it is at. `None` for the others, and where the press opens a page instead.
    pub fn flips_to(self, s: &QuickState) -> Option<bool> {
        if self.page_at(s).is_some() {
            return None;
        }
        match self {
            Quick::NightLight => s.night.map(|on| !on),
            Quick::Focus => Some(!s.focus),
            Quick::Airplane => s.airplane.map(|on| !on),
            Quick::Hotspot => s.hotspot.map(|on| !on),
            _ => None,
        }
    }

    /// `s` with this button's thing at `on` (what a press shows at once, before Windows is read again).
    pub fn with(self, s: QuickState, on: bool) -> QuickState {
        match self {
            Quick::NightLight => QuickState { night: Some(on), ..s },
            Quick::Focus => QuickState { focus: on, ..s },
            Quick::Airplane => QuickState { airplane: Some(on), ..s },
            Quick::Hotspot => QuickState { hotspot: Some(on), ..s },
            _ => s,
        }
    }

    /// What the button says under the pointer: its name, and for the power mode which one it is at.
    pub fn tip(self, s: &QuickState, w: Words) -> &'static str {
        match (self, s.power) {
            (Quick::Power, _) if s.saver => (w.tr)("Güç modu: enerji tasarrufu açık"),
            (Quick::Power, Some(PowerMode::Efficiency)) => (w.tr)("Güç modu: en iyi verimlilik"),
            (Quick::Power, Some(PowerMode::Performance)) => (w.tr)("Güç modu: en iyi performans"),
            (Quick::Power, _) => (w.tr)("Güç modu: dengeli"),
            _ => self.name(w),
        }
    }
}

/// The parts of the panel that can be hidden (Settings > Dock), by their names in the settings' list. The quick buttons are hidden
/// one by one with [`Quick::key`], or all at once with "quick".
pub const PARTS: [&str; 10] = ["wifi", "bluetooth", "network", "battery", "quick", "inuse", "media", "sound", "mic", "brightness"];

pub fn part_name(key: &str, w: Words) -> &'static str {
    (w.tr)(match key {
        // (the two that are names, the same in every language)
        "wifi" => return "Wi-Fi",
        "bluetooth" => return "Bluetooth",
        "network" => "Ağ",
        "battery" => "Pil",
        "quick" => "Hızlı düğmeler",
        "inuse" => "Mikrofon ve kamera kullanımı",
        "media" => "Şimdi çalıyor",
        "sound" => "Ses",
        "mic" => "Mikrofon",
        _ => "Parlaklık",
    })
}

/// The quick buttons the bottom row shows: the ones that are not hidden, and the power mode's only where Windows tells one.
pub fn quick_buttons(hidden: &dyn Fn(&str) -> bool, s: &QuickState) -> Vec<Quick> {
    if hidden("quick") {
        return Vec::new();
    }
    Quick::ALL.into_iter().filter(|q| !hidden(q.key()) && (*q != Quick::Power || s.power.is_some())).collect()
}

/// The settings' list of what is hidden with `key` hidden or shown again: each name once, the parts first and then the buttons,
/// in their own order; a name this version does not know is kept at the end.
pub fn with_hidden(list: &[String], key: &str, hide: bool) -> Vec<String> {
    let order = |k: &str| PARTS.iter().position(|p| *p == k).or_else(|| Quick::ALL.iter().position(|q| q.key() == k).map(|i| PARTS.len() + i)).unwrap_or(usize::MAX);
    let mut out: Vec<String> = list.iter().filter(|k| k.as_str() != key).cloned().collect();
    if hide {
        out.push(key.to_string());
    }
    out.sort_by_key(|k| order(k));
    out.dedup();
    out
}

// ------------------------------------------------------------------ the user's arrangement (the panel's edit mode)

/// A part of the panel that is placed and sized in the panel's edit mode (the button with the sliders): the line about the
/// microphone and the camera, a tile, a card, a quick button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    InUse,
    Tile(Tile),
    Media,
    Sound,
    Brightness,
    Quick(Quick),
}

/// The cells of a row of the panel's grid: a tile is one to four of them wide.
pub const CELLS: u8 = 4;

/// How big an item is ([`Item::sizes`] says which it can be).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    /// A quick button as a round button in the bottom row (where the quick buttons stand until one is put in the grid).
    Small,
    /// This many of a row's four cells wide ([`CELLS`]): a tile, or a quick button put in the grid (one cell is its round button
    /// alone, two or more its name and state beside it). A card is always the whole row, `Cells(4)` at its usual height.
    Cells(u8),
    /// A tall card, with more in it.
    Tall,
}

impl Size {
    fn key(self) -> String {
        match self {
            Size::Small => "small".to_string(),
            Size::Cells(n) => format!("w{n}"),
            Size::Tall => "tall".to_string(),
        }
    }

    /// The size a saved name stands for, for that item: the names of [`Size::key`], and `normal` / `large`, which an arrangement
    /// saved before the grid had four cells used (half a row and the whole row; a usual and a tall card).
    fn of_key(item: Item, key: &str) -> Option<Size> {
        let card = matches!(item, Item::InUse | Item::Media | Item::Sound | Item::Brightness);
        match key {
            "small" => Some(Size::Small),
            "tall" | "large" if card => Some(Size::Tall),
            "large" => Some(Size::Cells(CELLS)),
            "normal" => Some(if card { Size::Cells(CELLS) } else { Size::Cells(2) }),
            _ => key.strip_prefix('w').and_then(|n| n.parse::<u8>().ok()).filter(|n| (1..=CELLS).contains(n)).map(Size::Cells),
        }
    }
}

const TILES: [Tile; 4] = [Tile::Wifi, Tile::Bluetooth, Tile::Network, Tile::Battery];

impl Item {
    /// Every item, in the panel's own order.
    pub fn all() -> Vec<Item> {
        let mut v = vec![Item::InUse];
        v.extend(TILES.map(Item::Tile));
        v.extend([Item::Media, Item::Sound, Item::Brightness]);
        v.extend(Quick::ALL.map(Item::Quick));
        v
    }

    /// Its name in the settings' lists (`dock_cc_hidden`, `dock_cc_layout`): one of [`PARTS`] or [`Quick::key`].
    pub fn key(self) -> &'static str {
        match self {
            Item::InUse => "inuse",
            Item::Tile(Tile::Wifi) => "wifi",
            Item::Tile(Tile::Bluetooth) => "bluetooth",
            Item::Tile(Tile::Network) => "network",
            Item::Tile(Tile::Battery) => "battery",
            Item::Media => "media",
            Item::Sound => "sound",
            Item::Brightness => "brightness",
            Item::Quick(q) => q.key(),
        }
    }

    pub fn of_key(key: &str) -> Option<Item> {
        Item::all().into_iter().find(|i| i.key() == key)
    }

    /// The sizes it can be, smallest first: a tile two to four cells wide (one cell has no room for its words), a quick button
    /// round in the bottom row or one to four cells in the grid, a card at its usual height or tall, the line one way only.
    pub fn sizes(self) -> &'static [Size] {
        match self {
            Item::InUse => &[Size::Cells(CELLS)],
            Item::Tile(_) => &[Size::Cells(2), Size::Cells(3), Size::Cells(4)],
            Item::Quick(_) => &[Size::Small, Size::Cells(1), Size::Cells(2), Size::Cells(3), Size::Cells(4)],
            Item::Media | Item::Sound | Item::Brightness => &[Size::Cells(CELLS), Size::Tall],
        }
    }

    pub fn default_size(self) -> Size {
        match self {
            Item::Quick(_) => Size::Small,
            Item::Tile(_) => Size::Cells(2),
            _ => Size::Cells(CELLS),
        }
    }

    /// The size a press on a round quick button in the edit mode goes to: the next of its sizes, and round again.
    pub fn next_size(self, now: Size) -> Size {
        let sizes = self.sizes();
        let at = sizes.iter().position(|s| *s == now).unwrap_or(0);
        sizes[(at + 1) % sizes.len()]
    }

    /// It stands in the grid's rows of tiles at this size.
    pub fn is_tile(self, size: Size) -> bool {
        match self {
            Item::Tile(_) => true,
            Item::Quick(_) => size != Size::Small,
            _ => false,
        }
    }

    pub fn name(self, w: Words) -> &'static str {
        match self {
            Item::Quick(q) => q.name(w),
            other => part_name(other.key(), w),
        }
    }
}

/// The cells of a row an item takes at a size (a card and the line: the whole row).
pub fn cells_of(size: Size) -> u8 {
    match size {
        Size::Cells(n) => n.clamp(1, CELLS),
        _ => CELLS,
    }
}

/// The user's arrangement, from `dock_cc_layout`: every item once, in the user's order, at its size. An entry is the item's key, or
/// the key and a size (`media:tall`, `wifi:w3`); an entry this version does not know, a second entry for an item, and a size the item
/// cannot be are passed over. An item the list does not name (all of them while nothing was arranged, a new one, or one saved before
/// it existed) stands where the panel's own order puts it: right after the item before it there. In that order the tiles are in the
/// machine's own order (`tiles`: a PC without Wi-Fi has the network first), and while nothing was arranged the last of an odd number
/// of them takes its row, as it always did.
pub fn arrangement(saved: &[String], tiles: &[Tile]) -> Vec<(Item, Size)> {
    let mut own = Item::all();
    let at: Vec<usize> = own.iter().enumerate().filter(|(_, i)| matches!(i, Item::Tile(_))).map(|(n, _)| n).collect();
    let machine = tiles.iter().copied().chain(TILES.into_iter().filter(|t| !tiles.contains(t)));
    for (n, t) in at.into_iter().zip(machine) {
        own[n] = Item::Tile(t);
    }
    let mut list: Vec<(Item, Size)> = Vec::new();
    for entry in saved {
        let (key, size) = entry.split_once(':').map_or((entry.as_str(), None), |(k, s)| (k, Some(s)));
        let Some(item) = Item::of_key(key) else { continue };
        if list.iter().any(|(i, _)| *i == item) {
            continue;
        }
        let size = size.and_then(|s| Size::of_key(item, s)).filter(|s| item.sizes().contains(s));
        list.push((item, size.unwrap_or(item.default_size())));
    }
    let fresh = list.is_empty();
    for (n, item) in own.iter().enumerate() {
        if list.iter().any(|(i, _)| i == item) {
            continue;
        }
        let at = own[..n].iter().rev().find_map(|prev| list.iter().position(|(i, _)| i == prev)).map_or(0, |p| p + 1);
        list.insert(at, (*item, item.default_size()));
    }
    if fresh && tiles.len() % 2 == 1
        && let Some(last) = tiles.last()
    {
        list = with_size(&list, Item::Tile(*last), Size::Cells(CELLS));
    }
    list
}

/// The list as `dock_cc_layout` keeps it: every item in its order, with its size where that is not its usual one.
pub fn saved_form(list: &[(Item, Size)]) -> Vec<String> {
    list.iter().map(|(i, s)| if *s == i.default_size() { i.key().to_string() } else { format!("{}:{}", i.key(), s.key()) }).collect()
}

/// The list with `item` moved to where `onto` is: after it when it came from above, before it when it came from below, which is
/// where the pointer that dragged one onto the other leaves it.
pub fn moved(list: &[(Item, Size)], item: Item, onto: Item) -> Vec<(Item, Size)> {
    let mut v = list.to_vec();
    let (Some(from), Some(to)) = (v.iter().position(|(i, _)| *i == item), v.iter().position(|(i, _)| *i == onto)) else { return v };
    if from != to {
        let e = v.remove(from);
        v.insert(to.min(v.len()), e);
    }
    v
}

/// The list with `item` at its next size ([`Item::next_size`]).
pub fn resized(list: &[(Item, Size)], item: Item) -> Vec<(Item, Size)> {
    list.iter().map(|(i, s)| if *i == item { (*i, i.next_size(*s)) } else { (*i, *s) }).collect()
}

/// The list with `item` at `size` (one it can be; another is left as it was).
pub fn with_size(list: &[(Item, Size)], item: Item, size: Size) -> Vec<(Item, Size)> {
    list.iter().map(|(i, s)| if *i == item && i.sizes().contains(&size) { (*i, size) } else { (*i, *s) }).collect()
}

/// An item dropped in the edit mode: dropped on another item it takes that one's place ([`moved`]); dropped on the bottom row (on
/// one of its round quick buttons, `onto`, or past the last one, `None`) a quick button goes there as a round button, and a quick
/// button dragged out of the bottom row onto an item of the grid becomes one cell of the grid there. A tile or a card dropped on the
/// bottom row stays where it was: it has no round form.
pub fn dropped(list: &[(Item, Size)], item: Item, onto: Option<Item>, on_bottom_row: bool) -> Vec<(Item, Size)> {
    let size_of = |l: &[(Item, Size)], i: Item| l.iter().find(|(x, _)| *x == i).map(|(_, s)| *s);
    if on_bottom_row {
        if !matches!(item, Item::Quick(_)) {
            return list.to_vec();
        }
        let placed = match onto {
            Some(target) => moved(list, item, target),
            None => {
                // past the last round button: right after the last of them in the list
                let mut v = list.to_vec();
                let Some(from) = v.iter().position(|(i, _)| *i == item) else { return v };
                let e = v.remove(from);
                let at = v.iter().rposition(|(i, s)| matches!(i, Item::Quick(_)) && *s == Size::Small).map_or(v.len(), |p| p + 1);
                v.insert(at, e);
                v
            }
        };
        return with_size(&placed, item, Size::Small);
    }
    let Some(target) = onto else { return list.to_vec() };
    let placed = moved(list, item, target);
    if matches!(item, Item::Quick(_)) && size_of(list, item) == Some(Size::Small) {
        with_size(&placed, item, Size::Cells(1))
    } else {
        placed
    }
}

/// How far up a card's grip is dragged for each size it grows by (logical px).
pub const CARD_STEP: f32 = 40.0;

/// The size an item's grip leaves it at, dragged by (`dx`, `dy`) logical px from where the drag began, from the size it had then
/// (`from`), in a panel whose rows are `row` px wide: the edit mode's resizing, which snaps to the grid as the pointer goes (the
/// panel is laid out again at each step, so the grid is seen to fill). A tile, or a quick button, is one cell wider for each cell's
/// width (a quarter of the row) it is dragged to the right and narrower to the left, down to one cell: a grip never makes a quick
/// button the round one of the bottom row (the user asked that a cell stay a cell; dragging the button onto the bottom row does that,
/// [`dropped`]). A card grows by one for each [`CARD_STEP`] its grip on its top edge is dragged up (the panel stands on the dock, so
/// a card's top is the edge that moves) and shrinks downwards. Never past its smallest or largest size in the grid.
pub fn resized_by(item: Item, from: Size, dx: f32, dy: f32, row: f32) -> Size {
    let sizes: Vec<Size> = item.sizes().iter().copied().filter(|s| *s != Size::Small).collect();
    let at = sizes.iter().position(|s| *s == from).unwrap_or(0) as i32;
    let steps = match item {
        Item::Tile(_) | Item::Quick(_) => (dx / (row / f32::from(CELLS)).max(1.0)).round(),
        _ => (-dy / CARD_STEP).round(),
    } as i32;
    sizes[(at + steps).clamp(0, sizes.len() as i32 - 1) as usize]
}

/// A row of the grid: its tiles, each with the cells it takes, at most [`CELLS`] in all (a row may end with empty cells).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row(pub Vec<(Item, u8)>);

/// What the view lays out, from the arrangement and what is there.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Plan {
    /// The sections top to bottom, without the bottom row (always there).
    pub sections: Vec<Section>,
    /// The rows of each run of tiles (`Section::Tiles(_, run)`).
    pub runs: Vec<Vec<Row>>,
    /// The quick buttons of the bottom row, in their order.
    pub bottom: Vec<Quick>,
}

impl Plan {
    /// The run that holds `item`, when it is a tile of one.
    pub fn run_of(&self, item: Item) -> Option<usize> {
        self.runs.iter().position(|rows| rows.iter().any(|r| r.0.iter().any(|(i, _)| *i == item)))
    }
}

/// The panel laid out from the arrangement: the items that are there (`there`), in the user's order and at their sizes. Tiles, and
/// quick buttons put in the grid, that follow each other fill rows of four cells, each as many as it is wide; one that does not fit
/// in what is left of a row starts the next. A card ends the run. A round quick button goes to the bottom row. A card is tall only
/// where its tall form has more to show here (`more`: the sound card with both the speaker and the microphone, the brightness card
/// with more than one display); `displays` is the number of the brightness card's displays. With nothing arranged this is the
/// panel's own order: the line, the tiles two to a row, media, sound, brightness.
pub fn plan(list: &[(Item, Size)], there: &dyn Fn(Item) -> bool, more: &dyn Fn(Item) -> bool, displays: usize) -> Plan {
    fn end_run(p: &mut Plan, run: &mut Vec<Row>, row: &mut Vec<(Item, u8)>) {
        if !row.is_empty() {
            run.push(Row(std::mem::take(row)));
        }
        if !run.is_empty() {
            p.sections.push(Section::Tiles(run.len(), p.runs.len()));
            p.runs.push(std::mem::take(run));
        }
    }
    let mut p = Plan::default();
    let (mut run, mut row): (Vec<Row>, Vec<(Item, u8)>) = (Vec::new(), Vec::new());
    for &(item, size) in list {
        if !there(item) {
            continue;
        }
        if let Item::Quick(q) = item
            && size == Size::Small
        {
            p.bottom.push(q);
            continue;
        }
        if item.is_tile(size) {
            let n = cells_of(size);
            let used: u8 = row.iter().map(|(_, c)| c).sum();
            if used + n > CELLS {
                run.push(Row(std::mem::take(&mut row)));
            }
            row.push((item, n));
            if row.iter().map(|(_, c)| c).sum::<u8>() == CELLS {
                run.push(Row(std::mem::take(&mut row)));
            }
            continue;
        }
        end_run(&mut p, &mut run, &mut row);
        let tall = size == Size::Tall && more(item);
        p.sections.push(match item {
            Item::InUse => Section::InUse,
            Item::Media => Section::Media(tall),
            Item::Sound => Section::Sound(tall),
            Item::Brightness => Section::Brightness(displays, tall),
            Item::Tile(_) | Item::Quick(_) => continue,
        });
    }
    end_run(&mut p, &mut run, &mut row);
    p.sections.truncate(MAX_SECTIONS);
    p
}

/// What a quick button made a tile says under its name: on or off, the power mode it is at, nothing for the two that open
/// something of Windows; the hotspot while on also how many devices are connected to it ("On · 2 connected").
pub fn quick_subtitle(q: Quick, s: &QuickState, w: Words) -> String {
    match q {
        Quick::Power => match s.power {
            _ if s.saver => (w.tr)("Enerji tasarrufu"),
            Some(PowerMode::Efficiency) => (w.tr)("En iyi verimlilik"),
            Some(PowerMode::Performance) => (w.tr)("En iyi performans"),
            _ => (w.tr)("Dengeli"),
        }
        .to_string(),
        Quick::Project | Quick::Cast => String::new(),
        Quick::Hotspot if q.lit(s) => format!("{} · {} {}", (w.tr)("Açık"), s.hotspot_clients, (w.tr)("bağlı")),
        _ => (w.tr)(if q.lit(s) { "Açık" } else { "Kapalı" }).to_string(),
    }
}

/// The line that says who is using the microphone or the camera: "Mikrofon: chrome, Discord · Kamera: Zoom".
pub fn in_use_text(u: &InUse, w: Words) -> String {
    let part = |label: &str, apps: &[String]| (!apps.is_empty()).then(|| format!("{label}: {}", apps.join(", ")));
    [part((w.tr)("Mikrofon"), &u.microphone), part((w.tr)("Kamera"), &u.camera)].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

// ------------------------------------------------------------------ words

/// The translator and the percent format of the language in use.
#[derive(Clone, Copy)]
pub struct Words {
    pub tr: fn(&'static str) -> &'static str,
    pub pct: fn(u8) -> String,
}

impl Words {
    /// The app's language.
    pub fn current() -> Words {
        Words { tr: crate::i18n::t, pct: |p| crate::i18n::pct(f32::from(p)) }
    }
}

/// What a tile says: a bold line, a quiet one under it, and whether its button is lit (the thing is on).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TileText {
    pub title: String,
    pub subtitle: String,
    pub active: bool,
}

/// How strong a Wi-Fi signal is, in a word (Windows' 0 to 5 bars).
pub fn signal_word(bars: u8, w: Words) -> &'static str {
    match bars {
        0..=1 => (w.tr)("Zayıf"),
        2..=3 => (w.tr)("Orta"),
        _ => (w.tr)("Güçlü"),
    }
}

/// What a connection that is there says of how far it reaches: connected, a sign-in wanted first (Windows' "Action needed"), or
/// no internet.
pub fn reach_word(reach: Reach, w: Words) -> &'static str {
    match reach {
        Reach::Internet => (w.tr)("Bağlı"),
        Reach::SignIn => (w.tr)("Eylem gerekiyor"),
        Reach::Local | Reach::None => (w.tr)("İnternet yok"),
    }
}

pub fn network_text(s: &NetworkSnapshot, w: Words) -> TileText {
    let tr = w.tr;
    let t = |title: String, subtitle: String, active: bool| TileText { title, subtitle, active };
    match &s.link {
        Link::Disconnected => t(tr("Ağ").into(), tr("Bağlı değil").into(), false),
        Link::Ethernet => t("Ethernet".into(), reach_word(s.reach, w).into(), true),
        Link::WiFi { name, bars } => {
            let title = if name.trim().is_empty() { "Wi-Fi".to_string() } else { name.clone() };
            let state = if s.reach == Reach::Internet { signal_word(*bars, w) } else { reach_word(s.reach, w) };
            t(title, format!("Wi-Fi · {state}"), true)
        }
        Link::Cellular => t(tr("Hücresel").into(), reach_word(s.reach, w).into(), true),
        Link::Other => t(tr("Ağ").into(), tr("Bağlı").into(), true),
    }
}

/// The network tile of a PC with a wired card (`rf_win::ethernet`): the card turned off, on and in use, or on with something else in
/// use (no cable, or Wi-Fi in front). Its button turns the card on and off; it is lit while the card is on.
pub fn wired_text(enabled: bool, net: Option<&NetworkSnapshot>, w: Words) -> TileText {
    let tr = w.tr;
    let t = |subtitle: &str, active: bool| TileText { title: "Ethernet".into(), subtitle: subtitle.into(), active };
    if !enabled {
        return t(tr("Kapalı"), false);
    }
    match net.map(|n| (&n.link, n.reach)) {
        Some((Link::Ethernet, reach)) => t(reach_word(reach, w), true),
        _ => t(tr("Bağlı değil"), true),
    }
}

/// The Wi-Fi tile: off, on with nothing connected, or the network it is on. The name comes from the list of networks, or, when
/// Windows does not give that list (location is off), from the connection in use.
pub fn wifi_text(s: &WifiSnapshot, net: Option<&NetworkSnapshot>, w: Words) -> TileText {
    let tr = w.tr;
    let name = s.connected().map(|n| n.ssid.clone()).or_else(|| match net.map(|n| &n.link) {
        Some(Link::WiFi { name, .. }) if !name.trim().is_empty() => Some(name.clone()),
        _ => None,
    });
    let subtitle = match s.power {
        Power::Disabled => tr("Kullanılamıyor").to_string(),
        Power::Off => tr("Kapalı").to_string(),
        Power::On => name.unwrap_or_else(|| tr("Bağlı değil").to_string()),
    };
    TileText { title: "Wi-Fi".into(), subtitle, active: s.power == Power::On }
}

/// The Wi-Fi version, short ("6E", "7"): the standard of the connection in use while there is one, else the highest the card
/// supports. (At first it was the
/// connection's alone, as Windows' network properties and the quick settings of phones show it, and on a PC on Ethernet the tile then
/// said nothing. macOS's detailed Wi-Fi menu also tells the card's supported modes while not connected.)
pub fn wifi_tag(s: &WifiSnapshot) -> Option<String> {
    match s.standard {
        Some(st) if s.power == Power::On => Some(st.short()),
        _ => s.card_generation.map(|g| g.to_string()),
    }
}

/// "Wi-Fi 6E", or "Wi-Fi" when no standard is known.
pub fn wifi_title(s: &WifiSnapshot) -> String {
    wifi_tag(s).map_or_else(|| "Wi-Fi".into(), |t| format!("Wi-Fi {t}"))
}

/// The Bluetooth adapter's version, when Windows tells it: "5.4".
pub fn bluetooth_tag(s: &BluetoothSnapshot) -> Option<String> {
    s.version.map(str::to_string)
}

/// What a connected device's row says, as Windows words it: which of its sound can be used now, if that is known (a mouse has none,
/// and says only that it is connected). The key of the text (`i18n::t`).
pub fn bt_connected_key(voice: bool, music: bool) -> &'static str {
    match (voice, music) {
        (true, true) => "Bağlı · ses, müzik",
        (true, false) => "Bağlı · ses",
        (false, true) => "Bağlı · müzik",
        (false, false) => "Bağlı",
    }
}

/// "Bluetooth 5.4", or "Bluetooth".
pub fn bluetooth_title(s: &BluetoothSnapshot) -> String {
    bluetooth_tag(s).map_or_else(|| "Bluetooth".into(), |t| format!("Bluetooth {t}"))
}

/// One row of the network tile's detail: a name, what it is, and for the modem the address of its own pages (a click opens them).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetRow {
    pub name: String,
    pub value: String,
    pub open: Option<String>,
}

/// Whose the connection's name servers are, in a line: "Modem (İSS)", "Cloudflare", "Cloudflare, Modem (İSS)", or the address of
/// one nobody here knows. The modem counts as the provider's: asked for a name, a modem asks the servers its provider gave it,
/// unless somebody changed that in the modem itself, which this cannot see.
pub fn dns_text(servers: &[String], gateway: Option<&str>, w: Words) -> String {
    let mut out: Vec<String> = Vec::new();
    for s in servers {
        let name = match dns_owner(s, gateway) {
            DnsOwner::Router => (w.tr)("Modem (İSS)").to_string(),
            DnsOwner::Known(name) => name.to_string(),
            DnsOwner::Local => (w.tr)("Yerel ağ").to_string(),
            DnsOwner::Other => s.clone(),
        };
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out.join(", ")
}

/// A link's speed as it is said: "100 Mb/sn", "1 Gb/sn", "2.5 Gb/sn".
pub fn speed_text(mbps: u64, w: Words) -> String {
    if mbps >= 1000 {
        let gb = mbps as f64 / 1000.0;
        let number = if (gb - gb.round()).abs() < 0.05 { format!("{}", gb.round() as u64) } else { format!("{gb:.1}") };
        format!("{number} {}", (w.tr)("Gb/sn"))
    } else {
        format!("{mbps} {}", (w.tr)("Mb/sn"))
    }
}

/// The rows of the network tile's detail: the state, the machine's address, the modem (with the address of its own pages when it
/// has an IPv4 address: a click opens them), whose the name servers are, the link's speed. A thing Windows does not tell has no row.
pub fn network_rows(s: &NetworkSnapshot, w: Words) -> Vec<NetRow> {
    let tr = w.tr;
    let row = |name: &'static str, value: String, open: Option<String>| NetRow { name: tr(name).to_string(), value, open };
    let state = match (&s.link, s.reach) {
        (Link::Disconnected, _) => tr("Bağlı değil"),
        (_, reach) => reach_word(reach, w),
    };
    // (a network that wants a sign-in: its state is the way to the sign-in page, as Windows' "Open browser" is)
    let sign_in = (s.link != Link::Disconnected && s.reach == Reach::SignIn).then(|| SIGN_IN_PAGE.to_string());
    let mut rows = vec![row("Durum", state.to_string(), sign_in)];
    if let Some(a) = s.address.as_ref().filter(|a| !a.trim().is_empty()) {
        rows.push(row("IP adresi", a.clone(), None));
    }
    if let Some(g) = s.gateway.as_ref().filter(|g| !g.trim().is_empty()) {
        match router_page(g) {
            Some(page) => rows.push(row("Modem arayüzü", g.clone(), Some(page))),
            None => rows.push(row("Ağ geçidi", g.clone(), None)),
        }
    }
    if !s.dns.is_empty() {
        rows.push(row("DNS", dns_text(&s.dns, s.gateway.as_deref(), w), None));
    }
    if let Some(speed) = s.speed_mbps {
        rows.push(row("Hız", speed_text(speed, w), None));
    }
    rows
}

pub fn bluetooth_text(s: &BluetoothSnapshot, w: Words) -> TileText {
    let tr = w.tr;
    let subtitle = match s.power {
        Power::Disabled => tr("Kullanılamıyor").to_string(),
        Power::Off => tr("Kapalı").to_string(),
        Power::On => match s.connected.as_slice() {
            [] => tr("Açık").to_string(),
            [one] => one.clone(),
            [first, rest @ ..] => format!("{first} +{}", rest.len()),
        },
    };
    TileText { title: "Bluetooth".into(), subtitle, active: s.power == Power::On }
}

pub fn battery_text(s: &BatterySnapshot, w: Words) -> TileText {
    let tr = w.tr;
    let level = s.percent.map(|p| (w.pct)(p));
    let state = if s.saver {
        Some(tr("Pil tasarrufu"))
    } else if s.charging {
        Some(tr("Şarj oluyor"))
    } else if s.on_ac {
        Some(tr("Prize takılı"))
    } else {
        None
    };
    let subtitle = match (level, state) {
        (Some(l), Some(st)) => format!("{l} · {st}"),
        (Some(l), None) => l,
        (None, Some(st)) => st.to_string(),
        (None, None) => String::new(),
    };
    TileText { title: tr("Pil").into(), subtitle, active: s.charging || s.on_ac }
}

/// The line under the sound slider: the default output device's name.
pub fn sound_device_text(s: &AudioSnapshot, w: Words) -> String {
    if s.device.trim().is_empty() { (w.tr)("Ses aygıtı").to_string() } else { s.device.clone() }
}

/// How long the media card stays when its session goes away. Chrome ends its session at every change of track on some sites and
/// starts the next one a moment later (one to four seconds in a video on Discord, 2026-12-26): the card went and came back, and the
/// whole panel shrank and grew with it.
pub const MEDIA_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Whether the media card is left as it is for [`MEDIA_WAIT`] now that `new` came in: only when it showed a session (`had`) and there
/// is none left. A machine with no media service has nothing to wait for.
pub fn waits_for_media(had: bool, new: &rf_win::sysstatus::media::MediaSnapshot) -> bool {
    had && new.available && new.session.is_none()
}

/// The three lines of the media card: the program, the title, the artist. A session without a title shows the program's name
/// there and nothing under it.
pub fn media_lines(s: &MediaSession, w: Words) -> (String, String, String) {
    let app = if s.app.is_empty() { (w.tr)("Şimdi çalıyor").to_string() } else { s.app.clone() };
    if s.title.trim().is_empty() { (app.clone(), app, String::new()) } else { (app, s.title.clone(), s.artist.clone()) }
}

/// The first line of the media card: the program, and which of the programs that play it is when there are more ("Chrome · 1/2";
/// a click on it turns the card to the next one).
pub fn media_source_line(app: &str, source: usize, sources: usize) -> String {
    if sources > 1 { format!("{app} · {}/{sources}", source.min(sources - 1) + 1) } else { app.to_string() }
}

/// Where the track is, as a player writes it: "1:05 / 3:20".
pub fn media_time(t: &Timeline, playing: bool, now: std::time::Instant) -> String {
    format!("{} / {}", rf_win::sysstatus::media::clock(t.position_at(now, playing)), rf_win::sysstatus::media::clock(t.duration_ms))
}

// ------------------------------------------------------------------ symbols

pub fn network_icon(g: NetworkGlyph) -> L {
    match g {
        NetworkGlyph::Off => L::WifiOff,
        NetworkGlyph::Ethernet => L::EthernetPort,
        NetworkGlyph::WiFi(0) => L::WifiZero,
        NetworkGlyph::WiFi(1) => L::WifiLow,
        NetworkGlyph::WiFi(2) => L::WifiHigh,
        NetworkGlyph::WiFi(_) => L::Wifi,
        NetworkGlyph::Other => L::Network,
        NetworkGlyph::NoInternet => L::GlobeOff,
    }
}

/// The symbol of a Wi-Fi signal of that many of Windows' bars (0 to 5).
pub fn signal_icon(bars: u8) -> L {
    network_icon(NetworkGlyph::WiFi(wifi_steps(bars)))
}

/// The Wi-Fi tile's symbol: off, on, or the strength of the network it is on.
pub fn wifi_icon(s: &WifiSnapshot) -> L {
    if s.power != Power::On {
        return L::WifiOff;
    }
    s.connected().map_or(L::Wifi, |n| signal_icon(n.bars))
}

pub fn volume_icon(g: VolumeGlyph) -> L {
    match g {
        VolumeGlyph::Unavailable => L::VolumeOff,
        VolumeGlyph::Muted => L::VolumeX,
        VolumeGlyph::Silent => L::Volume,
        VolumeGlyph::Low => L::Volume1,
        VolumeGlyph::High => L::Volume2,
    }
}

pub fn bluetooth_icon(s: &BluetoothSnapshot) -> L {
    match s.power {
        Power::On if !s.connected.is_empty() => L::BluetoothConnected,
        Power::On => L::Bluetooth,
        Power::Off | Power::Disabled => L::BluetoothOff,
    }
}

pub fn battery_icon(s: &BatterySnapshot) -> L {
    if s.charging {
        return L::BatteryCharging;
    }
    // plugged in, and Windows says it is not filling: full, or held at a charge limit (issue 6490: the same picture as on battery, so
    // nothing changed when the charger went in)
    if s.on_ac {
        return L::BatteryPlugged;
    }
    match s.percent {
        None => L::Battery,
        Some(0..=10) => L::BatteryWarning,
        Some(11..=35) => L::BatteryLow,
        Some(36..=70) => L::BatteryMedium,
        Some(_) => L::BatteryFull,
    }
}

/// What colour the battery button takes with "show the battery level" on: none while it has enough, green while it charges, orange
/// and then red as it runs low on the battery (plugged in it is never low: it is filling or full).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatteryTone {
    Plain,
    Charging,
    Low,
    Critical,
}

/// The battery button with `dock_battery_block` on, drawn as Samsung's One UI 7 draws its status bar battery: a rounded block whose
/// background fills from the left as far as the level, with the number in it and before the number a small picture of the state.
#[derive(Debug, Clone, PartialEq)]
pub struct BatteryBlock {
    /// How far the background is filled, 0..=1.
    pub fill: f32,
    /// The number in it ("85"), without the percent sign as on the phone; empty when Windows does not know the level.
    pub number: String,
    /// A bolt while it charges, a plug while it is plugged in and not filling, an exclamation mark (`L::TriangleAlert`, drawn as a bare "!") when it is all but empty, a leaf with
    /// battery saver.
    pub glyph: Option<L>,
    /// The fill's colour: the text's, green while it charges, orange and red as it runs low.
    pub tone: BatteryTone,
}

pub fn battery_block(s: &BatterySnapshot) -> BatteryBlock {
    let tone = battery_tone(s);
    BatteryBlock {
        fill: s.percent.map_or(0.0, |p| f32::from(p.min(100)) / 100.0),
        number: s.percent.map(|p| p.to_string()).unwrap_or_default(),
        // (the block shows no symbol, so the bolt is its picture too; and with the red fill only a sliver wide, the "!" is what
        // says the battery is all but empty, as the plain symbol's warning battery does. It wins over battery saver's leaf, which
        // Windows turns on by itself at 20 % and so would always be there by then.)
        glyph: if s.charging {
            Some(L::Zap)
        } else if s.on_ac {
            Some(L::Plug)
        } else if tone == BatteryTone::Critical {
            Some(L::TriangleAlert)
        } else {
            s.saver.then_some(L::Leaf)
        },
        tone,
    }
}

/// The outline of the battery block's fill: the block's rounded rectangle (`w` by `h`, corners `r`) cut off at `fill_w` from its
/// left. A plain bar rounded on its left only follows the block's corners while it is at least a corner wide; at a few percent it
/// is narrower than the corner, and its square ends stuck out over the block's rounded edge. Points clockwise from the top left
/// corner's curve, in the block's own coordinates; empty when nothing is filled.
pub fn battery_fill_outline(w: f32, h: f32, r: f32, fill_w: f32) -> Vec<(f32, f32)> {
    if fill_w <= 0.0 || w <= 0.0 || h <= 0.0 {
        return Vec::new();
    }
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    // the rounded rectangle, each corner a quarter circle of a few straight pieces (at 5 px no one sees the facets)
    const STEPS: usize = 6;
    let corners = [(w - r, r, -90.0f32), (w - r, h - r, 0.0), (r, h - r, 90.0), (r, r, 180.0)];
    let mut shape = Vec::with_capacity(4 * (STEPS + 1));
    for (cx, cy, start) in corners {
        for i in 0..=STEPS {
            let a = (start + 90.0 * i as f32 / STEPS as f32).to_radians();
            shape.push((cx + r * a.cos(), cy + r * a.sin()));
        }
    }
    if fill_w >= w {
        return shape;
    }
    // keep what lies left of `fill_w` (the shape is convex, so one cut along a single line is the whole clip)
    let mut out = Vec::with_capacity(shape.len() + 2);
    for i in 0..shape.len() {
        let (a, b) = (shape[i], shape[(i + 1) % shape.len()]);
        let (a_in, b_in) = (a.0 <= fill_w, b.0 <= fill_w);
        if a_in {
            out.push(a);
        }
        if a_in != b_in {
            let t = (fill_w - a.0) / (b.0 - a.0);
            out.push((fill_w, a.1 + t * (b.1 - a.1)));
        }
    }
    out
}

/// The battery's tone, from its last reading. 25 % and 15 % are where the orange and the red start.
pub fn battery_tone(s: &BatterySnapshot) -> BatteryTone {
    if s.charging {
        return BatteryTone::Charging;
    }
    match s.percent {
        Some(p) if !s.on_ac && p <= 15 => BatteryTone::Critical,
        Some(p) if !s.on_ac && p <= 25 => BatteryTone::Low,
        _ => BatteryTone::Plain,
    }
}

// ------------------------------------------------------------------ the slider

/// What a click on the speaker asks for. `pending` is what the previous click asked for and how many ms ago: until the audio thread
/// has answered with a new snapshot the snapshot is out of date, and flipping it would make a quick double click ask for the same
/// thing twice (the second click lost). After `MUTE_PENDING_MS` the snapshot is the truth again.
pub fn mute_target(snapshot_muted: bool, pending: Option<(bool, u64)>) -> bool {
    match pending {
        Some((asked, age_ms)) if age_ms < MUTE_PENDING_MS => !asked,
        _ => !snapshot_muted,
    }
}

/// How many equal parts a volume slider has (the same as the write rounds to: `audio::slider_to_volume`).
pub fn slider_parts(steps: u32) -> u32 {
    if steps >= 2 { (steps - 1).min(100) } else { 100 }
}

/// The slider's share after a key, or `None` when the key is not the slider's: the arrows move one part, Shift and the page keys ten,
/// Home and End go to the ends.
pub fn slider_key(frac: f32, key: &str, shift: bool, parts: u32) -> Option<f32> {
    let one = 1.0 / parts.max(1) as f32;
    let ten = (one * 10.0).min(1.0);
    let next = match key {
        "right" | "up" => frac + if shift { ten } else { one },
        "left" | "down" => frac - if shift { ten } else { one },
        "pageup" => frac + ten,
        "pagedown" => frac - ten,
        "home" => 0.0,
        "end" => 1.0,
        _ => return None,
    };
    Some(next.clamp(0.0, 1.0))
}

/// The slider's share (0.0 to 1.0) for a pointer at `x`: the slider's box starts at `left` and is `width` wide; the thumb's centre
/// travels from half a resting thumb inside the left edge to half inside the right one (`liquid::slider_layout` is the inverse), and
/// a thumb that grows while it is held keeps its centre, so the mapping does not move under the pointer.
pub fn slider_fraction_at(x: f32, left: f32, width: f32) -> f32 {
    let thumb = crate::liquid::SL_REST_W;
    let run = (width - thumb).max(1.0);
    ((x - left - thumb / 2.0) / run).clamp(0.0, 1.0)
}

/// What a keyboard or wheel step on the volume slider should do about the preview chime, given how many ms ago the last one played:
/// `None` means play right away; `Some(wait_ms)` means wait `wait_ms` before playing a single trailing chime so rapid steps do not
/// stutter over each other and the final volume is still heard.
pub fn volume_chime_delay(since_last_ms: Option<u64>) -> Option<u64> {
    match since_last_ms {
        Some(elapsed) if elapsed < VOLUME_CHIME_COOLDOWN_MS => Some(VOLUME_CHIME_COOLDOWN_MS - elapsed),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_win::sysstatus::network::Reach;

    fn tr_tr(s: &'static str) -> &'static str {
        s
    }

    fn tr_en(s: &'static str) -> &'static str {
        crate::i18n_en::EN.iter().find(|(k, _)| *k == s).map(|(_, v)| *v).unwrap_or_else(|| panic!("no English pair for {s:?}"))
    }

    const TR: Words = Words { tr: tr_tr, pct: |p| format!("%{p}") };
    const EN: Words = Words { tr: tr_en, pct: |p| format!("{p}%") };

    fn net(link: Link, reach: Reach) -> NetworkSnapshot {
        NetworkSnapshot { available: true, link, reach, ..Default::default() }
    }

    fn bt(power: Power, connected: &[&str]) -> BluetoothSnapshot {
        let connected: Vec<String> = connected.iter().map(|s| s.to_string()).collect();
        BluetoothSnapshot { available: true, power, devices: rf_win::sysstatus::bluetooth::devices_of(Vec::new(), &connected), connected, version: None }
    }

    fn bat(percent: Option<u8>, charging: bool, on_ac: bool, saver: bool) -> BatterySnapshot {
        BatterySnapshot { present: true, percent, charging, on_ac, saver, minutes_left: None }
    }

    fn wifi(power: Power, nets: &[(&str, u8, bool)]) -> WifiSnapshot {
        let networks = nets.iter().map(|(ssid, bars, connected)| rf_win::sysstatus::wifi::Network { ssid: ssid.to_string(), bars: *bars, secured: true, profile: None, connected: *connected, auth: rf_win::sysstatus::wifi::Auth::Wpa2 }).collect();
        WifiSnapshot { available: true, power, networks, listing: Listing::Ok, standard: None, card_generation: None }
    }

    /// The tiles name the Wi-Fi standard of the connection in use and the Bluetooth adapter's version.
    #[test]
    fn the_titles_name_the_wifi_standard_in_use_and_the_bluetooth_version() {
        use rf_win::sysstatus::wifi::Standard;
        let mut w = wifi(Power::On, &[("Ev", 5, true)]);
        assert_eq!((wifi_tag(&w), wifi_title(&w)), (None, "Wi-Fi".into()), "the standard not known: the plain name");
        w.standard = Some(Standard { generation: 6, six_ghz: true });
        assert_eq!((wifi_tag(&w), wifi_title(&w)), (Some("6E".into()), "Wi-Fi 6E".into()));
        assert_eq!(wifi_text(&w, None, TR).title, "Wi-Fi", "the tile's name stays short: the tag stands beside it");
        w.power = Power::Off;
        assert_eq!(wifi_tag(&w), None, "off: no standard, whatever was last read");
        w.card_generation = Some(7);
        assert_eq!((wifi_tag(&w), wifi_title(&w)), (Some("7".into()), "Wi-Fi 7".into()), "off or not connected: the card's best");
        w.power = Power::On;
        assert_eq!(wifi_tag(&w), Some("6E".into()), "connected: the connection's, not the card's");
        let mut b = bt(Power::On, &[]);
        assert_eq!((bluetooth_tag(&b), bluetooth_title(&b)), (None, "Bluetooth".into()));
        b.version = Some("5.4");
        assert_eq!((bluetooth_tag(&b), bluetooth_title(&b)), (Some("5.4".into()), "Bluetooth 5.4".into()));
        b.power = Power::Off;
        assert_eq!(bluetooth_tag(&b), Some("5.4".into()), "the adapter's version, whether it is on or not");
    }

    #[test]
    fn a_desktop_with_a_network_and_a_bluetooth_radio_gets_two_tiles_and_a_laptop_three() {
        let n = net(Link::Ethernet, Reach::Internet);
        let b = bt(Power::Off, &[]);
        let none = BatterySnapshot::default();
        assert_eq!(tiles(Some(&n), None, Some(&b), Some(&none)), vec![Tile::Network, Tile::Bluetooth], "no battery: no battery tile");
        assert_eq!(tiles(Some(&n), None, Some(&b), Some(&bat(Some(50), false, false, false))), vec![Tile::Network, Tile::Bluetooth, Tile::Battery]);
        // no Bluetooth radio on this machine: no tile, not a dead one
        assert_eq!(tiles(Some(&n), None, Some(&BluetoothSnapshot::default()), None), vec![Tile::Network]);
        // a source that has not answered yet gives nothing; no network source gives no network tile
        assert_eq!(tiles(Some(&n), None, None, None), vec![Tile::Network]);
        assert_eq!(tiles(Some(&NetworkSnapshot::default()), None, Some(&b), None), vec![Tile::Bluetooth]);
        assert!(tiles(None, None, None, None).is_empty());
        // a machine without a Wi-Fi radio is as before, whatever the Wi-Fi source says about there being none
        assert_eq!(tiles(Some(&n), Some(&WifiSnapshot::default()), Some(&b), None), vec![Tile::Network, Tile::Bluetooth]);
    }

    #[test]
    fn a_machine_with_a_wifi_radio_has_a_wifi_tile_and_the_cable_keeps_its_own() {
        let b = bt(Power::On, &[]);
        let off = wifi(Power::Off, &[]);
        // on a cable with Wi-Fi off (a desktop PC): the two radios, then the cable
        assert_eq!(tiles(Some(&net(Link::Ethernet, Reach::Internet)), Some(&off), Some(&b), None), vec![Tile::Wifi, Tile::Bluetooth, Tile::Network]);
        // on Wi-Fi, or on nothing: the network tile would repeat the Wi-Fi tile or say nothing, and is left out
        let on = wifi(Power::On, &[("Ev", 4, true)]);
        assert_eq!(tiles(Some(&net(Link::WiFi { name: "Ev".into(), bars: 4 }, Reach::Internet)), Some(&on), Some(&b), None), vec![Tile::Wifi, Tile::Bluetooth]);
        assert_eq!(tiles(Some(&net(Link::Disconnected, Reach::None)), Some(&on), Some(&b), None), vec![Tile::Wifi, Tile::Bluetooth]);
        // a laptop on Wi-Fi: Wi-Fi, Bluetooth, the battery; no Bluetooth radio: Wi-Fi and the cable
        assert_eq!(tiles(Some(&net(Link::Disconnected, Reach::None)), Some(&on), Some(&b), Some(&bat(Some(50), false, false, false))), vec![Tile::Wifi, Tile::Bluetooth, Tile::Battery]);
        assert_eq!(tiles(Some(&net(Link::Ethernet, Reach::Internet)), Some(&off), None, None), vec![Tile::Wifi, Tile::Network]);
        assert_eq!(tiles(Some(&net(Link::Other, Reach::Internet)), Some(&off), None, None), vec![Tile::Wifi, Tile::Network], "a VPN adapter is a connection of its own too");
        // which detail a tile opens
        assert_eq!([Tile::Wifi, Tile::Bluetooth, Tile::Network, Tile::Battery].map(detail_of), [Some(Detail::Wifi), Some(Detail::Bluetooth), Some(Detail::Network), None]);
    }

    #[test]
    fn the_sections_follow_what_exists_and_the_bottom_row_is_always_there() {
        assert_eq!(sections(&Shown::default()), vec![Section::Bottom]);
        let all = Shown { tiles: 3, media: true, sound: true, brightness: 1, detail: None, ..Default::default() };
        assert_eq!(sections(&all), vec![Section::Tiles(2, 0), Section::Media(false), Section::Sound(false), Section::Brightness(1, false), Section::Bottom]);
        // tiles go two to a row
        assert_eq!(sections(&Shown { tiles: 1, ..Default::default() })[0], Section::Tiles(1, 0));
        assert_eq!(sections(&Shown { tiles: 4, ..Default::default() })[0], Section::Tiles(2, 0));
    }

    #[test]
    fn a_detail_takes_the_place_of_what_it_opens_over_and_the_panel_keeps_its_height() {
        // a typical desktop PC: three tiles (two rows), something playing, sound, brightness
        let all = Shown { tiles: 3, media: true, sound: true, brightness: 1, detail: None, ..Default::default() };
        let above = 2.0 * TILE_H + GAP + GAP + MEDIA_H;
        let below = MEDIA_H + GAP + SOUND_H + GAP + BRIGHTNESS_H;
        // THE OUTPUTS: where the tiles and the media card were; the sound card and what is under it stay
        let outputs = Shown { detail: Some((Detail::Outputs, 6)), ..all };
        assert_eq!(sections(&outputs), vec![Section::Detail(Detail::Outputs, above), Section::Sound(false), Section::Brightness(1, false), Section::Bottom]);
        assert_eq!(height(&outputs), height(&all), "the panel does not grow");
        assert!(detail_height(6) <= above, "five devices and the link fit there without scrolling");
        // a list longer than the room scrolls in the same room
        assert_eq!(height(&Shown { detail: Some((Detail::Outputs, 40)), ..all }), height(&all));
        // A TILE'S LIST: where the media, sound and brightness cards were; the tiles stay
        for d in [Detail::Wifi, Detail::Bluetooth, Detail::Network] {
            let open = Shown { detail: Some((d, 12)), ..all };
            assert_eq!(sections(&open), vec![Section::Tiles(2, 0), Section::Detail(d, below), Section::Bottom]);
            assert_eq!(height(&open), height(&all));
        }
        // TOO LITTLE ROOM to be a list (nothing is playing, one row of tiles): as tall as the rows want, up to the usable five
        let quiet = Shown { tiles: 2, media: false, sound: true, brightness: 1, detail: None, ..Default::default() };
        let small = Shown { detail: Some((Detail::Outputs, 6)), ..quiet };
        assert_eq!(sections(&small)[0], Section::Detail(Detail::Outputs, detail_height(DETAIL_USABLE_ROWS)));
        assert_eq!(height(&small), height(&quiet) + detail_height(DETAIL_USABLE_ROWS) - TILE_H);
        let two = Shown { detail: Some((Detail::Outputs, 2)), ..quiet };
        assert_eq!(sections(&two)[0], Section::Detail(Detail::Outputs, detail_height(2)), "a short list is as tall as it is");
        assert!(detail_height(2) > TILE_H);
        // nothing above the sound card at all: the card is added (there is nothing to take the place of)
        let bare = Shown { tiles: 0, media: false, sound: true, brightness: 0, detail: Some((Detail::Outputs, 3)), ..Default::default() };
        assert_eq!(sections(&bare), vec![Section::Detail(Detail::Outputs, detail_height(3)), Section::Sound(false), Section::Bottom]);
        // a detail whose owner is not there is not shown: no sound device, no tiles
        assert_eq!(sections(&Shown { sound: false, detail: Some((Detail::Outputs, 3)), ..all }), sections(&Shown { sound: false, ..all }));
        assert_eq!(sections(&Shown { tiles: 0, detail: Some((Detail::Wifi, 3)), ..all }), sections(&Shown { tiles: 0, ..all }));
    }

    #[test]
    fn a_detail_grows_from_the_edge_that_stays_and_the_panel_grows_only_where_it_must() {
        let all = Shown { tiles: 3, media: true, sound: true, brightness: 1, detail: None, ..Default::default() };
        assert_eq!(layout(&all), Layout { before: vec![Section::Tiles(2, 0), Section::Media(false), Section::Sound(false), Section::Brightness(1, false)], area: None, after: vec![Section::Bottom] });
        // the outputs: upwards over the tiles and the media card, in their room; the panel is as tall all the way
        let outputs = Shown { detail: Some((Detail::Outputs, 6)), ..all };
        let l = layout(&outputs);
        let a = l.area.clone().unwrap();
        assert_eq!((a.kind, a.upwards, a.covered.clone()), (Detail::Outputs, true, vec![Section::Tiles(2, 0), Section::Media(false)]));
        assert_eq!(a.height, a.room);
        assert_eq!((l.before, l.after), (vec![], vec![Section::Sound(false), Section::Brightness(1, false), Section::Bottom]));
        for t in [0.0, 0.3, 1.0, 1.07, -0.05] {
            assert_eq!(a.place(t), a.room, "t {t}");
            assert_eq!(height_at(&outputs, t), height(&all), "t {t}");
        }
        // the card grows from nothing, and the spring may carry it a little past its place
        assert_eq!(a.card(0.0), 0.0);
        assert_eq!(a.card(0.5), a.height / 2.0);
        assert_eq!(a.card(1.0), a.height);
        assert!(a.card(1.04) > a.height);
        assert_eq!(a.card(-0.03), 0.0, "folding back past nothing is nothing");
        // a tile's list: downwards over the cards under the tiles
        let a = layout(&Shown { detail: Some((Detail::Bluetooth, 3)), ..all }).area.unwrap();
        assert_eq!((a.upwards, a.covered), (false, vec![Section::Media(false), Section::Sound(false), Section::Brightness(1, false)]));
        // too little room: the place grows from the room to the card's height while it opens, and the panel with it, never past
        let quiet = Shown { tiles: 2, media: false, sound: true, brightness: 1, detail: None, ..Default::default() };
        let small = Shown { detail: Some((Detail::Outputs, 6)), ..quiet };
        let a = layout(&small).area.unwrap();
        assert_eq!((a.room, a.height), (TILE_H, detail_height(DETAIL_USABLE_ROWS)));
        assert_eq!(a.place(0.0), TILE_H);
        assert_eq!(a.place(0.5), (TILE_H + a.height) / 2.0);
        assert_eq!(a.place(1.2), a.height);
        assert_eq!(height_at(&small, 0.0), height(&quiet), "folded: the panel as it was");
        assert_eq!(height_at(&small, 1.0), height(&small));
        assert_eq!(height_at(&small, 1.3), height(&small));
        assert!(height_at(&small, 0.5) > height(&quiet) && height_at(&small, 0.5) < height(&small));
    }

    /// The panel is dynamic: whatever
    /// a machine has and has not, a detail has a place, a folded detail is the panel without one, and an open one never makes the
    /// panel shorter.
    #[test]
    fn a_detail_has_its_place_on_every_machine() {
        for bits in 0u32..(1 << 8) {
            let on = |bit: u32| bits & (1 << bit) != 0;
            let base = Shown { tiles: [0, 1, 2, 3][(bits & 3) as usize], media: on(2), sound: on(3), brightness: [0, 1, 2, 4][((bits >> 6) & 3) as usize] * usize::from(on(4)), in_use: on(5), detail: None, ..Default::default() };
            for d in [Detail::Outputs, Detail::Inputs, Detail::Screens, Detail::Wifi, Detail::Bluetooth, Detail::Network] {
                for rows in [1usize, 2, 6, 30] {
                    let open = Shown { detail: Some((d, rows)), ..base };
                    let l = layout(&open);
                    let owner = match d {
                        Detail::Screens => base.brightness > 0,
                        d if d.upwards() => base.sound,
                        _ => base.tiles > 0,
                    };
                    assert_eq!(l.area.is_some(), owner, "{open:?}");
                    assert_eq!(height_at(&open, 0.0), height(&base), "folded is the panel without it: {open:?}");
                    assert!(height(&open) >= height(&base), "{open:?}");
                    let Some(a) = l.area else { continue };
                    // every section is somewhere exactly once: beside the place, or under it
                    let mut all: Vec<Section> = l.before.iter().chain(&a.covered).chain(&l.after).copied().collect();
                    let mut want = sections(&base);
                    let key = |s: &Section| format!("{s:?}");
                    all.sort_by_key(key);
                    want.sort_by_key(key);
                    assert_eq!(all, want, "{open:?}");
                    // the card is a list: never shorter than its rows want, up to the usable ones; and as tall as its place
                    assert!(a.height >= detail_height(rows.min(DETAIL_USABLE_ROWS)), "{open:?}");
                    assert!(a.height >= a.room);
                    assert_eq!(a.place(1.0), a.height);
                    // the height moves one way while it opens
                    let hs: Vec<f32> = (0..=10).map(|i| height_at(&open, i as f32 / 10.0)).collect();
                    assert!(hs.windows(2).all(|w| w[1] >= w[0]), "{open:?}: {hs:?}");
                    assert_eq!(height_at(&open, 1.0), height(&open));
                }
            }
        }
        // the one case with nothing to take the place of: the gap comes with the card
        let bare = Shown { tiles: 0, media: false, sound: true, brightness: 0, detail: Some((Detail::Outputs, 3)), ..Default::default() };
        let a = layout(&bare).area.unwrap();
        assert_eq!((a.room, a.spare_gap(0.0), a.spare_gap(0.5), a.spare_gap(1.0)), (0.0, GAP, GAP / 2.0, 0.0));
        let roomy = layout(&Shown { tiles: 2, ..bare }).area.unwrap();
        assert_eq!(roomy.spare_gap(0.0), 0.0);
    }

    #[test]
    fn the_output_list_reports_endpoint_heights_when_grown_and_follows_spring_when_plain() {
        let base = Shown { tiles: 2, media: true, sound: true, ..Default::default() };
        let list = Shown { detail: Some((Detail::Outputs, 4)), ..base };
        assert!(height(&list) > height(&base));
        let mut u = Unfold::folded();
        u.go(true, 0, true);
        assert_eq!(u.host_height(&list, true, 0), height(&list));
        assert_eq!(u.host_height(&list, true, 45), height(&list));
        let mid_open = u.host_height(&list, false, 60);
        assert!(mid_open > height(&base) && mid_open < height(&list));
        u.go(false, 90, true);
        let end = 90 + u.remaining_ms(90);
        for ms in [90, 140, 220, end.saturating_sub(1)] {
            assert_eq!(u.host_height(&list, true, ms), height(&base));
        }
        let mid_close = u.host_height(&list, false, 140);
        assert!(mid_close > height(&base) && mid_close < height(&list));
        assert_eq!(u.host_height(&list, false, end), height(&base));
        u.go(true, end, false);
        assert_eq!(u.host_height(&list, true, end), height(&list));
        assert_eq!(u.host_height(&list, false, end), height(&list));
        u.go(false, end, false);
        assert_eq!(u.host_height(&list, true, end), height(&base));
        assert_eq!(u.host_height(&list, false, end), height(&base));
    }

    #[test]
    fn a_detail_opens_on_a_spring_that_swings_a_little_past_and_keeps_its_speed_when_turned_round() {
        let mut u = Unfold::folded();
        assert_eq!((u.value(0), u.settled(0), u.opening()), (0.0, true, false));
        u.go(true, 1_000, true);
        assert!(u.opening() && !u.settled(1_000));
        assert_eq!(u.value(1_000), 0.0, "it starts where it was");
        // it rises, passes 1 on the way (the bounce), and comes to rest exactly on 1
        let rising: Vec<f32> = (0..=12).map(|i| u.value(1_000 + i * 10)).collect();
        assert!(rising.windows(2).all(|w| w[1] > w[0]), "{rising:?}");
        let top = (0..800).map(|i| u.value(1_000 + i)).fold(0.0f32, f32::max);
        assert!(top > 1.005 && top < 1.08, "the swing past the end is small: {top}");
        let end = (0..3_000u64).find(|i| u.settled(1_000 + i)).expect("it comes to rest");
        assert!(end > 200 && end < 1_500, "{end} ms");
        assert_eq!(u.value(1_000 + end), 1.0);
        // the same order again changes nothing
        let same = u;
        u.go(true, 1_050, true);
        assert_eq!(u, same);
        // turned round in mid flight: from where it is, still moving the way it was for a moment
        let mut u = Unfold::folded();
        u.go(true, 0, true);
        let at = u.value(90);
        u.go(false, 90, true);
        assert_eq!(u.value(90), at);
        assert!(u.value(100) > at, "it still carries its speed");
        assert!(!u.opening());
        let end = (0..3_000u64).find(|i| u.settled(90 + i)).unwrap();
        assert_eq!(u.value(90 + end), 0.0);
        // without animations it is there at once, and a detail that is there when the panel opens is at rest, open
        let mut u = Unfold::folded();
        u.go(true, 5, false);
        assert_eq!((u.value(5), u.settled(5)), (1.0, true));
        u.go(false, 6, false);
        assert_eq!((u.value(6), u.settled(6), u.opening()), (0.0, true, false));
        assert_eq!((Unfold::open().value(0), Unfold::open().settled(0), Unfold::open().opening()), (1.0, true, true));
    }

    #[test]
    fn a_connected_device_says_which_of_its_sound_can_be_used() {
        let keys = [(true, true), (true, false), (false, true), (false, false)].map(|(voice, music)| bt_connected_key(voice, music));
        assert_eq!(keys, ["Bağlı · ses, müzik", "Bağlı · ses", "Bağlı · müzik", "Bağlı"]);
        // each has its own English text
        for (key, english) in keys.iter().zip(["Connected · voice, music", "Connected · voice", "Connected · music", "Connected"]) {
            assert!(crate::i18n_en::EN.iter().any(|(tr, en)| tr == key && *en == english), "{key}");
        }
    }

    #[test]
    fn the_height_is_the_sections_the_gaps_and_the_padding() {
        // nothing but the bottom row
        assert_eq!(height(&Shown::default()), 2.0 * PAD + BOTTOM_H);
        // two tiles (one row), media, sound, brightness, bottom: 12 + 64 + 88 + 72 + 72 + 36 + 4 gaps of 10 + 12
        let all = Shown { tiles: 2, media: true, sound: true, brightness: 1, detail: None, ..Default::default() };
        assert_eq!(height(&all), 2.0 * PAD + TILE_H + MEDIA_H + SOUND_H + BRIGHTNESS_H + BOTTOM_H + 4.0 * GAP);
        // three tiles are two rows: one more tile height and a gap
        let three = Shown { tiles: 3, ..all };
        assert_eq!(height(&three), height(&all) + TILE_H + GAP);
        // a media card that comes and goes moves the height by its own and a gap
        assert_eq!(height(&Shown { media: false, ..all }), height(&all) - MEDIA_H - GAP);
    }

    #[test]
    fn a_details_rows_are_counted_from_what_the_sources_say() {
        let dev = |id: &str| rf_win::sysstatus::audio::Device { id: id.into(), name: id.into(), default: false };
        let audio = AudioSnapshot { available: true, devices: vec![dev("a"), dev("b"), dev("c")], ..Default::default() };
        assert_eq!(detail_rows(Detail::Outputs, Some(&audio), None, None, None, None), 4, "the devices and the link");
        // Wi-Fi: a line and the link while there is no list; the networks and the link; the location text, its link and the link
        assert_eq!(detail_rows(Detail::Wifi, None, None, Some(&wifi(Power::Off, &[])), None, None), 2);
        assert_eq!(detail_rows(Detail::Wifi, None, None, Some(&wifi(Power::On, &[])), None, None), 2);
        assert_eq!(detail_rows(Detail::Wifi, None, None, Some(&wifi(Power::On, &[("a", 1, false), ("b", 2, false), ("c", 3, true)])), None, None), 4);
        let denied = WifiSnapshot { listing: Listing::Denied, ..wifi(Power::On, &[]) };
        assert_eq!(detail_rows(Detail::Wifi, None, None, Some(&denied), None, None), 3);
        assert_eq!(detail_rows(Detail::Wifi, None, None, None, None, None), 2);
        // Bluetooth: the same shape
        assert_eq!(detail_rows(Detail::Bluetooth, None, None, None, Some(&bt(Power::Off, &[])), None), 2);
        assert_eq!(detail_rows(Detail::Bluetooth, None, None, None, Some(&bt(Power::On, &[])), None), 2);
        assert_eq!(detail_rows(Detail::Bluetooth, None, None, None, Some(&bt(Power::On, &["Fare", "Klavye"])), None), 3);
        // the cable: its state, its address when there is one, the link
        let mut eth = net(Link::Ethernet, Reach::Internet);
        assert_eq!(detail_rows(Detail::Network, None, None, None, None, Some(&eth)), 2);
        eth.address = Some("192.168.1.20".into());
        assert_eq!(detail_rows(Detail::Network, None, None, None, None, Some(&eth)), 3);
        let pairs = |s: &NetworkSnapshot, w: Words| network_rows(s, w).into_iter().map(|r| (r.name, r.value)).collect::<Vec<_>>();
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(pairs(&eth, TR), [pair("Durum", "Bağlı"), pair("IP adresi", "192.168.1.20")]);
        assert_eq!(pairs(&eth, EN), [pair("Status", "Connected"), pair("IP address", "192.168.1.20")]);
        assert_eq!(network_rows(&net(Link::Ethernet, Reach::Local), EN)[0].value, "No internet");
        assert_eq!(network_rows(&net(Link::Disconnected, Reach::None), TR)[0].value, "Bağlı değil");
        // a network that wants a sign-in: the state says so and is the way to the sign-in page
        let portal = network_rows(&net(Link::WiFi { name: "Train".into(), bars: 4 }, Reach::SignIn), EN);
        assert_eq!((portal[0].value.as_str(), portal[0].open.as_deref()), ("Action needed", Some(SIGN_IN_PAGE)));
        assert_eq!(network_rows(&net(Link::Ethernet, Reach::Local), EN)[0].open, None);
        // the modem (a click opens its own pages), whose the name servers are, the speed
        eth.gateway = Some("192.168.1.1".into());
        eth.dns = vec!["fe80::1".into(), "1.1.1.1".into(), "1.0.0.1".into(), "192.168.1.1".into()];
        eth.speed_mbps = Some(1000);
        assert_eq!(pairs(&eth, TR), [pair("Durum", "Bağlı"), pair("IP adresi", "192.168.1.20"), pair("Modem arayüzü", "192.168.1.1"), pair("DNS", "Modem (İSS), Cloudflare"), pair("Hız", "1 Gb/sn")]);
        assert_eq!(pairs(&eth, EN)[2..], [pair("Router page", "192.168.1.1"), pair("DNS", "Router (ISP), Cloudflare"), pair("Speed", "1 Gbps")]);
        let opens: Vec<Option<String>> = network_rows(&eth, TR).into_iter().map(|r| r.open).collect();
        assert_eq!(opens, [None, None, Some("http://192.168.1.1".to_string()), None, None], "only the modem's row is a way somewhere");
        assert_eq!(detail_rows(Detail::Network, None, None, None, None, Some(&eth)), 6);
        // a gateway that has only an IPv6 address is told, not offered as a page
        eth.gateway = Some("fe80::1".into());
        assert_eq!(network_rows(&eth, TR)[2], NetRow { name: "Ağ geçidi".into(), value: "fe80::1".into(), open: None });
        // name servers: a home one that is not the modem, one nobody knows (its number), each owner once
        assert_eq!(dns_text(&["192.168.1.53".into(), "8.8.8.8".into(), "8.8.4.4".into(), "212.156.4.4".into()], Some("192.168.1.1"), TR), "Yerel ağ, Google, 212.156.4.4");
        assert_eq!(dns_text(&[], None, TR), "");
        assert_eq!([speed_text(100, TR), speed_text(1000, TR), speed_text(2500, EN), speed_text(10_000, EN), speed_text(866, EN)], ["100 Mb/sn", "1 Gb/sn", "2.5 Gbps", "10 Gbps", "866 Mbps"]);
    }

    #[test]
    fn the_sections_stand_in_their_order_and_a_list_of_devices_covers_all_that_is_above_the_sound_card() {
        let all = Shown { in_use: true, tiles: 3, media: true, sound: true, brightness: 4, detail: None, ..Default::default() };
        assert_eq!(sections(&all), vec![Section::InUse, Section::Tiles(2, 0), Section::Media(false), Section::Sound(false), Section::Brightness(4, false), Section::Bottom]);
        // one card for the speaker and the microphone, one for the displays however many: the panel is no taller for them
        assert_eq!(height(&all), 2.0 * PAD + IN_USE_H + 2.0 * TILE_H + GAP + MEDIA_H + SOUND_H + BRIGHTNESS_H + BOTTOM_H + 5.0 * GAP);
        assert_eq!(height(&Shown { brightness: 1, ..all }), height(&all));
        // the outputs and the inputs both open out of the sound card, over everything above it
        for d in [Detail::Outputs, Detail::Inputs] {
            let l = layout(&Shown { detail: Some((d, 6)), ..all });
            let a = l.area.unwrap();
            assert!(a.upwards);
            assert_eq!(a.covered, vec![Section::InUse, Section::Tiles(2, 0), Section::Media(false)]);
            assert_eq!(l.after, vec![Section::Sound(false), Section::Brightness(4, false), Section::Bottom]);
        }
        // a tile's list: the line above the tiles and the tiles stay, everything under them is covered
        let l = layout(&Shown { detail: Some((Detail::Wifi, 9)), ..all });
        assert_eq!(l.before, vec![Section::InUse, Section::Tiles(2, 0)]);
        assert_eq!(l.area.unwrap().covered, vec![Section::Media(false), Section::Sound(false), Section::Brightness(4, false)]);
        assert_eq!(l.after, vec![Section::Bottom]);
        assert!(Detail::Outputs.upwards() && Detail::Inputs.upwards() && !Detail::Wifi.upwards() && !Detail::Bluetooth.upwards() && !Detail::Network.upwards());
    }

    /// The displays' card opens out above the brightness card, over everything that stands above it; the card itself stays.
    #[test]
    fn the_displays_card_opens_above_the_brightness_card() {
        let card = Some((Detail::Screens, screen_rows(2)));
        let all = Shown { tiles: 3, media: true, sound: true, brightness: 2, detail: card, ..Default::default() };
        let l = layout(&all);
        assert_eq!(l.after, vec![Section::Brightness(2, false), Section::Bottom]);
        let a = l.area.unwrap();
        assert_eq!((a.upwards, a.covered), (true, vec![Section::Tiles(2, 0), Section::Media(false), Section::Sound(false)]));
        assert_eq!(height(&all), height(&Shown { detail: None, ..all }), "the panel keeps its height");
        // nothing above the brightness card: the card takes its own height
        let bare = Shown { brightness: 2, detail: card, ..Default::default() };
        assert_eq!(sections(&bare), vec![Section::Detail(Detail::Screens, detail_height(4)), Section::Brightness(2, false), Section::Bottom]);
    }

    #[test]
    fn a_row_opens_one_item_at_a_time_and_the_pressed_one_grows_as_the_open_one_shrinks() {
        let mut s = Swap::at(0);
        assert_eq!((s.open(), s.share(0, 0), s.share(1, 0), s.settled(0)), (0, 1.0, 0.0, true));
        // the microphone is pressed: it grows while the speaker shrinks, and the two always fill the same room
        s.go(1, 1_000, true);
        assert_eq!((s.open(), s.share(0, 1_000), s.share(1, 1_000)), (1, 1.0, 0.0), "it starts where it was");
        for at in [1_010u64, 1_060, 1_120, 1_300, 1_900] {
            assert!((s.share(0, at) + s.share(1, at) - 1.0).abs() < 1e-5, "at {at}");
            assert_eq!(s.share(2, at), 0.0, "an item that is not in it stays a button");
        }
        assert!(s.share(1, 1_100) > s.share(1, 1_030));
        let end = (0..3_000u64).find(|i| s.settled(1_000 + i)).unwrap();
        assert_eq!((s.share(1, 1_000 + end), s.share(0, 1_000 + end)), (1.0, 0.0));
        // pressed again: nothing; without animations: at once
        let same = s;
        s.go(1, 5_000, true);
        assert_eq!(s, same);
        s.go(0, 5_000, false);
        assert_eq!((s.share(0, 5_000), s.share(1, 5_000), s.settled(5_000)), (1.0, 0.0, true));
        // the widths: a round button, the open item, what is between
        assert_eq!(swap_width(0.0, 240.0), HEAD);
        assert_eq!(swap_width(1.0, 240.0), 240.0);
        assert_eq!(swap_width(0.5, 240.0), (HEAD + 240.0) / 2.0);
        assert!(swap_width(1.05, 240.0) > 240.0 && swap_width(-0.05, 240.0) < HEAD && swap_width(-9.0, 240.0) == 0.0);
        // the speaker and the microphone beside the list's button: the open one is as wide as a card's own slider with its button
        let sound_room = CARD_INNER - HEAD - ROW_GAP;
        assert_eq!(open_width(2, sound_room), CARD_INNER - 2.0 * (HEAD + ROW_GAP));
        assert_eq!(open_slider(open_width(1, sound_room), sound_room), SLIDER_W, "one alone keeps the slider it had");
        assert!(open_slider(open_width(2, sound_room), sound_room) < SLIDER_W);
        // displays: two keep the full slider, each further one takes a button's room from it, and four still have a slider to drag
        assert_eq!(open_slider(open_width(2, CARD_INNER), CARD_INNER), SLIDER_W);
        assert_eq!(open_slider(open_width(3, CARD_INNER), CARD_INNER), SLIDER_W - (HEAD + ROW_GAP));
        assert!(open_slider(open_width(4, CARD_INNER), CARD_INNER) > 150.0);
        assert_eq!(open_slider(open_width(1, 496.0), 496.0), 424.0);
        assert_eq!(open_slider(open_width(1, 608.0), 608.0), 536.0);
        assert_eq!(open_slider(open_width(5, 152.0), 152.0), 0.0);
        assert_eq!(open_width(5, 24.0), 0.0);
    }

    #[test]
    fn the_card_inner_width_tracks_logical_viewport_width_at_each_scale() {
        assert_eq!(card_inner_width(WIDTH), CARD_INNER);
        let cases = [
            (680.0f32, 1.25f32, 496.0),
            (820.0, 1.25, 608.0),
            (1088.0, 2.0, 496.0),
            (1312.0, 2.0, 608.0),
        ];
        for (physical_width, scale, expected) in cases {
            assert_eq!(card_inner_width(physical_width / scale), expected);
        }
        assert_eq!(card_inner_width(200.0), 152.0);
        assert_eq!(card_inner_width(24.0), 0.0);
    }

    #[test]
    fn the_bottom_rows_buttons_are_full_size_while_they_fit_and_smaller_when_more_are_shown() {
        let room = WIDTH - 2.0 * PAD;
        // the panel's own three, and up to five quick buttons beside them: as they were
        for count in [1usize, 3, 8] {
            assert_eq!(bottom_buttons(count, room), (BOTTOM_H, 6.0), "{count}");
        }
        // everything shown (eight quick buttons and the three): smaller, closer, still in one row
        let (size, gap) = bottom_buttons(11, room);
        assert!(size < BOTTOM_H && size >= 24.0, "{size}");
        assert!(11.0 * size + 10.0 * gap <= room);
        let (compact_size, compact_gap) = bottom_buttons(11, 176.0);
        assert_eq!((compact_size, compact_gap), (16.0, 0.0));
        assert!(11.0 * compact_size + 10.0 * compact_gap <= 176.0);
        // never nothing, never more than the full size
        assert_eq!(bottom_buttons(0, room).0, BOTTOM_H);
        let (many_size, many_gap) = bottom_buttons(40, room);
        assert!(many_size > 0.0 && 40.0 * many_size + 39.0 * many_gap <= room);
    }

    #[test]
    fn the_quick_buttons_are_the_ones_not_hidden_and_say_what_they_are_at() {
        let none = |_: &str| false;
        let state = QuickState { dark: true, awake: false, power: Some(PowerMode::Balanced), saver: false, ..QuickState::default() };
        assert_eq!(quick_buttons(&none, &state), Quick::ALL);
        // no power mode told by Windows: no such button
        let no_power = QuickState { power: None, ..state };
        assert!(!quick_buttons(&none, &no_power).contains(&Quick::Power));
        assert_eq!(quick_buttons(&none, &no_power).len(), 8);
        // hidden one by one, or the whole row
        let some = |k: &str| k == "quick.cast" || k == "quick.dark";
        assert_eq!(quick_buttons(&some, &state), [Quick::Awake, Quick::Power, Quick::NightLight, Quick::Focus, Quick::Airplane, Quick::Hotspot, Quick::Project]);
        assert!(quick_buttons(&|k| k == "quick", &state).is_empty());
        // lit, symbol and words
        assert!(Quick::Dark.lit(&state) && !Quick::Awake.lit(&state) && !Quick::Power.lit(&state) && !Quick::Cast.lit(&state));
        let fast = QuickState { power: Some(PowerMode::Performance), awake: true, dark: false, saver: false, ..QuickState::default() };
        assert!(Quick::Power.lit(&fast) && Quick::Awake.lit(&fast) && !Quick::Dark.lit(&fast));
        assert_eq!([Quick::Power.icon(&state), Quick::Power.icon(&fast), Quick::Power.icon(&QuickState { power: Some(PowerMode::Efficiency), ..state })], [L::Gauge, L::Zap, L::Leaf]);
        assert_eq!(Quick::Power.tip(&state, TR), "Güç modu: dengeli");
        assert_eq!(Quick::Power.tip(&fast, EN), "Power mode: best performance");
        assert_eq!(Quick::Power.tip(&QuickState { power: Some(PowerMode::Efficiency), ..state }, EN), "Power mode: best power efficiency");
        // every button has a name in both languages, a key of its own, and either switches something itself or opens a page
        let mut keys = std::collections::HashSet::new();
        for q in Quick::ALL {
            assert!(!q.name(TR).is_empty() && !q.name(EN).is_empty() && q.name(TR) != q.name(EN), "{q:?}");
            assert!(q.key().starts_with("quick.") && keys.insert(q.key()), "{q:?}");
            assert_eq!(q.tip(&no_power, TR).is_empty(), false);
        }
        assert_eq!(Quick::ALL.iter().filter(|q| q.page().is_some()).count(), 6);
        assert_eq!(Quick::NightLight.page(), Some("ms-settings:nightlight"));
        assert_eq!(Quick::Hotspot.page(), Some("ms-settings:network-mobilehotspot"));
        // energy saver holds the power mode: the button says so and opens energy saver's page instead of asking for a mode Windows
        // would undo; the other buttons are not touched by it
        let held = QuickState { saver: true, ..state };
        assert_eq!((Quick::Power.icon(&held), Quick::Power.lit(&held)), (L::Leaf, true));
        assert_eq!(Quick::Power.tip(&held, EN), "Power mode: energy saver is on");
        assert_eq!(Quick::Power.page_at(&held), Some("ms-settings:batterysaver"));
        assert_eq!(Quick::Power.page_at(&state), None, "without energy saver a press switches the mode itself");
        for q in Quick::ALL.into_iter().filter(|q| *q != Quick::Power) {
            assert_eq!(q.page_at(&held), q.page_at(&state), "{q:?}");
        }
        assert_eq!(Quick::Hotspot.name(EN), "Mobile hotspot");
        // the parts that can be hidden have names in both languages too
        for part in PARTS {
            assert!(!part_name(part, TR).is_empty() && !part_name(part, EN).is_empty(), "{part}");
        }
    }

    #[test]
    fn a_switch_windows_answers_for_flips_in_place_and_one_it_does_not_opens_its_page() {
        let unknown = QuickState::default();
        // night light, airplane mode, the hotspot: no answer from Windows here, so their page as before
        for q in [Quick::NightLight, Quick::Airplane, Quick::Hotspot] {
            assert_eq!(q.page_at(&unknown), q.page(), "{q:?}");
            assert_eq!(q.flips_to(&unknown), None, "{q:?}");
            assert!(!q.lit(&unknown), "{q:?}");
        }
        // with an answer they switch where they are, lit while on
        let off = QuickState { night: Some(false), airplane: Some(false), hotspot: Some(false), focus: false, ..unknown };
        for q in [Quick::NightLight, Quick::Focus, Quick::Airplane, Quick::Hotspot] {
            assert_eq!(q.page_at(&off), None, "{q:?}");
            assert_eq!(q.flips_to(&off), Some(true), "{q:?}");
            let on = q.with(off, true);
            assert!(q.lit(&on) && !q.lit(&off), "{q:?}");
            assert_eq!(q.flips_to(&on), Some(false), "{q:?}");
            // (one button's press touches no other's state)
            for other in Quick::ALL.into_iter().filter(|o| *o != q) {
                assert_eq!(other.lit(&on), other.lit(&off), "{q:?} moved {other:?}");
            }
        }
        // "Do not disturb" always switches here; cast always opens its page, and the others switch nothing of Windows'
        assert_eq!(Quick::Focus.page_at(&unknown), None);
        assert_eq!(Quick::Cast.page_at(&off), Quick::Cast.page());
        for q in [Quick::Dark, Quick::Awake, Quick::Power, Quick::Project, Quick::Cast] {
            assert_eq!(q.flips_to(&off), None, "{q:?}");
        }
    }

    #[test]
    fn the_hotspots_tile_says_how_many_devices_are_on_it() {
        let on = QuickState { hotspot: Some(true), hotspot_clients: 2, ..QuickState::default() };
        assert_eq!(quick_subtitle(Quick::Hotspot, &on, EN), "On · 2 connected");
        assert_eq!(quick_subtitle(Quick::Hotspot, &on, TR), "Açık · 2 bağlı");
        assert_eq!(quick_subtitle(Quick::Hotspot, &QuickState { hotspot_clients: 0, ..on }, EN), "On · 0 connected");
        assert_eq!(quick_subtitle(Quick::Hotspot, &QuickState { hotspot: Some(false), ..on }, EN), "Off");
        assert_eq!(quick_subtitle(Quick::Airplane, &QuickState { airplane: Some(true), ..on }, EN), "On");
        assert_eq!(quick_subtitle(Quick::Cast, &on, EN), "");
    }

    #[test]
    fn what_is_hidden_is_kept_once_and_in_order() {
        let list = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(with_hidden(&[], "media", true), list(&["media"]));
        assert_eq!(with_hidden(&list(&["media"]), "wifi", true), list(&["wifi", "media"]));
        assert_eq!(with_hidden(&list(&["wifi", "media"]), "quick.cast", true), list(&["wifi", "media", "quick.cast"]));
        assert_eq!(with_hidden(&list(&["wifi", "media", "quick.cast"]), "quick.dark", true), list(&["wifi", "media", "quick.dark", "quick.cast"]));
        assert_eq!(with_hidden(&list(&["wifi", "media"]), "media", true), list(&["wifi", "media"]), "hidden twice is hidden once");
        assert_eq!(with_hidden(&list(&["wifi", "media"]), "wifi", false), list(&["media"]));
        assert_eq!(with_hidden(&list(&["media"]), "wifi", false), list(&["media"]), "shown again when it was not hidden: nothing");
        assert_eq!(with_hidden(&list(&["gelecek", "media", "media"]), "sound", true), list(&["media", "sound", "gelecek"]), "a name of a later version is kept");
    }

    #[test]
    fn the_line_names_who_uses_the_microphone_and_the_camera() {
        let u = InUse { microphone: vec!["chrome".into(), "Discord".into()], camera: vec!["Zoom".into()] };
        assert_eq!(in_use_text(&u, TR), "Mikrofon: chrome, Discord · Kamera: Zoom");
        assert_eq!(in_use_text(&u, EN), "Microphone: chrome, Discord · Camera: Zoom");
        assert_eq!(in_use_text(&InUse { microphone: Vec::new(), camera: vec!["Zoom".into()] }, TR), "Kamera: Zoom");
        assert_eq!(in_use_text(&InUse::default(), TR), "");
    }

    #[test]
    fn the_brightness_card_is_one_row_for_every_display_and_the_media_card_says_where_the_track_is() {
        let one = Shown { brightness: 1, ..Default::default() };
        assert_eq!(sections(&one), vec![Section::Brightness(1, false), Section::Bottom]);
        assert_eq!(section_height(&Section::Brightness(1, false)), BRIGHTNESS_H);
        assert_eq!(section_height(&Section::Brightness(4, false)), BRIGHTNESS_H, "the displays share one row");
        assert_eq!(height(&Shown { brightness: 3, ..one }), height(&one));
        assert_eq!(sections(&Shown { brightness: 0, ..one }), vec![Section::Bottom]);
        // the source's line, and the time
        assert_eq!(media_source_line("Chrome", 0, 1), "Chrome");
        assert_eq!(media_source_line("Chrome", 0, 2), "Chrome · 1/2");
        assert_eq!(media_source_line("Spotify", 2, 3), "Spotify · 3/3");
        assert_eq!(media_source_line("Spotify", 9, 3), "Spotify · 3/3", "a place past the end is the last");
        let now = std::time::Instant::now();
        let t = Timeline { duration_ms: 200_000, position_ms: 65_000, at: now };
        assert_eq!(media_time(&t, true, now), "1:05 / 3:20");
        assert_eq!(media_time(&t, true, now + std::time::Duration::from_secs(5)), "1:10 / 3:20");
        assert_eq!(media_time(&t, false, now + std::time::Duration::from_secs(5)), "1:05 / 3:20");
    }

    #[test]
    fn a_radios_button_shows_what_was_pressed_until_windows_says_so() {
        // nothing pressed: what Windows says
        assert_eq!(shown_power(Power::Off, None), Power::Off);
        assert_eq!(shown_power(Power::On, None), Power::On);
        // pressed on a moment ago, Windows still says off: on (and the other way round)
        assert_eq!(shown_power(Power::Off, Some((true, 300))), Power::On);
        assert_eq!(shown_power(Power::On, Some((false, 300))), Power::Off);
        // Windows never followed: back to what it says
        assert_eq!(shown_power(Power::Off, Some((true, RADIO_PENDING_MS))), Power::Off);
        // a radio that cannot be switched is not shown as switched
        assert_eq!(shown_power(Power::Disabled, None), Power::Disabled);
        assert_eq!(shown_power(Power::Disabled, Some((true, RADIO_PENDING_MS))), Power::Disabled);
        // ...but an adapter coming up says "disabled" for a moment right after the press: the pressed state stays (issue 3228)
        assert_eq!(shown_power(Power::Disabled, Some((true, 1_500))), Power::On);
    }

    #[test]
    fn the_wifi_tile_says_off_on_or_the_network_it_is_on() {
        assert_eq!(wifi_text(&wifi(Power::Off, &[]), None, TR), TileText { title: "Wi-Fi".into(), subtitle: "Kapalı".into(), active: false });
        assert_eq!(wifi_text(&wifi(Power::Off, &[]), None, EN).subtitle, "Off");
        assert_eq!(wifi_text(&wifi(Power::On, &[("Komşu", 3, false)]), None, TR), TileText { title: "Wi-Fi".into(), subtitle: "Bağlı değil".into(), active: true });
        assert_eq!(wifi_text(&wifi(Power::On, &[("Komşu", 3, false)]), None, EN).subtitle, "Not connected");
        assert_eq!(wifi_text(&wifi(Power::On, &[("Komşu", 3, false), ("Ev", 5, true)]), None, TR).subtitle, "Ev");
        assert_eq!(wifi_text(&wifi(Power::Disabled, &[]), None, EN).subtitle, "Unavailable");
        // Windows does not give the list (location is off): the name of the connection in use
        let on_wifi = net(Link::WiFi { name: "Ev".into(), bars: 4 }, Reach::Internet);
        assert_eq!(wifi_text(&wifi(Power::On, &[]), Some(&on_wifi), TR).subtitle, "Ev");
        assert_eq!(wifi_text(&wifi(Power::On, &[]), Some(&net(Link::Ethernet, Reach::Internet)), TR).subtitle, "Bağlı değil");
        // the symbol: off, on, the strength of the network it is on
        assert_eq!(wifi_icon(&wifi(Power::Off, &[])), L::WifiOff);
        assert_eq!(wifi_icon(&wifi(Power::On, &[("Komşu", 5, false)])), L::Wifi);
        assert_eq!(wifi_icon(&wifi(Power::On, &[("Ev", 2, true)])), L::WifiLow);
        assert_eq!(wifi_icon(&wifi(Power::On, &[("Ev", 5, true)])), L::Wifi);
        assert_eq!([0u8, 1, 3, 5].map(signal_icon), [L::WifiZero, L::WifiLow, L::WifiHigh, L::Wifi]);
    }

    #[test]
    fn the_network_tile_says_what_the_machine_is_connected_through_in_both_languages() {
        let eth = net(Link::Ethernet, Reach::Internet);
        assert_eq!(network_text(&eth, TR), TileText { title: "Ethernet".into(), subtitle: "Bağlı".into(), active: true });
        // a PC with a wired card: its tile, which turns the card on and off
        assert_eq!(wired_text(false, Some(&eth), TR), TileText { title: "Ethernet".into(), subtitle: "Kapalı".into(), active: false });
        assert_eq!(wired_text(true, Some(&eth), TR).subtitle, "Bağlı");
        assert!(wired_text(true, Some(&eth), TR).active);
        assert_eq!(wired_text(true, Some(&net(Link::Ethernet, Reach::Local)), TR).subtitle, "İnternet yok");
        assert_eq!(wired_text(true, None, TR).subtitle, "Bağlı değil", "on, with nothing on the cable");
        assert_eq!(network_text(&eth, EN), TileText { title: "Ethernet".into(), subtitle: "Connected".into(), active: true });
        let none = net(Link::Disconnected, Reach::None);
        assert_eq!(network_text(&none, TR), TileText { title: "Ağ".into(), subtitle: "Bağlı değil".into(), active: false });
        assert_eq!(network_text(&none, EN), TileText { title: "Network".into(), subtitle: "Not connected".into(), active: false });
        let wifi = net(Link::WiFi { name: "Evim".into(), bars: 5 }, Reach::Internet);
        assert_eq!(network_text(&wifi, TR), TileText { title: "Evim".into(), subtitle: "Wi-Fi · Güçlü".into(), active: true });
        assert_eq!(network_text(&wifi, EN).subtitle, "Wi-Fi · Strong");
        let weak = net(Link::WiFi { name: "Evim".into(), bars: 1 }, Reach::Internet);
        assert_eq!(network_text(&weak, EN).subtitle, "Wi-Fi · Weak");
        assert_eq!(network_text(&net(Link::WiFi { name: "Evim".into(), bars: 3 }, Reach::Internet), TR).subtitle, "Wi-Fi · Orta");
        // a Wi-Fi without internet says so instead of a strength; a nameless one is called Wi-Fi
        let local = net(Link::WiFi { name: "Evim".into(), bars: 5 }, Reach::Local);
        assert_eq!(network_text(&local, TR).subtitle, "Wi-Fi · İnternet yok");
        assert_eq!(network_text(&local, EN).subtitle, "Wi-Fi · No internet");
        assert_eq!(network_text(&net(Link::WiFi { name: "  ".into(), bars: 2 }, Reach::Internet), TR).title, "Wi-Fi");
        assert_eq!(network_text(&net(Link::Ethernet, Reach::Local), EN).subtitle, "No internet");
        assert_eq!(network_text(&net(Link::Cellular, Reach::Internet), EN).title, "Mobile data");
        assert_eq!(network_text(&net(Link::Other, Reach::Internet), TR).subtitle, "Bağlı");
        // a train's Wi-Fi before its sign-in page: Windows' "Action needed", not a strength that reads as connected
        let train = net(Link::WiFi { name: "Train".into(), bars: 4 }, Reach::SignIn);
        assert_eq!(network_text(&train, TR).subtitle, "Wi-Fi · Eylem gerekiyor");
        assert_eq!(network_text(&train, EN).subtitle, "Wi-Fi · Action needed");
        assert_eq!(wired_text(true, Some(&net(Link::Ethernet, Reach::SignIn)), EN).subtitle, "Action needed");
    }

    #[test]
    fn the_bluetooth_tile_says_off_on_or_who_is_connected() {
        assert_eq!(bluetooth_text(&bt(Power::Off, &[]), TR), TileText { title: "Bluetooth".into(), subtitle: "Kapalı".into(), active: false });
        assert_eq!(bluetooth_text(&bt(Power::Off, &[]), EN).subtitle, "Off");
        assert_eq!(bluetooth_text(&bt(Power::On, &[]), TR), TileText { title: "Bluetooth".into(), subtitle: "Açık".into(), active: true });
        assert_eq!(bluetooth_text(&bt(Power::On, &[]), EN).subtitle, "On");
        assert_eq!(bluetooth_text(&bt(Power::On, &["Kulaklık"]), TR).subtitle, "Kulaklık");
        assert_eq!(bluetooth_text(&bt(Power::On, &["Kulaklık", "Fare", "Klavye"]), EN).subtitle, "Kulaklık +2");
        assert_eq!(bluetooth_text(&bt(Power::Disabled, &[]), TR).subtitle, "Kullanılamıyor");
        assert_eq!(bluetooth_text(&bt(Power::Disabled, &[]), EN).subtitle, "Unavailable");
        assert!(!bluetooth_text(&bt(Power::Disabled, &[]), TR).active);
        // a radio that is off lists nobody even if a stale name were there
        assert_eq!(bluetooth_text(&bt(Power::Off, &["Kulaklık"]), TR).subtitle, "Kapalı");
    }

    #[test]
    fn the_battery_blocks_fill_stays_inside_its_rounded_corners() {
        let (w, h, r) = (32.0f32, 16.0f32, 5.0f32);
        // whether the rounded block covers a point
        let inside = |x: f32, y: f32| {
            let (cx, cy) = (x.clamp(r, w - r), y.clamp(r, h - r));
            (x - cx).powi(2) + (y - cy).powi(2) <= r * r + 0.01
        };
        for fill_w in [0.5, 2.9, 3.5, 5.0, 12.0, 31.0, 32.0] {
            let pts = battery_fill_outline(w, h, r, fill_w);
            assert!(pts.len() >= 3, "{fill_w}: a shape");
            for &(x, y) in &pts {
                assert!(inside(x, y), "{fill_w}: ({x}, {y}) is outside the block");
                assert!(x <= fill_w + 0.001, "{fill_w}: ({x}, {y}) is past the level");
            }
        }
        // 9 %: a sliver, starting lower than the block's top where the corner curves away
        let sliver = battery_fill_outline(w, h, r, 32.0 * 0.09);
        let top = sliver.iter().map(|p| p.1).fold(f32::MAX, f32::min);
        assert!(top > 0.5, "the sliver starts below the block's top ({top})");
        assert!(battery_fill_outline(w, h, r, 0.0).is_empty());
    }

    #[test]
    fn the_battery_block_fills_to_the_level_and_says_the_state_before_the_number() {
        let full = battery_block(&bat(Some(80), false, true, false));
        assert_eq!(full, BatteryBlock { fill: 0.8, number: "80".into(), glyph: Some(L::Plug), tone: BatteryTone::Plain });
        let charging = battery_block(&bat(Some(45), true, true, false));
        assert_eq!((charging.glyph, charging.tone), (Some(L::Zap), BatteryTone::Charging));
        let low = battery_block(&bat(Some(12), false, false, false));
        assert_eq!((low.glyph, low.tone, low.number.as_str()), (Some(L::TriangleAlert), BatteryTone::Critical, "12"));
        assert_eq!(battery_block(&bat(Some(30), false, false, true)).glyph, Some(L::Leaf));
        // all but empty with battery saver on (Windows turns it on by itself): the "!" and not the leaf
        assert_eq!(battery_block(&bat(Some(9), false, false, true)).glyph, Some(L::TriangleAlert));
        // low but not yet red keeps the leaf
        assert_eq!(battery_block(&bat(Some(20), false, false, true)).glyph, Some(L::Leaf));
        // charging at a low level is the bolt
        assert_eq!(battery_block(&bat(Some(11), true, true, false)).glyph, Some(L::Zap));
        let unknown = battery_block(&bat(None, false, true, false));
        assert_eq!((unknown.fill, unknown.number.as_str()), (0.0, ""));
    }

    #[test]
    fn the_battery_tile_says_the_percent_and_what_it_is_doing_in_the_languages_own_order() {
        assert_eq!(battery_text(&bat(Some(63), false, false, false), TR), TileText { title: "Pil".into(), subtitle: "%63".into(), active: false });
        assert_eq!(battery_text(&bat(Some(63), false, false, false), EN), TileText { title: "Battery".into(), subtitle: "63%".into(), active: false });
        assert_eq!(battery_text(&bat(Some(80), true, true, false), TR).subtitle, "%80 · Şarj oluyor");
        assert_eq!(battery_text(&bat(Some(80), true, true, false), EN).subtitle, "80% · Charging");
        assert!(battery_text(&bat(Some(80), true, true, false), TR).active);
        assert_eq!(battery_text(&bat(Some(100), false, true, false), EN).subtitle, "100% · Plugged in");
        assert_eq!(battery_text(&bat(Some(18), false, false, true), TR).subtitle, "%18 · Pil tasarrufu");
        assert_eq!(battery_text(&bat(Some(18), false, false, true), EN).subtitle, "18% · Battery saver");
        assert_eq!(battery_text(&bat(None, false, true, false), TR).subtitle, "Prize takılı");
        assert_eq!(battery_text(&bat(None, false, false, false), TR).subtitle, "");
    }

    #[test]
    fn the_media_card_waits_for_the_next_track() {
        use rf_win::sysstatus::media::MediaSnapshot;
        let none = MediaSnapshot { available: true, ..Default::default() };
        let some = MediaSnapshot { available: true, session: Some(MediaSession { app: "Chrome".into(), title: "Song".into(), artist: "Artist".into(), playing: true, can_previous: true, can_next: true, can_toggle: true, can_seek: true, artwork: None }), ..Default::default() };
        assert!(waits_for_media(true, &none), "the session ended: the next track's comes in a moment");
        assert!(!waits_for_media(true, &some), "the next track is there: shown at once");
        assert!(!waits_for_media(false, &none), "nothing was shown: nothing to keep");
        assert!(!waits_for_media(true, &MediaSnapshot::default()), "no media service");
    }

    #[test]
    fn the_sound_card_and_the_media_card_have_their_lines() {
        let s = AudioSnapshot { available: true, volume: 0.5, device: "Hoparlör".into(), ..Default::default() };
        assert_eq!(sound_device_text(&s, TR), "Hoparlör");
        assert_eq!(sound_device_text(&AudioSnapshot { available: true, ..Default::default() }, TR), "Ses aygıtı");
        assert_eq!(sound_device_text(&AudioSnapshot { available: true, ..Default::default() }, EN), "Sound device");
        let m = MediaSession { app: "Spotify".into(), title: "Şarkı".into(), artist: "Sanatçı".into(), playing: true, can_previous: true, can_next: true, can_toggle: true, can_seek: true, artwork: None };
        assert_eq!(media_lines(&m, TR), ("Spotify".into(), "Şarkı".into(), "Sanatçı".into()));
        let untitled = MediaSession { title: " ".into(), artist: "x".into(), ..m.clone() };
        assert_eq!(media_lines(&untitled, TR), ("Spotify".into(), "Spotify".into(), String::new()));
        let nameless = MediaSession { app: String::new(), title: String::new(), ..m };
        assert_eq!(media_lines(&nameless, TR).1, "Şimdi çalıyor");
        assert_eq!(media_lines(&nameless, EN).1, "Now playing");
    }

    #[test]
    fn every_symbol_follows_its_state() {
        assert_eq!(network_icon(NetworkGlyph::Off), L::WifiOff);
        assert_eq!(network_icon(NetworkGlyph::Ethernet), L::EthernetPort);
        assert_eq!(network_icon(NetworkGlyph::NoInternet), L::GlobeOff, "issue 1325: Windows' globe for no internet");
        let steps: Vec<L> = (0..=3).map(|s| network_icon(NetworkGlyph::WiFi(s))).collect();
        assert_eq!(steps, vec![L::WifiZero, L::WifiLow, L::WifiHigh, L::Wifi]);
        assert_eq!(volume_icon(VolumeGlyph::Muted), L::VolumeX);
        assert_eq!(volume_icon(VolumeGlyph::Unavailable), L::VolumeOff);
        let levels = [VolumeGlyph::Silent, VolumeGlyph::Low, VolumeGlyph::High].map(volume_icon);
        assert_eq!(levels, [L::Volume, L::Volume1, L::Volume2]);
        assert_eq!(bluetooth_icon(&bt(Power::Off, &[])), L::BluetoothOff);
        assert_eq!(bluetooth_icon(&bt(Power::Disabled, &[])), L::BluetoothOff);
        assert_eq!(bluetooth_icon(&bt(Power::On, &[])), L::Bluetooth);
        assert_eq!(bluetooth_icon(&bt(Power::On, &["x"])), L::BluetoothConnected);
        assert_eq!(battery_icon(&bat(Some(5), false, false, false)), L::BatteryWarning);
        assert_eq!(battery_icon(&bat(Some(30), false, false, false)), L::BatteryLow);
        assert_eq!(battery_icon(&bat(Some(50), false, false, false)), L::BatteryMedium);
        assert_eq!(battery_icon(&bat(Some(95), false, false, false)), L::BatteryFull);
        assert_eq!(battery_icon(&bat(Some(5), true, true, false)), L::BatteryCharging, "charging wins over low");
        for percent in [5, 80, 100] {
            assert_eq!(battery_icon(&bat(Some(percent), false, true, false)), L::BatteryPlugged, "in, and not filling: its own picture (issue 6490)");
        }
        assert_eq!(battery_icon(&bat(None, false, false, false)), L::Battery);
    }

    #[test]
    fn the_speaker_flips_the_state_the_previous_click_asked_for_until_windows_has_answered() {
        // nothing pending: flip what the snapshot says
        assert!(mute_target(false, None));
        assert!(!mute_target(true, None));
        // two quick clicks: the first asked for mute and the snapshot still says "not muted"; the second must ask for unmute
        assert!(!mute_target(false, Some((true, 80))));
        // and a third flips again
        assert!(mute_target(false, Some((false, 150))));
        // long after, the snapshot is the truth again (the write may have been refused)
        assert!(mute_target(false, Some((true, MUTE_PENDING_MS))));
        assert!(!mute_target(true, Some((false, MUTE_PENDING_MS + 500))));
    }

    #[test]
    fn the_arrow_keys_move_a_slider_by_one_step_and_shift_or_the_page_keys_by_ten() {
        // a volume with 51 positions (50 parts of 2 %)
        let close = |got: Option<f32>, want: f32| got.is_some_and(|g| (g - want).abs() < 1e-5);
        let parts = slider_parts(51);
        assert_eq!(parts, 50);
        let one = 1.0 / 50.0;
        assert!(close(slider_key(0.5, "right", false, parts), 0.5 + one));
        assert!(close(slider_key(0.5, "up", false, parts), 0.5 + one));
        assert!(close(slider_key(0.5, "left", false, parts), 0.5 - one));
        assert!(close(slider_key(0.5, "down", false, parts), 0.5 - one));
        let ten = 10.0 / 50.0;
        assert!(close(slider_key(0.5, "right", true, parts), 0.5 + ten));
        assert!(close(slider_key(0.5, "pagedown", false, parts), 0.5 - ten));
        assert!(close(slider_key(0.5, "pageup", false, parts), 0.5 + ten));
        assert!(close(slider_key(0.5, "home", false, parts), 0.0));
        assert!(close(slider_key(0.5, "end", false, parts), 1.0));
        // the ends hold
        assert!(close(slider_key(1.0, "right", false, parts), 1.0));
        assert!(close(slider_key(0.0, "left", true, parts), 0.0));
        // other keys are not the slider's
        assert_eq!(slider_key(0.5, "tab", false, parts), None);
        assert_eq!(slider_key(0.5, "a", false, parts), None);
        // an endpoint that did not say how many positions it has is taken in whole percent, like the write does
        assert_eq!(slider_parts(0), 100);
        assert_eq!(slider_parts(1), 100);
        assert_eq!(slider_parts(1000), 100);
        // a coarse endpoint (11 positions) moves by its own step
        assert!(close(slider_key(0.3, "right", false, slider_parts(11)), 0.4));
    }

    #[test]
    fn the_pointer_maps_to_the_slider_the_way_the_thumb_is_placed() {
        // the inverse of liquid::slider_layout: the thumb's centre travels half a resting thumb in from both edges
        let half = crate::liquid::SL_REST_W / 2.0;
        for (left, width) in [(100.0, 240.0), (940.0, 424.0)] {
            assert_eq!(slider_fraction_at(left + half, left, width), 0.0);
            assert_eq!(slider_fraction_at(left + width - half, left, width), 1.0);
            assert_eq!(slider_fraction_at(left - 50.0, left, width), 0.0, "left of the box");
            assert_eq!(slider_fraction_at(left + width + 50.0, left, width), 1.0, "right of the box");
            for frac in [0.0f32, 0.25, 0.5, 0.99, 1.0] {
                let centre = left + crate::liquid::slider_layout(width, frac).centre(false);
                assert!((slider_fraction_at(centre, left, width) - frac).abs() < 1e-4, "{frac}");
            }
        }
        // a box narrower than the thumb does not divide by zero
        assert!(slider_fraction_at(5.0, 0.0, 0.0).is_finite());
    }

    #[test]
    fn volume_chime_plays_at_once_past_cooldown_and_defers_rapid_steps() {
        assert_eq!(volume_chime_delay(None), None);
        assert_eq!(volume_chime_delay(Some(0)), Some(VOLUME_CHIME_COOLDOWN_MS));
        assert_eq!(volume_chime_delay(Some(50)), Some(VOLUME_CHIME_COOLDOWN_MS - 50));
        assert_eq!(volume_chime_delay(Some(VOLUME_CHIME_COOLDOWN_MS - 1)), Some(1));
        assert_eq!(volume_chime_delay(Some(VOLUME_CHIME_COOLDOWN_MS)), None);
        assert_eq!(volume_chime_delay(Some(VOLUME_CHIME_COOLDOWN_MS + 500)), None);
    }

    #[test]
    fn every_turkish_text_the_model_uses_has_an_english_pair() {
        // (tr_en panics on a missing pair; this walks every state)
        for link in [Link::Disconnected, Link::Ethernet, Link::WiFi { name: "a".into(), bars: 4 }, Link::Cellular, Link::Other] {
            for reach in [Reach::None, Reach::Local, Reach::SignIn, Reach::Internet] {
                let _ = network_text(&net(link.clone(), reach), EN);
                let _ = network_rows(&net(link.clone(), reach), EN);
            }
        }
        for p in [Power::Off, Power::On, Power::Disabled] {
            let _ = bluetooth_text(&bt(p, &[]), EN);
        }
        for (c, a, s) in [(false, false, false), (true, true, false), (false, true, false), (false, false, true)] {
            let _ = battery_text(&bat(Some(40), c, a, s), EN);
        }
        for bars in 0..=5 {
            let _ = signal_word(bars, EN);
        }
        let _ = sound_device_text(&AudioSnapshot::default(), EN);
        let _ = media_lines(&MediaSession { app: String::new(), title: String::new(), artist: String::new(), playing: false, can_previous: false, can_next: false, can_toggle: false, can_seek: false, artwork: None }, EN);
        for power in [None, Some(PowerMode::Efficiency), Some(PowerMode::Balanced), Some(PowerMode::Performance)] {
            for saver in [false, true] {
                for q in Quick::ALL {
                    let _ = quick_subtitle(q, &QuickState { power, saver, focus: saver, ..QuickState::default() }, EN);
                }
            }
        }
        for i in Item::all() {
            let _ = i.name(EN);
        }
    }
}

#[cfg(test)]
mod arrangement_tests {
    use super::*;

    fn list(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    const ALL_TILES: [Tile; 4] = [Tile::Wifi, Tile::Bluetooth, Tile::Network, Tile::Battery];
    const W: fn(Tile) -> Item = Item::Tile;

    fn size_in(a: &[(Item, Size)], i: Item) -> Size {
        a.iter().find(|(x, _)| *x == i).unwrap().1
    }

    #[test]
    fn nothing_arranged_is_the_panels_own_order_and_plan() {
        let a = arrangement(&[], &ALL_TILES);
        assert_eq!(a.len(), Item::all().len());
        assert_eq!(a.iter().map(|(i, _)| *i).collect::<Vec<_>>(), Item::all());
        assert!(a.iter().all(|(i, s)| *s == i.default_size()));
        // the plan of everything is the panel's own sections, two tiles of two cells to a row, the quick buttons in the bottom row
        let p = plan(&a, &|_| true, &|_| true, 2);
        let own = Shown { in_use: true, tiles: 4, media: true, sound: true, brightness: 2, ..Default::default() };
        assert_eq!(p.sections, base(&own));
        assert_eq!(p.runs, vec![vec![Row(vec![(W(Tile::Wifi), 2), (W(Tile::Bluetooth), 2)]), Row(vec![(W(Tile::Network), 2), (W(Tile::Battery), 2)])]]);
        assert_eq!(p.bottom, Quick::ALL);
    }

    #[test]
    fn the_last_of_an_odd_number_of_tiles_takes_its_row_until_something_is_arranged() {
        let machine = [Tile::Wifi, Tile::Bluetooth, Tile::Network];
        let a = arrangement(&[], &machine);
        assert_eq!(size_in(&a, W(Tile::Network)), Size::Cells(4));
        let p = plan(&a, &|i| !matches!(i, Item::Tile(Tile::Battery) | Item::Media | Item::InUse), &|_| false, 1);
        assert_eq!(p.sections, base(&Shown { tiles: 3, sound: true, brightness: 1, ..Default::default() }));
        assert_eq!(p.runs[0][1], Row(vec![(W(Tile::Network), 4)]));
        // once arranged, the sizes are the user's
        let b = arrangement(&list(&["wifi"]), &machine);
        assert_eq!(size_in(&b, W(Tile::Network)), Size::Cells(2));
    }

    #[test]
    fn a_pc_without_wifi_keeps_the_network_first_until_it_is_moved() {
        let machine = [Tile::Network, Tile::Bluetooth];
        let a = arrangement(&[], &machine);
        let tiles: Vec<Item> = a.iter().map(|(i, _)| *i).filter(|i| matches!(i, Item::Tile(_))).collect();
        assert_eq!(tiles[..2], [W(Tile::Network), W(Tile::Bluetooth)]);
    }

    #[test]
    fn the_saved_list_gives_the_order_and_the_sizes_and_new_items_find_their_place() {
        let a = arrangement(&list(&["media:tall", "wifi:w3", "quick.focus:w1", "sound"]), &ALL_TILES);
        let keys: Vec<&str> = a.iter().map(|(i, _)| i.key()).collect();
        let at = |k: &str| keys.iter().position(|x| *x == k).unwrap();
        // the line was not named and has nothing before it in the panel's own order: it stays first
        assert_eq!(keys[..3], ["inuse", "media", "wifi"]);
        assert!(at("wifi") < at("quick.focus") && at("quick.focus") < at("sound"));
        assert_eq!(size_in(&a, Item::Media), Size::Tall);
        assert_eq!(size_in(&a, W(Tile::Wifi)), Size::Cells(3));
        assert_eq!(size_in(&a, Item::Quick(Quick::Focus)), Size::Cells(1));
        // bluetooth was not named: it comes right after wifi, as in the panel's own order
        assert_eq!(at("bluetooth"), at("wifi") + 1);
        assert_eq!(a.len(), Item::all().len());
        // unknown names, repeats and sizes an item cannot be are passed over
        let b = arrangement(&list(&["nonsense", "wifi:w1", "wifi:w4", "inuse:tall", "media:w9"]), &ALL_TILES);
        assert_eq!(size_in(&b, W(Tile::Wifi)), Size::Cells(2));
        assert_eq!(size_in(&b, Item::InUse), Size::Cells(4));
        assert_eq!(size_in(&b, Item::Media), Size::Cells(4));
        assert_eq!(b.len(), Item::all().len());
        // the names an arrangement saved before the grid had four cells still read: half a row and the whole row, a tall card
        let old = arrangement(&list(&["wifi:large", "bluetooth:normal", "quick.airplane:normal", "media:large"]), &ALL_TILES);
        assert_eq!(size_in(&old, W(Tile::Wifi)), Size::Cells(4));
        assert_eq!(size_in(&old, W(Tile::Bluetooth)), Size::Cells(2));
        assert_eq!(size_in(&old, Item::Quick(Quick::Airplane)), Size::Cells(2));
        assert_eq!(size_in(&old, Item::Media), Size::Tall);
    }

    #[test]
    fn what_is_saved_reads_back_as_the_same_arrangement() {
        let a = resized(&moved(&arrangement(&[], &ALL_TILES), Item::Media, Item::InUse), Item::Quick(Quick::Airplane));
        let a = with_size(&a, Item::Sound, Size::Tall);
        let saved = saved_form(&a);
        assert!(saved.contains(&"quick.airplane:w1".to_string()));
        assert!(saved.contains(&"sound:tall".to_string()));
        assert!(saved.contains(&"wifi".to_string()), "a usual size is saved as the name alone");
        assert_eq!(arrangement(&saved, &ALL_TILES), a);
    }

    #[test]
    fn a_dragged_item_lands_after_one_below_it_and_before_one_above_it() {
        let a = arrangement(&[], &ALL_TILES);
        let order = |v: &[(Item, Size)]| v.iter().take(4).map(|(i, _)| i.key()).collect::<Vec<_>>();
        assert_eq!(order(&a), ["inuse", "wifi", "bluetooth", "network"]);
        assert_eq!(order(&moved(&a, Item::InUse, W(Tile::Bluetooth))), ["wifi", "bluetooth", "inuse", "network"]);
        assert_eq!(order(&moved(&a, W(Tile::Network), W(Tile::Wifi))), ["inuse", "network", "wifi", "bluetooth"]);
        assert_eq!(moved(&a, Item::Media, Item::Media), a);
    }

    #[test]
    fn a_quick_button_dropped_on_the_bottom_row_goes_there_round_and_one_dragged_out_of_it_joins_the_grid() {
        let a = with_size(&arrangement(&[], &ALL_TILES), Item::Quick(Quick::Airplane), Size::Cells(2));
        let (airplane, dark, cast) = (Item::Quick(Quick::Airplane), Item::Quick(Quick::Dark), Item::Quick(Quick::Cast));
        // onto a round button: round, in that button's place
        let b = dropped(&a, airplane, Some(dark), true);
        assert_eq!(size_in(&b, airplane), Size::Small);
        let p = plan(&b, &|_| true, &|_| true, 1);
        assert_eq!(p.bottom[0], Quick::Airplane, "it stands where the button it was dropped on stood");
        // past the last round button: the last of them
        let c = dropped(&a, airplane, None, true);
        assert_eq!(size_in(&c, airplane), Size::Small);
        assert_eq!(*plan(&c, &|_| true, &|_| true, 1).bottom.last().unwrap(), Quick::Airplane);
        // a round button dragged onto a tile: one cell of the grid, where the tile was
        let d = dropped(&b, cast, Some(W(Tile::Wifi)), false);
        assert_eq!(size_in(&d, cast), Size::Cells(1));
        assert_eq!(plan(&d, &|_| true, &|_| true, 1).runs[0][0].0[0], (cast, 1));
        // a tile dropped on the bottom row stays as it was; a tile dropped on a tile just moves
        assert_eq!(dropped(&a, W(Tile::Wifi), Some(dark), true), a);
        let e = dropped(&a, W(Tile::Network), Some(W(Tile::Wifi)), false);
        assert_eq!(e, moved(&a, W(Tile::Network), W(Tile::Wifi)));
    }

    #[test]
    fn sizes_go_round_and_each_item_has_its_own() {
        let dark = Item::Quick(Quick::Dark);
        assert_eq!(dark.next_size(Size::Small), Size::Cells(1));
        assert_eq!(dark.next_size(Size::Cells(4)), Size::Small);
        assert_eq!(W(Tile::Wifi).next_size(Size::Cells(2)), Size::Cells(3));
        assert_eq!(Item::InUse.next_size(Size::Cells(4)), Size::Cells(4));
        for i in Item::all() {
            assert!(i.sizes().contains(&i.default_size()), "{i:?}");
            assert_eq!(Item::of_key(i.key()), Some(i));
            for s in i.sizes() {
                assert_eq!(Size::of_key(i, &s.key()), Some(*s), "{i:?} {s:?}");
            }
        }
    }

    #[test]
    fn a_grip_snaps_to_the_cells_as_it_is_dragged() {
        let row = 336.0;
        let (wifi, dark, media) = (W(Tile::Wifi), Item::Quick(Quick::Dark), Item::Media);
        // a tile: one cell wider for each cell's width (a quarter of the row) to the right, narrower back, no further either way
        assert_eq!(resized_by(wifi, Size::Cells(2), 30.0, 0.0, row), Size::Cells(2), "a small move snaps back");
        assert_eq!(resized_by(wifi, Size::Cells(2), 90.0, 0.0, row), Size::Cells(3));
        assert_eq!(resized_by(wifi, Size::Cells(2), 170.0, 0.0, row), Size::Cells(4));
        assert_eq!(resized_by(wifi, Size::Cells(2), 400.0, 0.0, row), Size::Cells(4));
        assert_eq!(resized_by(wifi, Size::Cells(4), -90.0, 0.0, row), Size::Cells(3));
        assert_eq!(resized_by(wifi, Size::Cells(2), -400.0, 0.0, row), Size::Cells(2), "a tile is never less than two cells");
        assert_eq!(resized_by(wifi, Size::Cells(2), 0.0, -300.0, row), Size::Cells(2), "up and down do nothing to a tile");
        // a quick button in the grid: one cell is as small as a grip makes it (only a drop on the bottom row makes it round)
        assert_eq!(resized_by(dark, Size::Cells(1), -90.0, 0.0, row), Size::Cells(1));
        assert_eq!(resized_by(dark, Size::Cells(1), -400.0, 0.0, row), Size::Cells(1));
        assert_eq!(resized_by(dark, Size::Cells(1), 90.0, 0.0, row), Size::Cells(2));
        assert_eq!(resized_by(dark, Size::Cells(1), 260.0, 0.0, row), Size::Cells(4));
        // a card: up makes it tall, down short again; sideways does nothing
        assert_eq!(resized_by(media, Size::Cells(4), 0.0, -45.0, row), Size::Tall);
        assert_eq!(resized_by(media, Size::Tall, 0.0, 45.0, row), Size::Cells(4));
        assert_eq!(resized_by(media, Size::Cells(4), 200.0, 0.0, row), Size::Cells(4));
        assert_eq!(resized_by(Item::InUse, Size::Cells(4), 0.0, -200.0, row), Size::Cells(4));
        let a = arrangement(&[], &ALL_TILES);
        assert_eq!(size_in(&with_size(&a, media, Size::Tall), media), Size::Tall);
        assert_eq!(with_size(&a, Item::InUse, Size::Tall), a, "a size the item cannot be is not taken");
    }

    #[test]
    fn tiles_fill_rows_of_four_cells_and_a_card_ends_the_run() {
        let a = vec![
            (W(Tile::Wifi), Size::Cells(2)),
            (Item::Quick(Quick::Focus), Size::Cells(1)),
            (Item::Quick(Quick::NightLight), Size::Cells(1)),
            (W(Tile::Bluetooth), Size::Cells(3)),
            (Item::Quick(Quick::Airplane), Size::Cells(2)),
            (Item::Media, Size::Tall),
            (W(Tile::Network), Size::Cells(4)),
            (Item::Quick(Quick::Dark), Size::Small),
            (Item::Sound, Size::Tall),
            (Item::Brightness, Size::Tall),
        ];
        let p = plan(&a, &|_| true, &|i| i != Item::Brightness, 3);
        assert_eq!(p.sections, vec![Section::Tiles(3, 0), Section::Media(true), Section::Tiles(1, 1), Section::Sound(true), Section::Brightness(3, false)]);
        assert_eq!(
            p.runs[0],
            vec![
                Row(vec![(W(Tile::Wifi), 2), (Item::Quick(Quick::Focus), 1), (Item::Quick(Quick::NightLight), 1)]),
                // three cells and then two: the two do not fit beside the three, and start the next row
                Row(vec![(W(Tile::Bluetooth), 3)]),
                Row(vec![(Item::Quick(Quick::Airplane), 2)]),
            ]
        );
        assert_eq!(p.runs[1], vec![Row(vec![(W(Tile::Network), 4)])]);
        assert_eq!(p.bottom, [Quick::Dark]);
        assert_eq!(p.run_of(W(Tile::Network)), Some(1));
        assert_eq!(p.run_of(Item::Media), None);
        // what is not there is left out, and the rows close up
        let p = plan(&a, &|i| i != W(Tile::Wifi), &|_| true, 3);
        assert_eq!(p.runs[0][0], Row(vec![(Item::Quick(Quick::Focus), 1), (Item::Quick(Quick::NightLight), 1)]));
    }

    #[test]
    fn a_tiles_list_opens_under_its_own_run_and_tall_cards_are_taller() {
        let a = vec![(W(Tile::Wifi), Size::Cells(2)), (Item::Media, Size::Tall), (W(Tile::Bluetooth), Size::Cells(2)), (Item::Sound, Size::Cells(4))];
        let p = plan(&a, &|_| true, &|_| true, 1);
        let order = Some(Order::of(&p.sections));
        let shown = Shown { tiles: 2, media: true, sound: true, order, ..Default::default() };
        // bluetooth's list opens under the second run, over the sound card only
        let l = layout(&Shown { detail: Some((Detail::Bluetooth, 3)), detail_run: p.run_of(W(Tile::Bluetooth)).unwrap(), ..shown });
        assert_eq!(l.before, vec![Section::Tiles(1, 0), Section::Media(true), Section::Tiles(1, 1)]);
        assert_eq!(l.area.unwrap().covered, vec![Section::Sound(false)]);
        // wifi's under the first, over the rest
        let l = layout(&Shown { detail: Some((Detail::Wifi, 3)), detail_run: 0, ..shown });
        assert_eq!(l.area.unwrap().covered, vec![Section::Media(true), Section::Tiles(1, 1), Section::Sound(false)]);
        // the outputs over everything above the sound card
        let l = layout(&Shown { detail: Some((Detail::Outputs, 3)), ..shown });
        assert_eq!(l.after, vec![Section::Sound(false), Section::Bottom]);
        assert!(section_height(&Section::Media(true)) > section_height(&Section::Media(false)));
        assert!(section_height(&Section::Sound(true)) > section_height(&Section::Sound(false)));
        assert!(section_height(&Section::Brightness(3, true)) > section_height(&Section::Brightness(2, true)));
        assert_eq!(height(&shown), 2.0 * PAD + 2.0 * TILE_H + MEDIA_TALL_H + SOUND_H + BOTTOM_H + 4.0 * GAP);
    }
}

#[cfg(test)]
mod mixer_tests {
    use super::{Detail, detail_rows, mixer_rows, mixer_set, mixer_slot};

    /// The mixer opens from the sound card like the lists of devices, and its rows are the devices' sections.
    #[test]
    fn the_mixer_is_a_detail_of_its_own_above_the_sound_card() {
        assert!(Detail::Mixer.upwards());
        assert_eq!(detail_rows(Detail::Mixer, None, None, None, None, None), 0, "its rows are counted by the panel, which holds the programs");
        assert_eq!(mixer_rows(&[]), 2, "no device read yet: a line that says so, and the way to Windows' page");
        assert_eq!(mixer_rows(&[0]), 3, "a device nothing plays on: its name and its own slider");
        assert_eq!(mixer_rows(&[5]), 8);
        assert_eq!(mixer_rows(&[2, 0, 1]), 4 + 2 + 3 + 1, "the heads of the sections are rows too, so the panel scrolls in time");
    }

    #[test]
    fn a_mixer_slider_is_a_device_s_own_or_one_of_its_programs() {
        let apps = [2, 0, 1];
        let all: Vec<_> = (0..7).map(|s| mixer_slot(&apps, s)).collect();
        assert_eq!(all, [Some((0, None)), Some((0, Some(0))), Some((0, Some(1))), Some((1, None)), Some((2, None)), Some((2, Some(0))), None]);
        assert_eq!(mixer_slot(&[], 0), None);
        assert_eq!(mixer_slot(&[0], 1), None);
    }

    /// A program's level set in the mixer stays when the next program's slider is moved, and a slider moved again has its newest.
    #[test]
    fn a_level_set_in_the_mixer_stays_when_the_next_slider_is_moved() {
        let mut set = Vec::new();
        mixer_set(&mut set, "first", 0.4);
        mixer_set(&mut set, "second", 0.7);
        mixer_set(&mut set, "second", 0.6);
        assert_eq!(set, [("first", 0.4), ("second", 0.6)]);
    }
}

#[cfg(test)]
mod battery_tone_tests {
    use super::{BatteryTone, battery_tone};
    use rf_win::sysstatus::power::BatterySnapshot;

    fn b(percent: u8, charging: bool, on_ac: bool) -> BatterySnapshot {
        BatterySnapshot { present: true, percent: Some(percent), charging, on_ac, ..Default::default() }
    }

    /// A user on Discord (2026-12-05): the white icon gave no warning before the laptop ran out.
    #[test]
    fn the_battery_turns_orange_then_red_only_on_the_battery() {
        assert_eq!(battery_tone(&b(80, false, false)), BatteryTone::Plain);
        assert_eq!(battery_tone(&b(25, false, false)), BatteryTone::Low);
        assert_eq!(battery_tone(&b(15, false, false)), BatteryTone::Critical);
        assert_eq!(battery_tone(&b(10, true, true)), BatteryTone::Charging, "charging wins over low");
        assert_eq!(battery_tone(&b(10, false, true)), BatteryTone::Plain, "plugged in but not charging: not a warning");
        assert_eq!(battery_tone(&BatterySnapshot { present: true, ..Default::default() }), BatteryTone::Plain, "no reading");
    }
}

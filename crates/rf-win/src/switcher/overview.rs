//! Where everything goes in the task view. Pure arithmetic in device px: the windows of the desktop shown, in rows, as large as
//! they fit and each in its own proportions, and under them a strip with one tile for each virtual desktop and one for a new one.
//! The view draws at these places and DWM draws the live pictures at the same ones.

use super::chord::Dir;
use crate::dock::layout::{Rect, px};

/// Logical px. Free space round the whole view.
const MARGIN: f32 = 48.0;
const GAP: f32 = 24.0;
/// Inside a card or a tile, round its picture.
const PAD: f32 = 8.0;
/// A card's row with the icon, the title and the close button.
const TITLE_H: f32 = 28.0;
const MAX_PICTURE_H: f32 = 340.0;
const MIN_PICTURE_H: f32 = 72.0;
/// A tall window's card is still this wide, for its title.
const MIN_PICTURE_W: f32 = 150.0;
const TILE_PICTURE_W: f32 = 184.0;
const TILE_GAP: f32 = 8.0;
/// A tile's row with the desktop's name.
const LABEL_H: f32 = 24.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Overview {
    /// The view's place on the screen: the monitor's work area.
    pub window: Rect,
    /// Device px per logical px.
    pub scale: f32,
    /// One card for each window that fits, client coordinates.
    pub cards: Vec<Rect>,
    /// One tile for each desktop, then the one for a new desktop. Empty without desktops.
    pub tiles: Vec<Rect>,
    /// The room of the cards.
    pub area: Rect,
    pad: i32,
    title: i32,
    label: i32,
}

/// The layout for windows of the sizes `shapes` and `desks` desktops (0: no strip) in `work` at `scale`; `screen` is the whole
/// monitor, whose proportions the tiles take.
pub fn plan(shapes: &[(i32, i32)], desks: usize, work: Rect, screen: Rect, scale: f32) -> Overview {
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let (w, h) = (work.width() as f32 / scale, work.height() as f32 / scale);
    let to_px = |r: [f32; 4]| Rect::new(px(r[0], scale), px(r[1], scale), px(r[2], scale), px(r[3], scale));

    // ---- the strip
    let mut tiles = Vec::new();
    let mut bottom = h - MARGIN;
    if desks > 0 {
        let n = (desks + 1) as f32;
        let fits = (w - MARGIN - (n - 1.0) * TILE_GAP) / n - 2.0 * PAD;
        let picture_w = fits.clamp(24.0, TILE_PICTURE_W);
        let ratio = screen.height().max(1) as f32 / screen.width().max(1) as f32;
        let picture_h = picture_w * ratio.clamp(0.3, 1.0);
        let (tile_w, tile_h) = (picture_w + 2.0 * PAD, picture_h + LABEL_H + 2.0 * PAD);
        let top = h - MARGIN / 2.0 - tile_h;
        let mut left = (w - (n * tile_w + (n - 1.0) * TILE_GAP)) / 2.0;
        for _ in 0..=desks {
            tiles.push(to_px([left, top, left + tile_w, top + tile_h]));
            left += tile_w + TILE_GAP;
        }
        bottom = top - GAP;
    }

    // ---- the cards
    let (area_left, area_top) = (MARGIN, MARGIN);
    let area_w = (w - 2.0 * MARGIN).max(MIN_PICTURE_W);
    let area_h = (bottom - area_top).max(MIN_PICTURE_H);
    let width_of = |shape: (i32, i32), picture_h: f32| {
        let ratio = shape.0.max(1) as f32 / shape.1.max(1) as f32;
        (ratio.clamp(0.5, 2.4) * picture_h).max(MIN_PICTURE_W).min(area_w - 2.0 * PAD) + 2.0 * PAD
    };
    let rows_at = |picture_h: f32| {
        let mut rows: Vec<(Vec<f32>, f32)> = Vec::new();
        for &shape in shapes {
            let cw = width_of(shape, picture_h);
            match rows.last_mut() {
                Some((row, used)) if *used + GAP + cw <= area_w => {
                    row.push(cw);
                    *used += GAP + cw;
                }
                _ => rows.push((vec![cw], cw)),
            }
        }
        rows
    };
    let card_h = |picture_h: f32| picture_h + TITLE_H + 2.0 * PAD;
    let height = |rows: usize, picture_h: f32| rows as f32 * card_h(picture_h) + rows.saturating_sub(1) as f32 * GAP;
    let (mut low, mut high) = (MIN_PICTURE_H, MAX_PICTURE_H);
    if height(rows_at(high).len(), high) <= area_h {
        low = high;
    }
    // (taller pictures are wider, so never fewer rows: halving finds the tallest that fits)
    for _ in 0..24 {
        let mid = (low + high) / 2.0;
        if height(rows_at(mid).len(), mid) <= area_h {
            low = mid;
        } else {
            high = mid;
        }
    }
    let picture_h = low;
    let mut rows = rows_at(picture_h);
    // (more windows than even the smallest cards hold: the least recently used are left out)
    while rows.len() > 1 && height(rows.len(), picture_h) > area_h {
        rows.pop();
    }
    let mut cards = Vec::new();
    let mut top = area_top + ((area_h - height(rows.len(), picture_h)) / 2.0).max(0.0);
    for (row, used) in &rows {
        let mut left = area_left + (area_w - used) / 2.0;
        for &cw in row {
            cards.push(to_px([left, top, left + cw, top + card_h(picture_h)]));
            left += cw + GAP;
        }
        top += card_h(picture_h) + GAP;
    }
    Overview {
        window: work,
        scale,
        cards,
        tiles,
        area: to_px([area_left, area_top, area_left + area_w, area_top + area_h]),
        pad: px(PAD, scale),
        title: px(TITLE_H, scale),
        label: px(LABEL_H, scale),
    }
}

impl Overview {
    /// The title row of card `i`.
    pub fn title(&self, i: usize) -> Rect {
        self.title_in(self.cards[i])
    }

    /// The box of card `i`'s live picture.
    pub fn picture(&self, i: usize) -> Rect {
        self.picture_in(self.cards[i])
    }

    /// The title row of a card standing at `card` (on its way somewhere).
    pub fn title_in(&self, card: Rect) -> Rect {
        head(card, self.pad, self.title)
    }

    /// The picture's box of a card standing at `card`.
    pub fn picture_in(&self, card: Rect) -> Rect {
        body(card, self.pad, self.title)
    }

    /// The top of the desktops' row, when there is one.
    pub fn strip_top(&self) -> Option<i32> {
        self.tiles.first().map(|t| t.top)
    }

    /// The name row of tile `i`.
    pub fn tile_title(&self, i: usize) -> Rect {
        head(self.tiles[i], self.pad, self.label)
    }

    /// The small screen of tile `i`.
    pub fn tile_picture(&self, i: usize) -> Rect {
        body(self.tiles[i], self.pad, self.label)
    }

    /// Where a window at `window` of the monitor `screen` (both screen coordinates) stands on the small screen of tile `i`.
    pub fn miniature(&self, i: usize, screen: Rect, window: Rect) -> Option<Rect> {
        let to = self.tile_picture(i);
        let kx = to.width() as f32 / screen.width().max(1) as f32;
        let ky = to.height() as f32 / screen.height().max(1) as f32;
        let x = |v: i32| (to.left + ((v - screen.left) as f32 * kx).round() as i32).clamp(to.left, to.right);
        let y = |v: i32| (to.top + ((v - screen.top) as f32 * ky).round() as i32).clamp(to.top, to.bottom);
        let r = Rect::new(x(window.left), y(window.top), x(window.right), y(window.bottom));
        (r.width() > 2 && r.height() > 2).then_some(r)
    }

    pub fn tile_at(&self, x: i32, y: i32) -> Option<usize> {
        self.tiles.iter().position(|t| t.contains(x, y))
    }
}

// ---------------------------------------------------------------- motion

/// How far along a motion is at `t` (0 to 1 of its time): fast at first, coming to rest gently.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// From `a` to `b`, `t` of the way.
pub fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// A rectangle from `a` to `b`, `t` of the way, edge by edge.
pub fn mix_rect(a: Rect, b: Rect, t: f32) -> Rect {
    let e = |x: i32, y: i32| mix(x as f32, y as f32, t).round() as i32;
    Rect::new(e(a.left, b.left), e(a.top, b.top), e(a.right, b.right), e(a.bottom, b.bottom))
}

/// `r` made `k` times as large about its middle.
pub fn scaled(r: Rect, k: f32) -> Rect {
    let (cx, cy) = ((r.left + r.right) as f32 / 2.0, (r.top + r.bottom) as f32 / 2.0);
    let (w, h) = (r.width() as f32 * k / 2.0, r.height() as f32 * k / 2.0);
    Rect::new((cx - w).round() as i32, (cy - h).round() as i32, (cx + w).round() as i32, (cy + h).round() as i32)
}

/// How much of its size a dragged picture keeps with the pointer at height `y`: all of it until `reach` above the desktops' row,
/// then less and less, down to `small` over the row (as Windows' own shrinks a window dragged towards a desktop).
pub fn ghost_share(y: i32, strip_top: Option<i32>, reach: i32, small: f32) -> f32 {
    let Some(top) = strip_top else { return 1.0 };
    let near = ((y - (top - reach)) as f32 / reach.max(1) as f32).clamp(0.0, 1.0);
    mix(1.0, small, near)
}

fn head(r: Rect, pad: i32, h: i32) -> Rect {
    Rect::new(r.left + pad, r.top + pad, r.right - pad, r.top + pad + h)
}

fn body(r: Rect, pad: i32, h: i32) -> Rect {
    Rect::new(r.left + pad, r.top + pad + h, r.right - pad, r.bottom - pad)
}

/// The card an arrow key goes to from `from`: left and right step through the cards, up and down go to the nearest card of the
/// next row. Both wrap.
pub fn neighbour(cards: &[Rect], from: usize, dir: Dir) -> usize {
    let n = cards.len();
    if n == 0 {
        return 0;
    }
    let from = from.min(n - 1);
    match dir {
        Dir::Left => (from + n - 1) % n,
        Dir::Right => (from + 1) % n,
        Dir::Up | Dir::Down => {
            let mut rows: Vec<i32> = cards.iter().map(|c| c.top).collect();
            rows.dedup();
            let row = rows.iter().position(|&t| t == cards[from].top).unwrap_or(0);
            let step = if dir == Dir::Down { 1 } else { rows.len() - 1 };
            let to = rows[(row + step) % rows.len()];
            let middle = |c: &Rect| c.left + c.right;
            (0..n).filter(|&i| cards[i].top == to).min_by_key(|&i| (middle(&cards[i]) - middle(&cards[from])).abs()).unwrap_or(from)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Rect = Rect::new(0, 0, 1920, 1032);
    const SCREEN: Rect = Rect::new(0, 0, 1920, 1080);
    const WIDE: (i32, i32) = (1920, 1032);

    fn apart(a: &Rect, b: &Rect) -> bool {
        a.right <= b.left || b.right <= a.left || a.bottom <= b.top || b.bottom <= a.top
    }

    #[test]
    fn cards_stay_apart_above_the_strip_and_on_the_screen() {
        for n in [1, 2, 3, 5, 9, 17, 40] {
            for desks in [0, 1, 7] {
                let l = plan(&vec![WIDE; n], desks, WORK, SCREEN, 1.0);
                assert_eq!(l.cards.len(), n, "{n} windows, {desks} desktops");
                assert_eq!(l.tiles.len(), if desks == 0 { 0 } else { desks + 1 });
                let client = Rect::new(0, 0, 1920, 1032);
                for (i, a) in l.cards.iter().enumerate() {
                    assert!(client.covers(a), "card {i} of {n}: {a:?}");
                    assert!(l.cards[i + 1..].iter().all(|b| apart(a, b)), "card {i} of {n} overlaps");
                    assert!(l.tiles.iter().all(|t| apart(a, t)), "card {i} of {n} under the strip");
                }
                for t in &l.tiles {
                    assert!(client.covers(t), "{t:?}");
                }
            }
        }
    }

    #[test]
    fn a_window_keeps_its_proportions_and_fewer_windows_are_larger() {
        let one = plan(&[WIDE], 3, WORK, SCREEN, 1.0);
        let p = one.picture(0);
        assert!((p.width() as f32 / p.height() as f32 - 1920.0 / 1032.0).abs() < 0.03, "{p:?}");
        let many = plan(&vec![WIDE; 12], 3, WORK, SCREEN, 1.0);
        assert!(many.picture(0).height() < p.height());
        assert!(one.title(0).bottom <= p.top, "the title is above the picture, which DWM draws over everything");
    }

    #[test]
    fn a_tall_window_still_has_room_for_its_title() {
        let l = plan(&[(300, 1400)], 0, WORK, SCREEN, 1.0);
        assert!(l.picture(0).width() >= MIN_PICTURE_W as i32);
    }

    #[test]
    fn more_windows_than_fit_leave_the_last_ones_out() {
        let l = plan(&vec![WIDE; 400], 1, WORK, SCREEN, 1.0);
        assert!(!l.cards.is_empty() && l.cards.len() < 400, "{}", l.cards.len());
        assert!(l.cards.iter().all(|c| c.bottom <= l.area.bottom + 1));
    }

    #[test]
    fn many_desktops_on_a_narrow_screen_stay_on_it() {
        let work = Rect::new(0, 0, 1280, 680);
        let l = plan(&[WIDE], 16, work, work, 1.0);
        assert!(l.tiles.first().is_some_and(|t| t.left >= 0) && l.tiles.last().is_some_and(|t| t.right <= 1280), "{:?}", l.tiles);
    }

    #[test]
    fn a_window_is_small_on_its_desktops_tile_where_it_is_on_the_screen() {
        let l = plan(&[], 2, WORK, SCREEN, 1.0);
        let tile = l.tile_picture(1);
        let all = l.miniature(1, SCREEN, SCREEN).unwrap();
        assert_eq!(all, tile);
        let right_half = l.miniature(1, SCREEN, Rect::new(960, 0, 1920, 1080)).unwrap();
        assert!(right_half.left > tile.left && right_half.right == tile.right);
        assert_eq!(l.miniature(1, SCREEN, Rect::new(5000, 0, 6000, 500)), None, "on another monitor");
    }

    #[test]
    fn a_tile_is_found_by_the_point_in_it() {
        let l = plan(&[WIDE], 3, WORK, SCREEN, 1.0);
        let t = l.tiles[2];
        assert_eq!(l.tile_at(t.left + 1, t.top + 1), Some(2));
        assert_eq!(l.tile_at(0, 0), None);
    }

    #[test]
    fn the_arrows_step_along_and_between_rows() {
        // two rows: three cards above, two centred below
        let cards = [
            Rect::new(0, 0, 100, 100),
            Rect::new(110, 0, 210, 100),
            Rect::new(220, 0, 320, 100),
            Rect::new(55, 110, 155, 210),
            Rect::new(165, 110, 265, 210),
        ];
        assert_eq!(neighbour(&cards, 4, Dir::Right), 0);
        assert_eq!(neighbour(&cards, 0, Dir::Left), 4);
        assert_eq!(neighbour(&cards, 2, Dir::Down), 4);
        assert_eq!(neighbour(&cards, 0, Dir::Down), 3);
        assert_eq!(neighbour(&cards, 3, Dir::Down), 0, "from the last row round to the first");
        assert_eq!(neighbour(&cards, 4, Dir::Up), 1);
        assert_eq!(neighbour(&[], 3, Dir::Up), 0);
    }

    #[test]
    fn a_motion_starts_fast_and_comes_to_rest_where_it_was_going() {
        assert_eq!((ease_out(0.0), ease_out(1.0), ease_out(-1.0), ease_out(2.0)), (0.0, 1.0, 0.0, 1.0));
        assert!(ease_out(0.5) > 0.5, "more than half the way in half the time");
        let mut last = 0.0;
        for i in 0..=20 {
            let e = ease_out(i as f32 / 20.0);
            assert!(e >= last);
            last = e;
        }
        let (a, b) = (Rect::new(0, 0, 100, 50), Rect::new(200, 100, 400, 300));
        assert_eq!((mix_rect(a, b, 0.0), mix_rect(a, b, 1.0)), (a, b));
        assert_eq!(mix_rect(a, b, 0.5), Rect::new(100, 50, 250, 175));
        let half = scaled(b, 0.5);
        assert_eq!((half.left + half.right, half.top + half.bottom), (b.left + b.right, b.top + b.bottom), "the same middle");
        assert_eq!((half.width(), half.height()), (100, 100));
    }

    #[test]
    fn a_dragged_picture_shrinks_only_near_the_desktops() {
        assert_eq!(ghost_share(100, Some(900), 200, 0.5), 1.0, "far above");
        assert_eq!(ghost_share(700, Some(900), 200, 0.5), 1.0, "where it starts");
        assert_eq!(ghost_share(800, Some(900), 200, 0.5), 0.75);
        assert_eq!(ghost_share(900, Some(900), 200, 0.5), 0.5, "over the row");
        assert_eq!(ghost_share(1000, Some(900), 200, 0.5), 0.5);
        assert_eq!(ghost_share(950, None, 200, 0.5), 1.0, "no desktops, no row");
    }

    #[test]
    fn at_150_percent_the_numbers_scale_once() {
        let l = plan(&[WIDE], 2, Rect::new(0, 0, 2880, 1550), Rect::new(0, 0, 2880, 1620), 1.5);
        assert_eq!(l.title(0).height(), 42);
        assert!(l.cards[0].right <= 2880);
    }
}

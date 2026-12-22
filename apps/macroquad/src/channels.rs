//! Channel selection screen: the grid model, navigation semantics and the
//! globe geometry, ported from the production evidence:
//!
//! * grid composition + navigation: `apps/web/src/ui/channels.ts`
//!   (`carouselGrid`, column-major cells) and `App.tsx` (`moveCol`,
//!   `moveRow`, `select`, `back`);
//! * geometry: `apps/web/src/ui/Carousel.tsx` (globe math) +
//!   `contracts/design-tokens/tokens.json` `layout.carousel` (mirrored in
//!   `tokens::carousel`);
//! * behavior contract: `docs/UI_SPEC.md` §1 and
//!   `docs/UI_REFERENCES/interaction-model.md`.
//!
//! Pure state + math (no rendering), fully unit-tested. Rendering reads
//! only the tweened values, so shots at a given simulation time are exact.
//!
//! PoC decisions (documented, not invented UI):
//! * The PoC has no music library. Production boots on the current
//!   time-of-day channel; for deterministic shots the PoC pins the clock
//!   to 12:00 (`POC_HOUR` → Daytime), which also matches the Now-Playing
//!   backdrop (`assets/bg_day.png`) used since Phase 2.
//! * Production dims and unselects channels with zero tracks. With no
//!   library every channel would be empty, so the PoC treats all entries
//!   as populated (selectable) by default; the empty path (opacity 0.8,
//!   unclickable) is implemented and unit-tested through `set_counts`.

use std::collections::HashMap;

use crate::tokens::carousel as cb;
use crate::tokens::motion;
use crate::tween::{carousel_ease, css_ease_in, css_ease_out};

/// Pinned clock hour for deterministic shots (12:00 → Daytime).
/// Clock hour pinned for deterministic shots (module docs).
#[allow(dead_code)] // used by the unit tests only
pub const POC_HOUR: usize = 12;

/// The 13 classifier channels + 3 utility channels (channels.ts).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Entry {
    Morning,
    Daytime,
    Evening,
    Night,
    Midnight,
    Energetic,
    Mellow,
    Emotional,
    Dance,
    Favourites,
    Shuffle,
    Relax,
    Upbeat,
    Lounge,
    Extreme,
    Newly,
}

impl Entry {
    /// Display name (channels.ts `entryName`).
    pub fn name(self) -> &'static str {
        match self {
            Entry::Shuffle => "Shuffle All",
            Entry::Favourites => "Favourites",
            Entry::Newly => "Newly Added",
            Entry::Morning => "Morning",
            Entry::Daytime => "Daytime",
            Entry::Evening => "Evening",
            Entry::Night => "Night",
            Entry::Midnight => "Midnight",
            Entry::Energetic => "Energetic",
            Entry::Mellow => "Mellow",
            Entry::Emotional => "Emotional",
            Entry::Dance => "Dance",
            Entry::Lounge => "Lounge",
            Entry::Relax => "Relax",
            Entry::Upbeat => "Upbeat",
            Entry::Extreme => "Extreme",
        }
    }

    /// Stable persistence key (the `channel_orders` map in `settings.json`,
    /// see `appcore::order`). These keys are FROZEN: renaming one orphans
    /// any saved play order persisted under the old key.
    pub fn key(self) -> &'static str {
        match self {
            Entry::Morning => "morning",
            Entry::Daytime => "daytime",
            Entry::Evening => "evening",
            Entry::Night => "night",
            Entry::Midnight => "midnight",
            Entry::Energetic => "energetic",
            Entry::Mellow => "mellow",
            Entry::Emotional => "emotional",
            Entry::Dance => "dance",
            Entry::Favourites => "favourites",
            Entry::Shuffle => "shuffle",
            Entry::Relax => "relax",
            Entry::Upbeat => "upbeat",
            Entry::Lounge => "lounge",
            Entry::Extreme => "extreme",
            Entry::Newly => "newly",
        }
    }

    /// Backdrop photo key (scene.ts `PHOTO_MAP`, names under `assets/bg/`).
    pub fn bg_key(self) -> &'static str {
        match self {
            Entry::Morning => "morning",
            Entry::Daytime => "day",
            Entry::Evening => "evening",
            Entry::Night => "night",
            Entry::Midnight => "midnight",
            Entry::Energetic => "energetic",
            Entry::Mellow => "mellow",
            Entry::Emotional => "emotional",
            Entry::Dance => "dance",
            Entry::Favourites => "favorite",
            Entry::Shuffle => "shuffle_all",
            Entry::Relax => "relax",
            Entry::Upbeat => "upbeat",
            Entry::Lounge => "lounge",
            Entry::Extreme => "extreme",
            Entry::Newly => "new_additions",
        }
    }
}

/// Time-of-day channel for an hour (channels.ts `todForHour`).
pub fn tod_for_hour(hour: usize) -> Entry {
    if (5..10).contains(&hour) {
        Entry::Morning
    } else if (10..16).contains(&hour) {
        Entry::Daytime
    } else if (16..19).contains(&hour) {
        Entry::Evening
    } else if hour >= 19 {
        Entry::Night
    } else {
        Entry::Midnight
    }
}

/// One card in the grid: column-major flat order (bottom cell then top
/// cell per column), so ←/→ move ±1 column and ↑/↓ toggle the row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridCell {
    pub entry: Entry,
    pub col: usize,
    pub row: u8, // 0 = bottom, 1 = top
}

/// The channel grid (channels.ts `carouselGrid`, UI_SPEC §1). Top row: the
/// current time-of-day channel (or all five when all-day is on), then
/// Energetic, Mellow, Emotional, Dance, Favourites. Bottom row: Shuffle,
/// Relax, Upbeat, Lounge, Extreme, Newly Added.
///
/// Rows follow the manual channel order with NO row swap (operator
/// correction 2026-12-22): the time-of-day channel sits directly ABOVE
/// Shuffle All in the same column, as in the PSP original — the R-7
/// captures only showed a front-row selection because the playing channel
/// there (Upbeat) naturally lives in the front row.
pub fn carousel_grid(all_day: bool, hour: usize) -> Vec<GridCell> {
    let top: Vec<Entry> = if all_day {
        vec![
            Entry::Morning,
            Entry::Daytime,
            Entry::Evening,
            Entry::Night,
            Entry::Midnight,
            Entry::Energetic,
            Entry::Mellow,
            Entry::Emotional,
            Entry::Dance,
            Entry::Favourites,
        ]
    } else {
        vec![
            tod_for_hour(hour),
            Entry::Energetic,
            Entry::Mellow,
            Entry::Emotional,
            Entry::Dance,
            Entry::Favourites,
        ]
    };
    let bottom: Vec<Entry> = vec![
        Entry::Shuffle,
        Entry::Relax,
        Entry::Upbeat,
        Entry::Lounge,
        Entry::Extreme,
        Entry::Newly,
    ];
    let mut cells = Vec::new();
    for c in 0..top.len().max(bottom.len()) {
        if c < bottom.len() {
            cells.push(GridCell {
                entry: bottom[c],
                col: c,
                row: 0,
            });
        }
        if c < top.len() {
            cells.push(GridCell {
                entry: top[c],
                col: c,
                row: 1,
            });
        }
    }
    cells
}

/// Screen-transition phase of the grid (UI_SPEC §1: enter 0.82→1 + fade,
/// exit the exact reverse; `motion.enterNowPlaying` 240 ms).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Grid fully open, idle.
    On,
    /// Grid animating in (np dimming behind it).
    Entering,
    /// Grid animating out (np un-dimming).
    Exiting,
}

/// Tweened geometry of one tile, in world units (1 = viewport height,
/// origin at the viewport center, y up; x/z scaled by the viewport aspect,
/// exactly like Carousel.tsx's vw/vh CSS units).
#[derive(Debug, Clone, Copy)]
pub struct TileGeom {
    pub entry: Entry,
    /// Grid row (0 = bottom, 1 = top). The renderer keys off `reflect`;
    /// the row is kept for tests and clarity.
    #[allow(dead_code)]
    pub row: u8,
    /// Signed column offset from the selected column (fractional during a
    /// step; drives dimming and the painter's order).
    pub col_off: f32,
    pub center: [f32; 3],
    pub hx: f32,
    pub hy: f32,
    pub yaw: f32, // radians (three.js rotation.y convention)
    pub opacity: f32,
    pub selected: bool,
    /// True when the tile is the bottom-row card whose floor reflection
    /// is drawn (Carousel.tsx renders `.tile-reflect` for row 0 only).
    pub reflect: bool,
}

/// The channel grid screen state.
pub struct ChannelState {
    pub grid: Vec<GridCell>,
    /// Selected cell index (column-major order).
    pub sel: usize,
    /// Globe tween: selected-column position animates from → to.
    col_from: f32,
    col_to: f32,
    col_t0: f64,
    row_from: f32,
    row_to: f32,
    row_t0: f64,
    /// Tile fade-in start per entry (tileIn 300 ms when scrolled into view).
    fade_t0: HashMap<Entry, f64>,
    /// Entries currently inside the render window (selCol ± 3, or the union
    /// of the old and new windows during a step).
    window: Vec<Entry>,
    /// Window the step is heading to; `window` is the UNION of old and new
    /// during the step and collapses to this once the slide ends, so
    /// dropped tiles unmount off-screen instead of popping at the edge
    /// (operator review 2026-12-22).
    window_target: Vec<Entry>,
    win_t0: f64,
    /// Name fade-in start (keyed remount + fadeUp in the reference).
    name_t0: f64,
    /// Screen transition.
    pub phase: Phase,
    phase_t0: f64,
    /// Track counts per entry (production `counts`): 0 = dimmed +
    /// unselectable. PoC default: all populated.
    counts: HashMap<Entry, usize>,
}

impl ChannelState {
    pub fn new(all_day: bool, hour: usize) -> Self {
        let grid = carousel_grid(all_day, hour);
        // Production boots on the current time-of-day channel when it has
        // tracks, else the first populated entry (App.tsx boot effect).
        let sel = grid
            .iter()
            .position(|c| c.entry == tod_for_hour(hour))
            .unwrap_or(0);
        let window: Vec<Entry> = visible_window(&grid, col_of(&grid, sel) as i64);
        let window_target = window.clone();
        let sel_col = col_of(&grid, sel);
        let sel_row = grid[sel].row as f32;
        Self {
            grid,
            sel,
            col_from: sel_col,
            col_to: sel_col,
            col_t0: -motion::CAROUSEL_STEP_MS,
            row_from: sel_row,
            row_to: sel_row,
            row_t0: -motion::CAROUSEL_STEP_MS,
            fade_t0: window.iter().map(|e| (*e, -motion::TILE_IN_MS)).collect(),
            window,
            window_target,
            win_t0: -motion::CAROUSEL_STEP_MS,
            name_t0: -motion::CAROUSEL_STEP_MS,
            phase: Phase::On,
            phase_t0: -motion::ENTER_NP_MS,
            counts: HashMap::new(),
        }
    }

    /// Override track counts (empty-channel path; see module docs).
    /// Used by the unit tests; the interactive PoC treats every channel
    /// as populated (no library).
    #[allow(dead_code)]
    pub fn set_counts(&mut self, counts: HashMap<Entry, usize>) {
        self.counts = counts;
    }

    pub fn is_empty(&self, e: Entry) -> bool {
        self.counts.get(&e).copied().unwrap_or(1) == 0
    }

    pub fn selected_cell(&self) -> GridCell {
        self.grid[self.sel.min(self.grid.len() - 1)]
    }

    pub fn selected_entry(&self) -> Entry {
        self.selected_cell().entry
    }

    // ---- navigation (App.tsx moveCol / moveRow) ----

    /// ←/→: step one column, keeping the row when that column has one;
    /// no wraparound (clamped at the grid ends).
    pub fn move_col(&mut self, d: i32, now: f64) {
        let cur = self.selected_cell();
        let target = cur.col as i64 + d as i64;
        let same = self
            .grid
            .iter()
            .position(|c| c.col as i64 == target && c.row == cur.row);
        let any = self.grid.iter().position(|c| c.col as i64 == target);
        let next = match (same, any) {
            (Some(i), _) => Some(i),
            (None, Some(i)) => Some(i),
            _ => None,
        };
        if let Some(i) = next {
            self.set_sel(i, now);
        }
    }

    /// ↑/↓: move within the column to the given row (no-op when the
    /// column has no such cell).
    pub fn move_row(&mut self, row: u8, now: f64) {
        let cur = self.selected_cell();
        if let Some(i) = self
            .grid
            .iter()
            .position(|c| c.col == cur.col && c.row == row)
        {
            self.set_sel(i, now);
        }
    }

    /// ◯/Enter: enter the selected channel when it has tracks
    /// (App.tsx `select` → `enterChannel`). Returns the entered entry.
    pub fn select(&mut self, now: f64) -> Option<Entry> {
        let e = self.selected_entry();
        if self.is_empty(e) {
            return None;
        }
        self.begin_transition(Phase::Exiting, now);
        Some(e)
    }

    /// ✕/Esc on the grid: return to now-playing (App.tsx `back` from the
    /// carousel screen goes to now-playing, never exits the app).
    pub fn back(&mut self, now: f64) {
        self.begin_transition(Phase::Exiting, now);
    }

    /// Open the grid (SELECT/✕ from now-playing).
    pub fn open(&mut self, now: f64) {
        self.begin_transition(Phase::Entering, now);
    }

    fn begin_transition(&mut self, phase: Phase, now: f64) {
        self.phase = phase;
        self.phase_t0 = now;
    }

    /// Cancel a transition that never started (Phase 9: entering a channel
    /// whose real queue turned out to be empty re-opens the grid).
    pub fn abort(&mut self) {
        self.phase = Phase::On;
    }

    /// Move the selection to a grid index (tile click in App.tsx:
    /// unselected tile → move selection there).
    pub fn set_selection(&mut self, i: usize, now: f64) {
        if i < self.grid.len() {
            self.set_sel(i, now);
        }
    }

    fn set_sel(&mut self, i: usize, now: f64) {
        if i == self.sel {
            return;
        }
        let prev_entry = self.selected_entry();
        self.sel = i;
        // Globe step: animate from the current (possibly mid-step) value.
        self.col_from = self.sel_col(now);
        self.col_to = col_of(&self.grid, i);
        self.col_t0 = now;
        // Row step: animate the row fraction the same way, so ↑/↓ grows the
        // incoming card like ←/→ does (operator review 2026-12-22: vertical
        // navigation had no grow animation while horizontal had one).
        self.row_from = self.sel_row(now);
        self.row_to = self.selected_cell().row as f32;
        self.row_t0 = now;
        // Tiles scrolled into view fade in (tileIn); the window follows
        // the TARGET column instantly, like the reference's re-render —
        // but the RENDERED window is the union of old and new until the
        // slide ends, so dropped tiles keep rendering (sliding off-screen)
        // instead of popping at the edge (operator review 2026-12-22).
        let win = visible_window(&self.grid, col_of(&self.grid, i) as i64);
        for e in &win {
            self.fade_t0.entry(*e).or_insert(now);
        }
        let mut union = self.window.clone();
        for e in &win {
            if !union.contains(e) {
                union.push(*e);
            }
        }
        self.window = union;
        self.window_target = win;
        self.win_t0 = now;
        // Name: keyed remount + fadeUp in the reference.
        if self.selected_entry() != prev_entry {
            self.name_t0 = now;
        }
    }

    // ---- tween evaluation (pure functions of simulation time) ----

    /// Animated selected-column position (globe rotation).
    pub fn sel_col(&self, now: f64) -> f32 {
        let p = progress(now, self.col_t0, motion::CAROUSEL_STEP_MS);
        let e = carousel_ease()(p) as f32;
        self.col_from + (self.col_to - self.col_from) * e
    }

    /// Fractional selection row during a ↑/↓ step (mirrors `sel_col`, so
    /// vertical navigation eases exactly like the horizontal globe step).
    pub fn sel_row(&self, now: f64) -> f32 {
        let p = progress(now, self.row_t0, motion::CAROUSEL_STEP_MS);
        let e = carousel_ease()(p) as f32;
        self.row_from + (self.row_to - self.row_from) * e
    }

    /// Grid visibility animation value 0..1 (1 = fully visible).
    /// Enter uses CSS `ease-out`, exit the exact reverse with `ease-in`.
    pub fn grid_vis(&self, now: f64) -> f32 {
        let p = progress(now, self.phase_t0, motion::ENTER_NP_MS);
        match self.phase {
            Phase::On => 1.0,
            Phase::Entering => css_ease_out()(p) as f32,
            Phase::Exiting => 1.0 - css_ease_in()(p) as f32,
        }
    }

    /// Whole-grid container scale during enter/exit (0.82 ↔ 1).
    pub fn grid_scale(&self, now: f64) -> f32 {
        0.82 + 0.18 * self.grid_vis(now)
    }

    /// Now-playing dim factor 0..1 (0 = normal, 1 = fully dimmed).
    pub fn np_dim(&self, now: f64) -> f32 {
        let p = progress(now, self.phase_t0, motion::ENTER_NP_MS);
        match self.phase {
            Phase::On => 1.0,
            Phase::Entering => carousel_ease()(p) as f32,
            Phase::Exiting => 1.0 - carousel_ease()(p) as f32,
        }
    }

    /// Scrim opacity between now-playing and the grid.
    pub fn scrim(&self, now: f64) -> f32 {
        cb::SCRIM * self.np_dim(now)
    }

    /// Name fade-in progress (fadeUp, carouselStepMs).
    pub fn name_alpha(&self, now: f64) -> f32 {
        carousel_ease()(progress(now, self.name_t0, motion::CAROUSEL_STEP_MS)) as f32
    }

    /// Name rise offset (fadeUp: translateY 1.2dvh → 0), in vh fractions.
    /// Positive = the label starts 1.2dvh BELOW its final bottom edge and
    /// rises into place while fading in (CSS `translateY(+1.2dvh)` → 0;
    /// +y is down, matching the np-text fadeUp at the render site). The
    /// old body returned a percent-scaled offset that the render site
    /// subtracted, which dropped the label from above the screen instead.
    pub fn name_rise(&self, now: f64) -> f32 {
        0.012 * (1.0 - self.name_alpha(now))
    }

    /// True when the grid's enter/exit transition has finished.
    pub fn transition_done(&self, now: f64) -> bool {
        progress(now, self.phase_t0, motion::ENTER_NP_MS) >= 1.0
    }

    /// The window to render this frame: the target window once a step's
    /// slide has ended, otherwise the union window (dropped tiles stay
    /// mounted while they slide off-screen instead of popping at the edge —
    /// operator review 2026-12-22).
    fn render_window(&self, now: f64) -> &[Entry] {
        if self.window != self.window_target
            && progress(now, self.win_t0, motion::CAROUSEL_STEP_MS) >= 1.0
        {
            &self.window_target
        } else {
            &self.window
        }
    }

    /// Tiles to draw this frame with their tweened geometry (painter's
    /// order: far columns first, like the reference's zIndex = 30 + |col|·2
    /// inverted).
    pub fn tiles(&self, now: f64, aspect: f32) -> Vec<TileGeom> {
        let win = self.render_window(now);
        let sel_col = self.sel_col(now);
        let sel_row = self.sel_row(now);
        let gs = self.grid_scale(now);
        let ga = self.grid_vis(now);
        let sel_cell = self.selected_cell();
        let mut out: Vec<TileGeom> = Vec::new();
        for cell in &self.grid {
            if !win.contains(&cell.entry) {
                continue;
            }
            let t0 = *self.fade_t0.get(&cell.entry).unwrap_or(&0.0);
            let fade = carousel_ease()(progress(now, t0, motion::TILE_IN_MS)) as f32;
            out.push(tile_geom(
                cell,
                sel_col,
                sel_row,
                sel_cell.col,
                sel_cell.row,
                gs,
                ga * fade,
                self.is_empty(cell.entry),
                aspect,
            ));
        }
        // Painter's order: far columns first (reference zIndex = 30 +
        // |col|·2 draws outer tiles on top, harmless because the uniform
        // spacing keeps them apart; in 3D the far ones must go first).
        out.sort_by(|a, b| b.col_off.abs().total_cmp(&a.col_off.abs()));
        out
    }
}

fn col_of(grid: &[GridCell], i: usize) -> f32 {
    grid[i.min(grid.len() - 1)].col as f32
}

/// Render window: columns selCol−3 … selCol+3 (Carousel.tsx). One column
/// WIDER than the visible ±2 band: a column leaving the window then
/// unmounts at offset ±4 — fully off-screen — instead of popping at the
/// visible edge mid-slide (operator review 2026-12-22: PWA corner tiles
/// vanished without animation on steps).
fn visible_window(grid: &[GridCell], sel_col: i64) -> Vec<Entry> {
    grid.iter()
        .filter(|c| (c.col as i64 - sel_col).abs() <= 3)
        .map(|c| c.entry)
        .collect()
}

fn progress(now: f64, t0: f64, dur: f64) -> f64 {
    (1.0f64).min(((now - t0) / dur).max(0.0))
}

/// One tile's geometry — the exact port of Carousel.tsx's CSS transform
/// chain (`x`, `translateZ`, `rotateY`, row bow, scale, dim), expressed in
/// world units (1 = viewport height).
#[allow(clippy::too_many_arguments)] // geometry port: one param per Carousel.tsx input
pub fn tile_geom(
    cell: &GridCell,
    sel_col: f32,
    sel_row: f32,
    sel_col_target: usize,
    sel_row_target: u8,
    grid_scale: f32,
    grid_alpha: f32,
    empty: bool,
    aspect: f32,
) -> TileGeom {
    let col = cell.col as f32 - sel_col;
    let theta = col * cb::globe::STEP_DEG.to_radians();
    let bow = 1.0 - theta.cos();
    // Uniform spacing, never overlapping (UI_SPEC §1).
    let x = col * (cb::CARD_W + cb::COL_GAP) * aspect;
    // Side columns bow toward the viewer.
    let z = cb::globe::DEPTH * bow * aspect;
    // Cards face inward (concave, inside of a sphere).
    let yaw = -col * cb::globe::ANGLE_DEG.to_radians();
    // Rows bow toward the vertical center (never touching).
    let v_shift = cb::globe::ROW_CURVE * bow;
    let bottom_vh = (1.0 - cb::CENTER_Y) - (2.0 * cb::CARD_H + cb::ROW_GAP) / 2.0;
    let bottom_edge = if cell.row == 0 {
        bottom_vh + v_shift
    } else {
        bottom_vh + cb::CARD_H + cb::ROW_GAP - v_shift
    };
    let y = bottom_edge + cb::CARD_H / 2.0 - 0.5;
    // Selected card grows; during a step the growth interpolates by
    // distance so the incoming card scales up as it nears the center — on
    // BOTH axes: `col` for ←/→ and `row` for ↑/↓ (operator review
    // 2026-12-22: vertical navigation must grow like horizontal did). At
    // rest the other row's same-column card keeps normal size (its row
    // offset is ±1), per the PSP original which grows one card.
    let row_off = cell.row as f32 - sel_row;
    let d = col.abs().max(row_off.abs());
    let scale = 1.0 + (cb::SELECTED_SCALE - 1.0) * (1.0 - d).max(0.0);
    let dim = 1.0 - col.abs().min(2.0) * cb::FAR_DIM;
    let opacity = (if empty { cb::EMPTY_OPACITY } else { 1.0 }) * dim * grid_alpha;
    TileGeom {
        entry: cell.entry,
        row: cell.row,
        col_off: col,
        center: [x * grid_scale, y * grid_scale, z],
        hx: cb::CARD_W * aspect / 2.0 * scale * grid_scale,
        hy: cb::CARD_H / 2.0 * scale * grid_scale,
        yaw,
        opacity,
        selected: cell.col == sel_col_target && cell.row == sel_row_target,
        reflect: cell.row == 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: f32 = 480.0 / 272.0;

    fn state() -> ChannelState {
        ChannelState::new(false, POC_HOUR)
    }

    #[test]
    fn grid_composition_matches_channels_ts() {
        let g = carousel_grid(false, 12);
        // 6 columns × 2 rows.
        assert_eq!(g.len(), 12);
        // Column-major: bottom cell then top cell per column (no row swap:
        // the time-of-day channel sits above Shuffle All — operator
        // correction 2026-12-22).
        assert_eq!(
            g[0],
            GridCell {
                entry: Entry::Shuffle,
                col: 0,
                row: 0
            }
        );
        assert_eq!(
            g[1],
            GridCell {
                entry: Entry::Daytime,
                col: 0,
                row: 1
            }
        );
        assert_eq!(
            g[10],
            GridCell {
                entry: Entry::Newly,
                col: 5,
                row: 0
            }
        );
        assert_eq!(
            g[11],
            GridCell {
                entry: Entry::Favourites,
                col: 5,
                row: 1
            }
        );
        // All-day mode: 5 TOD channels chronological, 10 columns,
        // 10 top + 6 bottom = 16 tiles.
        let g2 = carousel_grid(true, 12);
        assert_eq!(g2.len(), 16);
        assert_eq!(g2[1].entry, Entry::Morning);
        assert_eq!(g2[9].entry, Entry::Midnight);
    }

    #[test]
    fn tod_boundaries_match_spec() {
        assert_eq!(tod_for_hour(4), Entry::Midnight);
        assert_eq!(tod_for_hour(5), Entry::Morning);
        assert_eq!(tod_for_hour(9), Entry::Morning);
        assert_eq!(tod_for_hour(10), Entry::Daytime);
        assert_eq!(tod_for_hour(15), Entry::Daytime);
        assert_eq!(tod_for_hour(16), Entry::Evening);
        assert_eq!(tod_for_hour(18), Entry::Evening);
        assert_eq!(tod_for_hour(19), Entry::Night);
        assert_eq!(tod_for_hour(23), Entry::Night);
    }

    #[test]
    fn rapid_input_stress_keeps_state_valid() {
        // 300 interleaved inputs (like the scene stress test): selection
        // stays in range, the window always contains the selection, and
        // every tween settles to exact values afterwards.
        let mut ch = ChannelState::new(true, 12);
        let mut now = 0.0f64;
        for i in 0..300 {
            match i % 6 {
                0 => ch.move_col(1, now),
                1 => ch.move_col(-1, now),
                2 => ch.move_row(1, now),
                3 => ch.move_row(0, now),
                4 => {
                    if ch.phase == Phase::Exiting && ch.transition_done(now) {
                        ch.open(now);
                    }
                }
                _ => {
                    if ch.phase == Phase::On {
                        ch.back(now);
                    }
                }
            }
            now += 7.0; // faster than any transition: re-targets mid-step
            assert!(ch.sel < ch.grid.len());
            let cell = ch.selected_cell();
            assert!(ch.window.contains(&cell.entry), "window holds selection");
            for g in ch.tiles(now, A) {
                assert!(g.opacity.is_finite() && g.center.iter().all(|v| v.is_finite()));
            }
        }
        // Settle: after a long quiet period everything is exact.
        now += 5_000.0;
        assert!((ch.sel_col(now) - col_of(&ch.grid, ch.sel)).abs() < 1e-6);
        assert!(ch.grid_vis(now) == 1.0 || ch.grid_vis(now) == 0.0);
        assert!((ch.name_alpha(now) - 1.0).abs() < 1e-6 || ch.phase == Phase::Exiting);
    }

    #[test]
    fn boots_on_time_of_day_channel() {
        let s = state();
        assert_eq!(s.selected_entry(), Entry::Daytime);
    }

    #[test]
    fn move_col_keeps_row_and_clamps() {
        let mut s = state();
        s.move_col(1, 0.0);
        // Same row (back — the time-of-day channel's natural row), next col.
        assert_eq!(s.selected_entry(), Entry::Energetic);
        s.move_col(-1, 0.0);
        assert_eq!(s.selected_entry(), Entry::Daytime);
        // Clamped at the left end (col 0): no wraparound.
        for _ in 0..5 {
            s.move_col(-1, 0.0);
        }
        assert_eq!(s.grid[s.sel].col, 0);
        // Clamped at the right end.
        for _ in 0..10 {
            s.move_col(1, 0.0);
        }
        assert_eq!(s.grid[s.sel].col, 5);
        assert_eq!(s.selected_entry(), Entry::Favourites);
    }

    #[test]
    fn move_col_falls_back_to_other_row_at_the_end() {
        // All-day grid: columns 6..9 have only a top cell (bottom row has
        // 6 columns); moving right from a bottom-row cell at col 5 lands
        // on the top cell of col 6.
        let mut s = ChannelState::new(true, 12);
        s.sel = s
            .grid
            .iter()
            .position(|c| c.col == 5 && c.row == 0)
            .unwrap();
        s.move_col(1, 0.0);
        assert_eq!(s.grid[s.sel].col, 6);
        assert_eq!(s.grid[s.sel].row, 1);
    }

    #[test]
    fn move_row_toggles_within_the_column() {
        let mut s = state();
        // Natural rows (no swap): the boot channel starts on the BACK row.
        assert_eq!(s.selected_entry(), Entry::Daytime);
        assert_eq!(s.grid[s.sel].row, 1);
        s.move_row(0, 0.0);
        assert_eq!(s.selected_entry(), Entry::Shuffle);
        s.move_row(1, 0.0);
        assert_eq!(s.selected_entry(), Entry::Daytime);
    }

    /// Operator review 2026-12-22: ↑/↓ must grow the incoming card like
    /// ←/→ (vertical navigation had no grow animation). The row fraction
    /// tweens over carouselStep and the scale ramp follows |col| and |row|;
    /// the glow lands on the incoming card from the step start, exactly as
    /// the horizontal step does.
    #[test]
    fn vertical_step_grows_the_incoming_card_like_horizontal() {
        let base = cb::CARD_W * A / 2.0;
        let mut s = state();
        // At rest: selected (back) card grown, same-column front card normal.
        let tiles = s.tiles(10_000.0, A);
        let sel = tiles.iter().find(|t| t.entry == Entry::Daytime).unwrap();
        assert!((sel.hx / base - 1.12).abs() < 1e-6);
        // Row move to the front row (Shuffle).
        s.move_row(0, 100.0);
        let at0 = s.tiles(100.0, A);
        let inc = at0.iter().find(|t| t.entry == Entry::Shuffle).unwrap();
        let out = at0.iter().find(|t| t.entry == Entry::Daytime).unwrap();
        assert!((inc.hx / base - 1.0).abs() < 1e-6, "incoming starts normal");
        assert!((out.hx / base - 1.12).abs() < 1e-6, "outgoing starts grown");
        assert!(
            inc.selected,
            "glow lands on the incoming card at step start"
        );
        // Mid-step: incoming grows, outgoing shrinks — both interpolated.
        let mid = s.tiles(100.0 + motion::CAROUSEL_STEP_MS / 2.0, A);
        let inc = mid.iter().find(|t| t.entry == Entry::Shuffle).unwrap();
        let out = mid.iter().find(|t| t.entry == Entry::Daytime).unwrap();
        assert!(inc.hx / base > 1.0 && inc.hx / base < 1.12);
        assert!(out.hx / base > 1.0 && out.hx / base < 1.12);
        // Settled: incoming grown, outgoing normal.
        let end = s.tiles(100.0 + motion::CAROUSEL_STEP_MS + 1.0, A);
        assert!(
            (end.iter().find(|t| t.entry == Entry::Shuffle).unwrap().hx / base - 1.12).abs() < 1e-6
        );
        assert!(
            (end.iter().find(|t| t.entry == Entry::Daytime).unwrap().hx / base - 1.0).abs() < 1e-6
        );
    }

    /// Operator correction 2026-12-22: rows follow the manual order with NO
    /// swap — the boot (time-of-day) channel sits directly ABOVE Shuffle All
    /// in the same column (the R-7 captures showed a front-row selection only
    /// because the playing channel there, Upbeat, naturally lives in front).
    #[test]
    fn time_of_day_channel_sits_above_shuffle_all() {
        let g = carousel_grid(false, 12);
        let tod = g.iter().find(|c| c.entry == tod_for_hour(12)).unwrap();
        assert_eq!(tod.row, 1, "boot channel on the back row");
        let shuffle = g.iter().find(|c| c.entry == Entry::Shuffle).unwrap();
        assert_eq!(shuffle.row, 0);
        assert_eq!(
            shuffle.col, tod.col,
            "same column: Daytime above Shuffle All"
        );
        // All-day grid: same natural placement.
        let g = carousel_grid(true, 12);
        let tod = g.iter().find(|c| c.entry == tod_for_hour(12)).unwrap();
        assert_eq!(tod.row, 1);
    }

    #[test]
    fn select_enters_only_populated_channels() {
        let mut s = state();
        assert_eq!(s.select(0.0), Some(Entry::Daytime));
        assert_eq!(s.phase, Phase::Exiting);
        // Empty channel: unselectable, no transition.
        let mut s2 = state();
        let mut counts = HashMap::new();
        counts.insert(Entry::Daytime, 0);
        s2.set_counts(counts);
        assert_eq!(s2.select(0.0), None);
        assert_eq!(s2.phase, Phase::On);
    }

    #[test]
    fn empty_channels_render_dimmed() {
        let mut s = state();
        let mut counts = HashMap::new();
        counts.insert(Entry::Daytime, 0);
        s.set_counts(counts);
        let tiles = s.tiles(1000.0, A);
        let t = tiles.iter().find(|t| t.entry == Entry::Daytime).unwrap();
        assert!((t.opacity - 0.8).abs() < 1e-6);
        let other = tiles.iter().find(|t| t.entry == Entry::Energetic).unwrap();
        assert!(other.opacity > t.opacity);
    }

    #[test]
    fn globe_geometry_matches_carousel_tsx_at_rest() {
        let s = state();
        let tiles = s.tiles(10_000.0, A);
        // Selected column centered: x ≈ 0, scale 1.12, full opacity.
        let sel = tiles.iter().find(|t| t.entry == Entry::Daytime).unwrap();
        assert!(sel.center[0].abs() < 1e-6);
        assert!((sel.hx / (cb::CARD_W * A / 2.0) - 1.12).abs() < 1e-6);
        assert!((sel.opacity - 1.0).abs() < 1e-6);
        assert!(sel.selected);
        // The other row's same-column card does NOT grow (PSP original:
        // only the selected card scales — operator review 2026-12-22).
        let same_col_other_row = tiles.iter().find(|t| t.entry == Entry::Shuffle).unwrap();
        assert!(!same_col_other_row.selected);
        assert!((same_col_other_row.hx / (cb::CARD_W * A / 2.0) - 1.0).abs() < 1e-6);
        // Column +1: x = (0.18+0.035)·aspect, z = 0.12·(1−cos25°)·aspect,
        // yaw = −10°, dim 0.88.
        let right = tiles.iter().find(|t| t.entry == Entry::Energetic).unwrap();
        let want_x = (cb::CARD_W + cb::COL_GAP) * A;
        assert!((right.center[0] - want_x).abs() < 1e-5);
        let theta = cb::globe::STEP_DEG.to_radians();
        let want_z = cb::globe::DEPTH * (1.0 - theta.cos()) * A;
        assert!((right.center[2] - want_z).abs() < 1e-5);
        assert!((right.yaw + cb::globe::ANGLE_DEG.to_radians()).abs() < 1e-6);
        assert!((right.opacity - 0.88).abs() < 1e-6);
        // Far columns (|col| ≥ 2) share the dim floor 0.76.
        let far = tiles.iter().find(|t| t.entry == Entry::Mellow).unwrap();
        assert!((far.opacity - 0.76).abs() < 1e-6);
    }

    #[test]
    fn rows_are_symmetric_about_the_center() {
        let s = state();
        let tiles = s.tiles(10_000.0, A);
        // Unselected col-1 pair (the selected tile carries scale 1.12).
        let bottom = tiles.iter().find(|t| t.entry == Entry::Relax).unwrap();
        let top = tiles.iter().find(|t| t.entry == Entry::Energetic).unwrap();
        // Bottom row below center, top row above, symmetric at equal |col|.
        assert!(bottom.center[1] < 0.0 && top.center[1] > 0.0);
        assert!((bottom.center[1] + top.center[1]).abs() < 1e-6);
        // Inner-edge gap = rowGap − 2·rowCurve·(1−cosθ) (rows bow inward).
        let theta = cb::globe::STEP_DEG.to_radians();
        let v_shift = cb::globe::ROW_CURVE * (1.0 - theta.cos());
        let gap = top.center[1] - top.hy - (bottom.center[1] + bottom.hy);
        assert!((gap - (cb::ROW_GAP - 2.0 * v_shift)).abs() < 1e-6);
    }

    #[test]
    fn row_curve_bows_rows_toward_the_center() {
        let s = state();
        let tiles = s.tiles(10_000.0, A);
        // Front-row outer column vs front-row center column.
        let bottom0 = tiles.iter().find(|t| t.entry == Entry::Shuffle).unwrap();
        let bottom2 = tiles.iter().find(|t| t.entry == Entry::Upbeat).unwrap();
        // Outer bottom-row cards rise toward the center.
        assert!(bottom2.center[1] > bottom0.center[1]);
        // Rows never touch: gap stays positive.
        let top2 = tiles.iter().find(|t| t.entry == Entry::Mellow).unwrap();
        assert!(top2.center[1] - top2.hy > bottom2.center[1] + bottom2.hy);
    }

    #[test]
    fn step_tween_is_eased_and_settles_exactly() {
        let mut s = state();
        s.move_col(1, 0.0);
        // Mid-step: between the columns.
        let mid = s.sel_col(210.0);
        assert!(mid > 0.0 && mid < 1.0);
        // Settled exactly at the target after carouselStepMs.
        assert_eq!(s.sel_col(420.0), 1.0);
        // Re-navigation mid-flight retargets from the current value.
        s.move_col(1, 100.0);
        let at = s.sel_col(100.0);
        assert!((at - s.sel_col(100.0)).abs() < 1e-9);
        assert_eq!(s.sel_col(520.0), 2.0);
    }

    #[test]
    fn enter_exit_transition_endpoints() {
        let mut s = state();
        s.open(0.0);
        assert!((s.grid_vis(0.0) - 0.0).abs() < 1e-9);
        assert!((s.grid_scale(0.0) - 0.82).abs() < 1e-6);
        assert!((s.np_dim(0.0)).abs() < 1e-9);
        assert!((s.scrim(0.0)).abs() < 1e-9);
        assert!((s.grid_vis(240.0) - 1.0).abs() < 1e-9);
        assert!((s.grid_scale(240.0) - 1.0).abs() < 1e-6);
        assert!((s.np_dim(240.0) - 1.0).abs() < 1e-9);
        assert!((s.scrim(240.0) - cb::SCRIM).abs() < 1e-9);
        assert!(s.transition_done(240.0));
        s.back(240.0);
        assert!((s.grid_vis(240.0) - 1.0).abs() < 1e-9);
        assert!((s.grid_vis(480.0)).abs() < 1e-9);
        assert!((s.np_dim(480.0)).abs() < 1e-9);
    }

    #[test]
    fn window_follows_the_target_column_and_fades_in() {
        let mut s = state();
        // At rest: columns 0..3 visible (sel col 0, window ±3; col 4 off).
        assert!(s
            .tiles(10_000.0, A)
            .iter()
            .any(|t| t.entry == Entry::Upbeat)); // col 2
        assert!(!s
            .tiles(10_000.0, A)
            .iter()
            .any(|t| t.entry == Entry::Extreme)); // col 4
        s.move_col(2, 0.0);
        // Immediately after retarget the new window is live; a freshly
        // entering tile starts its 300 ms fade at 0.
        let just = s.tiles(10.0, A);
        let extreme = just.iter().find(|t| t.entry == Entry::Extreme).unwrap();
        assert!(extreme.opacity < 0.1);
        let settled = s.tiles(400.0, A);
        let extreme = settled.iter().find(|t| t.entry == Entry::Extreme).unwrap();
        assert!((extreme.opacity - 0.76).abs() < 1e-6);
    }

    /// Operator review 2026-12-22: a tile dropping out of the window keeps
    /// rendering through the step (sliding off-screen) and unmounts only
    /// when the window collapses — it never pops at the edge.
    #[test]
    fn dropped_tiles_survive_the_step_then_unmount_offscreen() {
        let mut s = state();
        s.move_col(3, 0.0); // window covers all six columns
        s.move_col(1, 100.0); // target window drops col 0
        let during = s.tiles(190.0, A);
        assert!(
            during.iter().any(|t| t.entry == Entry::Daytime),
            "dropped tile must keep rendering mid-step"
        );
        let after = s.tiles(100.0 + motion::CAROUSEL_STEP_MS + 1.0, A);
        assert!(
            !after.iter().any(|t| t.entry == Entry::Daytime),
            "dropped tile unmounts once the window collapses"
        );
    }

    #[test]
    fn name_crossfade_restarts_on_change() {
        let mut s = state();
        assert!((s.name_alpha(10_000.0) - 1.0).abs() < 1e-9);
        s.move_col(1, 100.0);
        assert!((s.name_alpha(100.0)).abs() < 1e-9);
        assert!((s.name_alpha(520.0) - 1.0).abs() < 1e-9);
    }

    /// fadeUp direction (PWA parity, UI_SPEC §1): at the change the label
    /// starts 1.2dvh BELOW its final bottom (positive rise, +y is down —
    /// CSS `translateY(+1.2dvh)` → 0) and eases into place. The old body
    /// returned a percent-scaled offset the render site subtracted, which
    /// dropped the label from above the screen instead.
    #[test]
    fn name_rise_starts_below_and_rises_into_place() {
        let mut s = state();
        // Settled: no offset.
        assert!((s.name_rise(10_000.0)).abs() < 1e-9);
        s.move_col(1, 100.0);
        // At t0: invisible, offset = +0.012 vh (1.2dvh below the final).
        assert!((s.name_rise(100.0) - 0.012).abs() < 1e-9);
        // Mid-animation: shrinking, still below the final position.
        let mid = s.name_rise(100.0 + motion::CAROUSEL_STEP_MS / 2.0);
        assert!(mid > 0.0 && mid < 0.012, "mid rise {mid}");
        // Settled again: exactly 0.
        assert!((s.name_rise(520.0)).abs() < 1e-9);
    }

    #[test]
    fn painter_order_is_far_first() {
        let s = state();
        let tiles = s.tiles(10_000.0, A);
        let abs_cols: Vec<f32> = tiles.iter().map(|t| t.col_off.abs()).collect();
        let mut sorted = abs_cols.clone();
        sorted.sort_by(|a, b| b.total_cmp(a));
        assert_eq!(abs_cols, sorted, "far columns must draw first");
    }

    #[test]
    fn grid_scale_scales_x_y_not_z() {
        // Container scale (enter animation) is a screen-space scale about
        // the viewport center: x/y and half-extents scale, z does not
        // (projection is linear in x/y at fixed z).
        let cell = GridCell {
            entry: Entry::Energetic,
            col: 1,
            row: 1,
        };
        let full = tile_geom(&cell, 0.0, 0.0, 0, 0, 1.0, 1.0, false, A);
        let small = tile_geom(&cell, 0.0, 0.0, 0, 0, 0.82, 0.82, false, A);
        assert!((small.center[0] - full.center[0] * 0.82).abs() < 1e-6);
        assert!((small.center[1] - full.center[1] * 0.82).abs() < 1e-6);
        assert!((small.center[2] - full.center[2]).abs() < 1e-6);
        assert!((small.hx - full.hx * 0.82).abs() < 1e-6);
    }
}

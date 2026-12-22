//! Options menu (△/O): pure state machine + item tables.
//!
//! Source of truth: production `apps/web/src/ui/Options.tsx` (read-only
//! reference). Pages `root|view|sound|database|help|about`, item labels,
//! notes and toggle semantics are transcribed verbatim from it. Library
//! actions (Music Scan, Metadata Lookup, Favourites/Block List clearing,
//! Database rebuild/wipe) have no counterpart in the PoC (no library, no
//! persistence): they are faithful *no-ops* here, never invented behavior.
//!
//! Keyboard navigation (Up/Down/Enter/Left) is a PoC decision: the web
//! shell is mouse-only, the PSP original navigates the menu with the
//! D-pad. Esc closes the whole menu — production-confirmed behavior
//! (App.tsx: `back` while `menuOpen` calls `setMenu(false)` from any
//! page).

use crate::tokens::motion::MENU_OPEN_MS;

/// Menu pages (Options.tsx `Page`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Root,
    View,
    Sound,
    Database,
    Help,
    About,
}

/// Settings mirrored from production `Settings` (App.tsx defaults:
/// showClock true, showCaptions true, dynamicNormalizer true,
/// allDayChannels false, closeToTray false).
#[derive(Debug, Clone, Copy)]
pub struct Settings {
    pub show_clock: bool,
    pub show_captions: bool,
    pub dynamic_normalizer: bool,
    pub all_day_channels: bool,
    /// Close-to-tray (View Settings): closing the window hides it instead of
    /// quitting — playback continues and the tray icon offers Open/Close.
    /// Native-shell addition (the web PWA has no tray concept); persisted.
    pub close_to_tray: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            show_clock: true,
            show_captions: true,
            dynamic_normalizer: true,
            all_day_channels: false,
            close_to_tray: false,
        }
    }
}

/// What activating an item does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Navigate to another page.
    Go(Page),
    /// Flip a setting (stays on the page; the label re-renders).
    Toggle(SettingKey),
    /// Library action backed by the engine (Phase 9): scan + analyze.
    Scan,
    /// Wipe + re-scan + re-analyze (Options "Clear and Rebuild").
    Rebuild,
    /// Remove every track/analysis/classification (Options "Delete All Music").
    DeleteAll,
    /// Clear the persisted favourites set.
    ClearFavourites,
    /// Present in production but intentionally unsupported here (no network /
    /// no block-list concept in the engine): a faithful no-op, never invented.
    Noop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingKey {
    Clock,
    Captions,
    AllDay,
    Normalizer,
    /// Close-to-tray (View Settings): hide-to-tray on window close instead
    /// of quit. Native-shell addition.
    CloseToTray,
}

/// One rendered row: label, optional note, action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub label: String,
    pub note: &'static str,
    pub action: Action,
}

fn on(b: bool) -> &'static str {
    if b {
        "ON"
    } else {
        "OFF"
    }
}

/// The item table for a page (labels/notes verbatim from Options.tsx).
pub fn items(page: Page, s: &Settings) -> Vec<Item> {
    let it = |label: &str, note: &'static str, action: Action| Item {
        label: label.to_string(),
        note,
        action,
    };
    match page {
        Page::Root => vec![
            it("View Settings", "", Action::Go(Page::View)),
            it("Sound Settings", "", Action::Go(Page::Sound)),
            it("Music Scan", "add new music", Action::Scan),
            it("Metadata Lookup", "fill missing tags", Action::Noop),
            it("Favourites Setting", "delete all", Action::ClearFavourites),
            it("Block List Settings", "delete all", Action::Noop),
            it(
                "Database Settings",
                "rebuild / wipe",
                Action::Go(Page::Database),
            ),
            it("Help", "", Action::Go(Page::Help)),
            it("About Moodwave channels", "", Action::Go(Page::About)),
        ],
        Page::View => vec![
            it(
                &format!("Time and Battery: {}", on(s.show_clock)),
                "",
                Action::Toggle(SettingKey::Clock),
            ),
            it(
                &format!("Button Caption: {}", on(s.show_captions)),
                "",
                Action::Toggle(SettingKey::Captions),
            ),
            it(
                &format!("All Day Channels: {}", on(s.all_day_channels)),
                "",
                Action::Toggle(SettingKey::AllDay),
            ),
            // Native-shell addition (documented in docs/UI_SPEC.md §3): the
            // web PWA has no tray concept; on the desktop shells this keeps
            // the app playing when the window is closed.
            it(
                &format!("Close to tray: {}", on(s.close_to_tray)),
                "",
                Action::Toggle(SettingKey::CloseToTray),
            ),
            it("Back", "", Action::Go(Page::Root)),
        ],
        Page::Sound => vec![
            it(
                &format!("Dynamic Normalizer: {}", on(s.dynamic_normalizer)),
                "",
                Action::Toggle(SettingKey::Normalizer),
            ),
            it("Back", "", Action::Go(Page::Root)),
        ],
        Page::Database => vec![
            it("Clear and Rebuild", "re-analyze all music", Action::Rebuild),
            it("Delete All Music", "remove everything", Action::DeleteAll),
            it("Back", "", Action::Go(Page::Root)),
        ],
        // Help/About: a text block plus a single Back row (Options.tsx
        // `.menu-text` + item("Back", …)).
        Page::Help | Page::About => vec![it("Back", "", Action::Go(Page::Root))],
    }
}

/// Help text (Options.tsx, verbatim; the ◯/✕/△/START glyphs are the PSP
/// names — the PoC font has no glyphs for them, so the draw pass splits
/// the glyph names onto the key-cap words, documented in render.rs).
pub const HELP_TEXT: &str = "← → change channel · ◯/Enter select · ✕/Esc back · \
    START/Space play or pause · , . previous/next · ↑/F add to Favourites · \
    ↓/⇧F remove · △/O options. Channels with no tracks cannot be selected. \
    A track may belong to several channels.";

/// About text (Options.tsx, verbatim, minus the engine-meta line: the
/// PoC has no analysis backend, so `meta` is null and production omits
/// that line too).
pub const ABOUT_TEXT: &str = "Moodwave — an independent, offline reimplementation \
    inspired by Sony's SensMe channels. Not affiliated with, or endorsed by, Sony. \
    The music analysis algorithm and the Dynamic Normalizer were reverse-engineered \
    from the original PSP SensMe Channels application (NPIA00013) for \
    interoperability — reverse engineering for that purpose is legal. No Sony \
    code, assets, or services are used.";

/// Menu open/close state + page + selection + open-animation clock.
#[derive(Debug, Clone)]
pub struct OptionsState {
    pub open: bool,
    pub page: Page,
    pub sel: usize,
    /// sim-time (ms) when the menu opened (drives the 220 ms fadein/
    /// slidein; production has no close animation — the DOM unmounts).
    pub t0: f64,
}

impl Default for OptionsState {
    fn default() -> Self {
        OptionsState {
            open: false,
            page: Page::Root,
            sel: 0,
            t0: 0.0,
        }
    }
}

impl OptionsState {
    pub fn open(&mut self, now: f64) {
        self.open = true;
        self.page = Page::Root;
        self.sel = 0;
        self.t0 = now;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    /// Open-animation progress 0..1 (CSS `ease-out` applied by the
    /// renderer; here linear time fraction).
    pub fn progress(&self, now: f64) -> f32 {
        ((now - self.t0) / MENU_OPEN_MS).clamp(0.0, 1.0) as f32
    }

    /// Up/Down: move the selection, clamped (no wraparound, matching the
    /// channel grid's PoC convention).
    pub fn move_sel(&mut self, dir: i32, s: &Settings) {
        let n = items(self.page, s).len() as i64;
        let cur = self.sel as i64;
        self.sel = (cur + dir as i64).clamp(0, n - 1) as usize;
    }

    /// Activate the selected item. Returns the action for the caller to
    /// apply (page navigation updates `page`/`sel` here; toggles and
    /// no-ops are applied by the caller against `Settings`).
    pub fn activate(&mut self, s: &Settings) -> Option<Action> {
        let a = items(self.page, s).get(self.sel)?.action;
        if let Action::Go(p) = a {
            self.page = p;
            self.sel = 0;
        }
        Some(a)
    }

    /// Left: back one page on subpages; on root, close (PSP ✕
    /// semantics — PoC decision, see module docs).
    pub fn back(&mut self, s: &Settings) {
        if self.page == Page::Root {
            self.close();
        } else {
            let _ = s;
            self.page = Page::Root;
            self.sel = 0;
        }
    }

    /// Click routing: hit index (from the renderer's row rects) selects
    /// and activates that row.
    pub fn click(&mut self, idx: usize, s: &Settings) -> Option<Action> {
        if idx < items(self.page, s).len() {
            self.sel = idx;
            self.activate(s)
        } else {
            None
        }
    }
}

/// Greedy word wrap for the help/about text blocks (styles.css
/// `.menu-text { max-width: 80% }`). `width_of` measures a candidate
/// line in logical px; lines never break mid-word (the reference wraps
/// at spaces too).
pub fn wrap_lines<F: Fn(&str) -> f32>(text: &str, max_w: f32, width_of: F) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let cand = if cur.is_empty() {
            word.to_string()
        } else {
            format!("{cur} {word}")
        };
        if width_of(&cand) <= max_w || cur.is_empty() {
            cur = cand;
        } else {
            lines.push(std::mem::take(&mut cur));
            cur = word.to_string();
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_items_match_production_table() {
        let s = Settings::default();
        let it = items(Page::Root, &s);
        let labels: Vec<&str> = it.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "View Settings",
                "Sound Settings",
                "Music Scan",
                "Metadata Lookup",
                "Favourites Setting",
                "Block List Settings",
                "Database Settings",
                "Help",
                "About Moodwave channels"
            ]
        );
        assert_eq!(it[2].note, "add new music");
        assert_eq!(it[3].note, "fill missing tags");
        assert_eq!(it[4].note, "delete all");
        assert_eq!(it[5].note, "delete all");
        assert_eq!(it[6].note, "rebuild / wipe");
    }

    #[test]
    fn toggle_labels_reflect_settings_and_flip() {
        let mut s = Settings::default();
        let it = items(Page::View, &s);
        assert_eq!(it[0].label, "Time and Battery: ON");
        assert_eq!(it[1].label, "Button Caption: ON");
        assert_eq!(it[2].label, "All Day Channels: OFF");
        // Activating a toggle stays on the page and flips the setting.
        let mut st = OptionsState::default();
        st.open(0.0);
        st.page = Page::View;
        let a = st.activate(&s).unwrap();
        assert_eq!(a, Action::Toggle(SettingKey::Clock));
        s.show_clock = !s.show_clock;
        assert_eq!(items(Page::View, &s)[0].label, "Time and Battery: OFF");
        assert_eq!(st.page, Page::View);
    }

    /// Close-to-tray (View Settings): the fourth toggle, OFF by default,
    /// labelled like its siblings and mapping to its own setting key.
    #[test]
    fn close_to_tray_item_lives_on_the_view_page() {
        let s = Settings::default();
        let it = items(Page::View, &s);
        assert_eq!(it.len(), 5);
        assert_eq!(it[3].label, "Close to tray: OFF");
        assert_eq!(it[3].action, Action::Toggle(SettingKey::CloseToTray));
        assert_eq!(it[4].label, "Back");
        let mut s = s;
        s.close_to_tray = true;
        assert_eq!(items(Page::View, &s)[3].label, "Close to tray: ON");
        // Activating it keeps the user on the page (toggle semantics).
        let mut st = OptionsState::default();
        st.open(0.0);
        st.page = Page::View;
        st.sel = 3;
        assert_eq!(
            st.activate(&s),
            Some(Action::Toggle(SettingKey::CloseToTray))
        );
        assert_eq!(st.page, Page::View);
    }

    #[test]
    fn navigation_clamps_without_wraparound() {
        let s = Settings::default();
        let mut st = OptionsState::default();
        st.open(0.0);
        st.move_sel(1, &s);
        st.move_sel(1, &s);
        assert_eq!(st.sel, 2);
        st.move_sel(-5, &s);
        assert_eq!(st.sel, 0);
        for _ in 0..20 {
            st.move_sel(1, &s);
        }
        assert_eq!(st.sel, items(Page::Root, &s).len() - 1);
    }

    #[test]
    fn page_navigation_resets_selection() {
        let s = Settings::default();
        let mut st = OptionsState::default();
        st.open(0.0);
        st.sel = 6; // Database Settings
        let a = st.activate(&s).unwrap();
        assert_eq!(a, Action::Go(Page::Database));
        assert_eq!(st.page, Page::Database);
        assert_eq!(st.sel, 0);
        let db = items(Page::Database, &s);
        assert_eq!(db[0].label, "Clear and Rebuild");
        assert_eq!(db[0].note, "re-analyze all music");
        assert_eq!(db[1].label, "Delete All Music");
        assert_eq!(db[1].note, "remove everything");
        assert_eq!(db[2].label, "Back");
    }

    #[test]
    fn esc_closes_from_any_page_production_behavior() {
        let mut st = OptionsState::default();
        st.open(0.0);
        st.page = Page::Help;
        st.close();
        assert!(!st.open);
    }

    #[test]
    fn left_goes_to_root_on_subpages_and_closes_on_root() {
        let s = Settings::default();
        let mut st = OptionsState::default();
        st.open(0.0);
        st.back(&s);
        assert!(!st.open); // root: Left closes
        st.open(0.0);
        st.page = Page::Sound;
        st.back(&s);
        assert!(st.open);
        assert_eq!(st.page, Page::Root);
    }

    #[test]
    fn library_actions_are_engine_backed_or_honest_noops() {
        // Phase 9: the library actions the engine supports are now real; the
        // ones it does not (metadata lookup over a network, a block list) stay
        // faithful no-ops — never invented behavior.
        let s = Settings::default();
        let expect = |label: &str| -> Action {
            match label {
                "Music Scan" => Action::Scan,
                "Clear and Rebuild" => Action::Rebuild,
                "Delete All Music" => Action::DeleteAll,
                "Favourites Setting" => Action::ClearFavourites,
                "Metadata Lookup" | "Block List Settings" => Action::Noop,
                _ => panic!("unexpected label {label}"),
            }
        };
        for page in [Page::Root, Page::Database] {
            for i in items(page, &s) {
                if matches!(
                    i.label.as_str(),
                    "Music Scan"
                        | "Metadata Lookup"
                        | "Favourites Setting"
                        | "Block List Settings"
                        | "Clear and Rebuild"
                        | "Delete All Music"
                ) {
                    assert_eq!(i.action, expect(&i.label), "{}", i.label);
                }
            }
        }
    }

    #[test]
    fn click_selects_and_activates() {
        let s = Settings::default();
        let mut st = OptionsState::default();
        st.open(0.0);
        let a = st.click(7, &s).unwrap(); // Help
        assert_eq!(a, Action::Go(Page::Help));
        assert_eq!(st.sel, 0);
        assert_eq!(st.page, Page::Help);
        // help page: only Back
        assert_eq!(items(Page::Help, &s).len(), 1);
        assert!(st.click(5, &s).is_none());
    }

    #[test]
    fn open_progress_saturates_at_menu_open_ms() {
        let st = OptionsState::default();
        assert_eq!(st.progress(0.0), 0.0);
        assert_eq!(st.progress(110.0), 0.5);
        assert_eq!(st.progress(220.0), 1.0);
        assert_eq!(st.progress(999.0), 1.0);
    }

    #[test]
    fn wrap_lines_respects_max_width() {
        // Fake metric: 6px per character.
        let w = |s: &str| s.chars().count() as f32 * 6.0;
        let lines = wrap_lines("aaa bb cccc d", 30.0, w);
        // Greedy: "aaa bb" would be 36px > 30, "bb cccc" too, "cccc d" too.
        assert_eq!(lines, ["aaa", "bb", "cccc", "d"]);
        // A width that fits everything stays on one line.
        assert_eq!(wrap_lines("aaa bb cccc d", 90.0, w), ["aaa bb cccc d"]);
    }
}

//! Now-playing screen furniture state (PSP scene `MainView`, Phase 8).
//!
//! Separate from the card-stack state model (`scene.rs`) and the grid
//! (`channels.rs`): this module owns the screen furniture — the text
//! block's metadata and change-fade, the play/favourite toggles, and
//! the caption-chip state machine. Provenance per element is in
//! `docs/PHASE8_NOW_PLAYING_SCREEN_REPORT.md` §2.
//!
//! Caption-bar behavior follows the production web shell (the reference
//! for this shell, AGENTS.md §6): the full action set is always shown —
//! it does NOT collapse to a single `[O] Options` hint while idle — and
//! the set is state-dependent (Pause↔Play, Favourite↔Unfavourite) plus a
//! distinct pending set (Confirm/Cancel/Prev/Next) while a two-step
//! candidate is staged. The earlier PSP-era idle-collapse (report §4.3,
//! IMG_7510/7511/7513, demo_ref_video 59–69 s) is intentionally not
//! reproduced; its timer (`full_until`) is kept only for the debug seam.
//!
//! PoC decisions (documented in the report §4.3–4.5): keyboard chip
//! labels (Phase 6 precedent), simulated playback (no audio in the PoC),
//! and deterministic fabricated dot-grid membership (no classification
//! data in the PoC).

use crate::tokens::motion::ENTER_NP_MS;

/// Full-caption visibility after entry/last action, ms. PoC decision
/// (PSP evidence bounds it to ≈2 s; the exact PSP timer is data-driven
/// and not in the frozen reconstruction).
pub const CAPTION_FULL_MS: f64 = 2000.0;

/// Caption chip group: key label + description (rendered by
/// `render::Renderer::draw_np_chips`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chip {
    pub key: &'static str,
    pub desc: &'static str,
}

/// Furniture state for the now-playing screen.
#[derive(Debug, Clone)]
pub struct NpView {
    /// Simulated playback (PoC has no audio): START/Space toggles; the
    /// Pause/Play caption desc follows (production state-aware chip).
    pub playing: bool,
    /// Favourite flag for the current track (↑/F).
    pub favourite: bool,
    /// A two-step selection candidate is staged in the big slot (the card
    /// stack's `pending`). Drives the pending caption set (controls.ts:
    /// `captionsFor` pending branch). Synced from `SceneState::pending`
    /// every frame by the app loop.
    pub pending: bool,
    /// Full caption set visible while `now < full_until`.
    ///
    /// VESTIGIAL: the earlier PoC collapsed the caption bar to a single
    /// `[O] Options` hint after `CAPTION_FULL_MS` idle (PSP evidence). The
    /// production web shell never collapses — it always shows the full
    /// action set — so `chips()` now follows the web and ignores this
    /// timer; the field is kept only for the debug seam in `main.rs`.
    full_until: f64,
    /// Screen-entry time (fadeUp for text block + dot grid).
    enter_t: f64,
    /// Last text-block change time (fadeUp replay on track change).
    text_t: f64,
    /// Last observed queue position (`sync_pos` detects changes).
    last_pos: usize,
}

impl NpView {
    /// Initial state: the fade timers start already saturated (the PoC
    /// boots with the furniture present; the fadeUp replay is driven by
    /// `enter`/`sync_pos`), and the full caption set is fresh.
    pub fn new(now: f64) -> Self {
        NpView {
            playing: true,
            favourite: false,
            pending: false,
            full_until: now + CAPTION_FULL_MS,
            enter_t: now - ENTER_NP_MS,
            text_t: now - ENTER_NP_MS,
            last_pos: 0,
        }
    }

    /// (Re-)enter the screen: fadeUp restarts, full caption re-shows.
    pub fn enter(&mut self, now: f64) {
        self.enter_t = now;
        self.note_action(now);
    }

    /// Any action re-shows the full caption set (PSP behavior: the
    /// collapsed `△ Options` hint only survives while idle).
    pub fn note_action(&mut self, now: f64) {
        self.full_until = now + CAPTION_FULL_MS;
    }

    pub fn toggle_play(&mut self, now: f64) {
        self.playing = !self.playing;
        self.note_action(now);
    }

    pub fn toggle_favourite(&mut self, now: f64) {
        self.favourite = !self.favourite;
        self.note_action(now);
    }

    /// Track the queue position; a change replays the text-block fadeUp
    /// (production keys `.np-text` by track id) and re-shows the full
    /// caption.
    pub fn sync_pos(&mut self, pos: usize, now: f64) {
        if pos != self.last_pos {
            self.last_pos = pos;
            self.text_t = now;
            self.note_action(now);
        }
    }

    /// True while the (vestigial) full-caption window is open. No longer
    /// consulted by `chips()` — the web shell never collapses the caption
    /// bar — but kept alongside `note_action`/`full_until` for the debug
    /// seam and the Phase 8 provenance tests.
    #[allow(dead_code)]
    pub fn caption_full(&self, now: f64) -> bool {
        now < self.full_until
    }

    /// The caption chip set for this frame. Mirrors the production web
    /// shell's desktop now-playing table (`controls.ts` `captionsFor`,
    /// non-pending branch): the full seven-action set, always shown — the
    /// web shell never collapses it (AGENTS.md §6: match the web shell).
    /// While a two-step candidate is staged (`pending`), the pending set
    /// (Confirm / Cancel / Prev / Next) replaces it, exactly as the web
    /// does.
    pub fn chips(&self, _now: f64) -> Vec<Chip> {
        if self.pending {
            vec![
                Chip {
                    key: "Space",
                    desc: "Confirm",
                },
                Chip {
                    key: "Esc",
                    desc: "Cancel",
                },
                Chip {
                    key: "←",
                    desc: "Prev",
                },
                Chip {
                    key: "→",
                    desc: "Next",
                },
            ]
        } else {
            vec![
                Chip {
                    key: "Esc",
                    desc: "Change Channels",
                },
                Chip {
                    key: "Space",
                    desc: if self.playing { "Pause" } else { "Play" },
                },
                Chip {
                    key: "←",
                    desc: "Prev",
                },
                Chip {
                    key: "→",
                    desc: "Next",
                },
                Chip {
                    key: "F",
                    desc: if self.favourite {
                        "Unfavourite"
                    } else {
                        "Favourite"
                    },
                },
                Chip {
                    key: "C",
                    desc: "Add Music",
                },
                Chip {
                    key: "O",
                    desc: "Options",
                },
            ]
        }
    }

    /// fadeUp progress for the text block (0 → 1 over `enterNowPlayingMs`),
    /// keyed by the later of screen entry and last track change.
    pub fn text_fade(&self, now: f64) -> f32 {
        fade_progress(self.enter_t.max(self.text_t), now)
    }

    /// fadeUp progress for the dot grid (screen entry only).
    pub fn grid_fade(&self, now: f64) -> f32 {
        fade_progress(self.enter_t, now)
    }

    /// Marquee phase origin: the time of the last text-block (re)mount.
    /// The web shell pins every `.marquee` animation to a shared
    /// `DocumentTimeline` at mount (NowPlaying.tsx `sharedTimeline`),
    /// and `.np-text` remounts per track — so the origin is the
    /// track-change time (`text_t`), NOT the screen-entry time (going
    /// back from the channel grid only dims the layer; the marquee
    /// keeps its phase). All lines (title, second, reflection copies)
    /// share this origin → lockstep, as on the web.
    pub fn text_origin(&self) -> f64 {
        self.text_t
    }

    /// The empty-library caption set (controls.ts `captionsFor`
    /// `"empty"` branch, desktop): a single `[Space] Import Music…`
    /// chip. The web swaps the whole strip per screen; this is the
    /// non-now-playing set the PoC needs.
    pub fn import_chips() -> Vec<Chip> {
        vec![Chip {
            key: "Space",
            desc: "Import Music…",
        }]
    }
}

fn fade_progress(t0: f64, now: f64) -> f32 {
    ((now - t0) / ENTER_NP_MS).clamp(0.0, 1.0) as f32
}

/// Dot-grid membership: 13 dots in `tokens::CHANNEL_HUES` order.
///
/// PoC decision (report §4.5): the PoC has no classification data, so
/// membership is fabricated deterministically — the current channel's
/// dot plus two id-derived dots are on. Furniture only; carries no
/// classification meaning.
pub fn dots(track_id: usize, channel: Option<usize>) -> [bool; 13] {
    let mut on = [false; 13];
    on[track_id % 13] = true;
    on[(track_id * 5 + 3) % 13] = true;
    on[(track_id * 7 + 9) % 13] = true;
    if let Some(c) = channel {
        on[c % 13] = true;
    }
    on
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caption_full_on_entry_then_collapses() {
        let v = NpView::new(0.0);
        assert!(v.caption_full(0.0));
        assert!(v.caption_full(CAPTION_FULL_MS - 1.0));
        assert!(!v.caption_full(CAPTION_FULL_MS + 1.0));
    }

    #[test]
    fn action_reshows_full_caption() {
        let mut v = NpView::new(0.0);
        v.note_action(3_000.0);
        assert!(v.caption_full(3_000.0));
        assert!(v.caption_full(4_999.0));
        assert!(!v.caption_full(5_001.0));
    }

    #[test]
    fn full_chips_match_web_seven_chip_table() {
        // controls.ts `captionsFor` desktop now-playing, non-pending:
        // Esc/Space/←/→/F/C/O, state-aware Pause|Play and Favourite|
        // Unfavourite.
        let mut v = NpView::new(0.0);
        let c = v.chips(0.0);
        let keys: Vec<&str> = c.iter().map(|x| x.key).collect();
        assert_eq!(keys, ["Esc", "Space", "←", "→", "F", "C", "O"]);
        assert_eq!(c[0].desc, "Change Channels");
        assert_eq!(c[1].desc, "Pause");
        assert_eq!(c[2].desc, "Prev");
        assert_eq!(c[3].desc, "Next");
        assert_eq!(c[4].desc, "Favourite");
        assert_eq!(c[5].desc, "Add Music");
        assert_eq!(c[6].desc, "Options");
        v.toggle_play(10.0);
        assert_eq!(v.chips(10.0)[1].desc, "Play");
        v.toggle_favourite(20.0);
        assert_eq!(v.chips(20.0)[4].desc, "Unfavourite");
    }

    #[test]
    fn pending_chips_are_confirm_cancel_prev_next() {
        // controls.ts `captionsFor` pending branch: a staged candidate
        // swaps in Confirm / Cancel / Prev / Next.
        let mut v = NpView::new(0.0);
        v.pending = true;
        let c = v.chips(0.0);
        let keys: Vec<&str> = c.iter().map(|x| x.key).collect();
        assert_eq!(keys, ["Space", "Esc", "←", "→"]);
        assert_eq!(c[0].desc, "Confirm");
        assert_eq!(c[1].desc, "Cancel");
        assert_eq!(c[2].desc, "Prev");
        assert_eq!(c[3].desc, "Next");
        // The full set never collapses (web parity): still 7 chips when
        // not pending, regardless of idle time.
        v.pending = false;
        assert_eq!(v.chips(10_000.0).len(), 7);
    }

    #[test]
    fn toggles_do_not_change_playback_semantics_elsewhere() {
        let mut v = NpView::new(0.0);
        assert!(v.playing);
        v.toggle_play(0.0);
        assert!(!v.playing);
        v.toggle_play(0.0);
        assert!(v.playing);
    }

    #[test]
    fn track_change_replays_text_fade_only() {
        let mut v = NpView::new(0.0);
        // `new` starts with the fade saturated (boots present).
        assert_eq!(v.text_fade(0.0), 1.0);
        v.sync_pos(1, 5_000.0);
        assert_eq!(v.text_fade(5_000.0), 0.0);
        assert_eq!(v.text_fade(5_120.0), 0.5);
        assert_eq!(v.text_fade(5_240.0), 1.0);
        // dot grid fade is keyed to screen entry only: unaffected.
        assert_eq!(v.grid_fade(5_000.0), 1.0);
        // same pos: no replay.
        v.sync_pos(1, 6_000.0);
        assert_eq!(v.text_fade(6_000.0), 1.0);
    }

    /// The marquee phase origin follows track changes only — screen
    /// (re-)entry and toggles must NOT restart it (the web dims the
    /// layer without remounting `.np-text`; only a track change
    /// remounts and restarts every pinned animation).
    #[test]
    fn marquee_origin_tracks_track_changes_only() {
        let mut v = NpView::new(0.0);
        // Boots "already mounted": the origin predates the capture.
        assert_eq!(v.text_origin(), -crate::tokens::motion::ENTER_NP_MS);
        v.sync_pos(1, 5_000.0);
        assert_eq!(v.text_origin(), 5_000.0);
        v.sync_pos(1, 6_000.0); // same pos: no restart
        assert_eq!(v.text_origin(), 5_000.0);
        v.enter(7_000.0); // grid → NP re-entry: dim only, no restart
        assert_eq!(v.text_origin(), 5_000.0);
        v.toggle_play(8_000.0);
        v.toggle_favourite(9_000.0);
        assert_eq!(v.text_origin(), 5_000.0);
        v.sync_pos(2, 10_000.0);
        assert_eq!(v.text_origin(), 10_000.0);
    }

    #[test]
    fn dots_are_deterministic_and_include_channel() {
        // The dot table and the hue table must stay in lockstep.
        assert_eq!(dots(0, None).len(), crate::tokens::CHANNEL_HUES.len());
        let a = dots(2, Some(11));
        let b = dots(2, Some(11));
        assert_eq!(a, b);
        assert!(a[11]);
        assert!(a[2]);
        assert!(a[(2 * 5 + 3) % 13]);
        assert!(a[(2 * 7 + 9) % 13]);
        // exactly the fabricated set (3 id-dots, channel may overlap)
        assert!(a.iter().filter(|x| **x).count() >= 3 && a.iter().filter(|x| **x).count() <= 4);
    }
}

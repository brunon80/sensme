//! Now-playing scene state: the queue position, the two-step pending
//! selection (App.tsx `next`/`prev`/`confirmPending`), the per-card target
//! feed (NowPlaying.tsx target construction) and the 520 ms eased tweens
//! (cards3d.ts `setTargets`/`apply`). Rendering reads only the tweened
//! `cur` values, so screenshots at a given simulation time are exact.

use crate::slotmodel::{card_geom, slot_chain, slot_for, CardGeom, Slot};
use crate::tokens::motion::NP_STEP_MS;
use crate::tokens::np;
use crate::tween::step_ease;

/// Tweened card state (cards3d.ts `Tween`).
#[derive(Debug, Clone, Copy)]
pub struct TweenVals {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub tilt: f32,
    pub opacity: f32,
}

/// One live card: identity, current integer slot target, and the tween.
#[derive(Debug, Clone)]
pub struct CardState {
    /// Queue index — the stable card identity (reference uses record id).
    pub id: usize,
    /// Integer slot offset of the current target (−1 = gliding out).
    pub k: i32,
    pub from: TweenVals,
    pub to: TweenVals,
    pub cur: TweenVals,
    /// Simulation time (ms) the tween started at.
    pub t0: f64,
}

/// The now-playing stack state for a fixed queue of `len` tracks.
pub struct Scene {
    pub len: usize,
    pub pos: usize,
    pub pending: Option<usize>,
    pub aspect: f32,
    slots: Vec<Slot>,
    cards: Vec<CardState>,
}

/// A card target as fed to the renderer (reference `CardTarget`).
#[derive(Debug, Clone, Copy)]
pub struct CardTarget {
    pub id: usize,
    pub k: i32,
    pub slot: Slot,
    pub geom: CardGeom,
}

impl Scene {
    pub fn new(len: usize, aspect: f32) -> Self {
        let mut s = Self {
            len,
            pos: 0,
            pending: None,
            aspect,
            slots: slot_chain(aspect),
            cards: Vec::new(),
        };
        s.rebuild(0.0);
        s
    }

    // ---- navigation (App.tsx semantics) ----

    /// Rebind the stack to a new queue length (channel change in Phase 9):
    /// clears live cards, resets to pos 0 with no pending candidate, and
    /// rebuilds the target feed. The tween machinery is unchanged.
    pub fn reset(&mut self, len: usize, now: f64) {
        self.len = len.max(1);
        self.pos = 0;
        self.pending = None;
        self.cards.clear();
        self.rebuild(now);
    }

    /// Rebind the stack to a new queue length while KEEPING the current
    /// position (missing-file eviction: the queue shrinks by the removed
    /// index, so the same position now holds the NEXT track). `pos` and
    /// `pending` clamp to the new length; live cards re-target like any
    /// other rebind.
    pub fn rebind(&mut self, len: usize, now: f64) {
        self.len = len.max(1);
        self.pos = self.pos.min(self.len - 1);
        self.pending = self.pending.map(|p| p.min(self.len - 1));
        self.rebuild(now);
    }

    /// `→` / L-staging right: stage the next track as the candidate.
    pub fn next(&mut self, now: f64) {
        let base = self.pending.unwrap_or(self.pos);
        if base + 1 >= self.len {
            return;
        }
        self.pending = Some(base + 1);
        self.rebuild(now);
    }

    /// `←` / L-staging left: stage the previous track.
    pub fn prev(&mut self, now: f64) {
        let base = self.pending.unwrap_or(self.pos);
        if base == 0 {
            return;
        }
        self.pending = Some(base - 1);
        self.rebuild(now);
    }

    /// START/Enter: confirm the staged candidate (play toggle is out of
    /// scope: no audio in the PoC).
    pub fn confirm(&mut self, now: f64) {
        if let Some(p) = self.pending.take() {
            self.pos = p;
            self.rebuild(now);
        }
    }

    /// Esc: cancel the staged candidate.
    pub fn cancel(&mut self, now: f64) {
        if self.pending.take().is_some() {
            self.rebuild(now);
        }
    }

    /// Mouse click on a card (App.tsx `onNpCardClick`): clicking the
    /// current/candidate card confirms a pending candidate (play is a
    /// no-op without audio); clicking a side card stages it.
    pub fn click(&mut self, idx: usize, now: f64) {
        if idx >= self.len {
            return;
        }
        if idx == self.pending.unwrap_or(self.pos) {
            self.confirm(now);
        } else {
            self.pending = Some(idx);
            self.rebuild(now);
        }
    }

    // ---- target feed (NowPlaying.tsx) ----

    /// True while no cards are live (the boot/empty screens show no
    /// card stack — the web unmounts the Now-Playing content with an
    /// empty queue).
    pub fn is_empty(&self) -> bool {
        self.cards.is_empty()
    }

    /// Drop every live card without rebinding the queue (`reset`
    /// clamps `len` to ≥ 1 and would re-create a card): the boot and
    /// empty screens draw the backdrop + water only.
    pub fn clear_cards(&mut self) {
        self.cards.clear();
    }

    /// Targets for the current (pos, pending): the outgoing card (k=−1)
    /// plus every slot that reaches the right edge.
    pub fn targets(&self) -> Vec<CardTarget> {
        let base = self.pending.unwrap_or(self.pos);
        let pending = self.pending.is_some();
        let mut out = Vec::new();
        for k in -1..self.slots.len() as i32 {
            let idx = base as i32 + k;
            if idx < 0 || idx as usize >= self.len {
                continue; // non-cyclic: clamp at the ends
            }
            let slot = match slot_for(k, pending, &self.slots, self.aspect) {
                Some(s) => s,
                None => continue,
            };
            let staged = k == 0 && pending;
            let geom = card_geom(&slot, k as f32, staged);
            out.push(CardTarget {
                id: idx as usize,
                k,
                slot,
                geom,
            });
        }
        out
    }

    /// Queue indices whose artwork should be resident: every card the
    /// scene can draw — the outgoing card (k=-1), every visible slot
    /// (k=0..slots.len()-1), and the next card about to enter
    /// (k=slots.len()) — clamped to the queue length.
    ///
    /// Prefetching this set (rather than a fixed numeric window) means a
    /// visible card never draws the placeholder while its bytes are in
    /// flight, whatever the slot-chain length, and navigation requests an
    /// entering card's art one slot before it slides in. The set is
    /// derived from the same (pos, pending) pair `targets()` uses, so it
    /// tracks the stack exactly.
    pub fn prefetch_indices(&self, queue_len: usize) -> Vec<usize> {
        let base = self.pending.unwrap_or(self.pos) as i32;
        // One past the last visible slot: the next card to enter.
        let hi = self.slots.len() as i32;
        let mut out = Vec::with_capacity((hi + 2).max(0) as usize);
        for k in -1..=hi {
            let idx = base + k;
            if idx >= 0 && (idx as usize) < queue_len {
                out.push(idx as usize);
            }
        }
        out
    }

    /// cards3d.ts `setTargets`: new cards appear at their target; changed
    /// targets restart the tween from the current values.
    fn rebuild(&mut self, now: f64) {
        for t in self.targets() {
            let to = TweenVals {
                x: t.slot.center_x,
                y: t.geom.center_y,
                scale: t.slot.scale,
                tilt: t.geom.tilt,
                opacity: t.slot.opacity,
            };
            match self.cards.iter_mut().find(|c| c.id == t.id) {
                Some(st) => {
                    st.k = t.k;
                    if st.to.x != to.x
                        || st.to.y != to.y
                        || st.to.scale != to.scale
                        || st.to.tilt != to.tilt
                        || st.to.opacity != to.opacity
                    {
                        st.from = st.cur;
                        st.to = to;
                        st.t0 = now;
                    }
                }
                None => {
                    self.cards.push(CardState {
                        id: t.id,
                        k: t.k,
                        from: to,
                        to,
                        cur: to,
                        t0: now,
                    });
                }
            }
        }
        // Drop cards no longer in the target set.
        let live: Vec<usize> = self.targets().into_iter().map(|t| t.id).collect();
        self.cards.retain(|c| live.contains(&c.id));
    }

    /// cards3d.ts `update`/`apply`: advance every tween to simulation time
    /// `now` (ms).
    pub fn update(&mut self, now: f64) {
        let ease = step_ease();
        for st in &mut self.cards {
            let p = 1.0f64.min((now - st.t0) / NP_STEP_MS);
            let e = ease(p) as f32;
            let f = st.from;
            let t = st.to;
            st.cur.x = f.x + (t.x - f.x) * e;
            st.cur.y = f.y + (t.y - f.y) * e;
            st.cur.scale = f.scale + (t.scale - f.scale) * e;
            st.cur.tilt = f.tilt + (t.tilt - f.tilt) * e;
            st.cur.opacity = f.opacity + (t.opacity - f.opacity) * e;
        }
    }

    /// Live cards with their painter's-order key (reference renderOrder =
    /// 10 − |k|; ties keep target-feed order, k=−1 before k=+1).
    pub fn draw_order(&self) -> Vec<&CardState> {
        let mut v: Vec<&CardState> = self.cards.iter().collect();
        v.sort_by_key(|c| (10 - c.k.abs(), c.k));
        v
    }

    /// tiltFix: yaw foreshortening compensation from the INSTANTANEOUS tilt
    /// (cards3d.ts `apply`), so projected width never leads the height.
    pub fn tilt_fix(tilt_deg: f32) -> f32 {
        let rad = tilt_deg.to_radians();
        np::TILT_FIX_MAX.min(1.0 + (1.0 / rad.cos() - 1.0) * np::TILT_FIX)
    }

    /// Look up a live card by queue index (used by tests and diagnostics).
    #[allow(dead_code)]
    pub fn card(&self, id: usize) -> Option<&CardState> {
        self.cards.iter().find(|c| c.id == id)
    }

    /// Transition progress of the most recently restarted tween (0..1),
    /// for the snapshot diagnostics.
    pub fn transition_progress(&self, now: f64) -> f64 {
        self.cards
            .iter()
            .map(|c| 1.0f64.min((now - c.t0) / NP_STEP_MS))
            .fold(0.0, f64::max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASPECT: f32 = 480.0 / 272.0;

    #[test]
    fn initial_state_is_settled_at_pos_zero() {
        let s = Scene::new(6, ASPECT);
        assert_eq!(s.pos, 0);
        assert_eq!(s.pending, None);
        // k=-1 does not exist at pos 0 (non-cyclic).
        assert!(s.draw_order().iter().all(|c| c.k >= 0));
        let front = s.card(0).unwrap();
        assert_eq!(front.k, 0);
        assert!((front.cur.scale - 1.0).abs() < 1e-6);
        assert!((front.cur.tilt - 31.5).abs() < 1e-6);
    }

    #[test]
    fn two_step_navigation_stages_then_confirms() {
        let mut s = Scene::new(6, ASPECT);
        s.next(0.0);
        assert_eq!(s.pending, Some(1));
        // Staged candidate: slot 0 at pendingScale, slot-1 yaw angle.
        let staged = s.card(1).unwrap();
        assert_eq!(staged.k, 0);
        assert!((staged.to.scale - np::PENDING_SCALE).abs() < 1e-6);
        assert!((staged.to.tilt + 7.0).abs() < 1e-6);
        // The old front card glides out at k=-1, fading to 0.
        let out = s.card(0).unwrap();
        assert_eq!(out.k, -1);
        assert!((out.to.opacity - np::PREV_OPACITY).abs() < 1e-9);

        s.confirm(520.0);
        assert_eq!(s.pos, 1);
        assert_eq!(s.pending, None);
        let front = s.card(1).unwrap();
        assert!((front.to.scale - 1.0).abs() < 1e-6);
        assert!((front.to.tilt - 31.5).abs() < 1e-6);
    }

    #[test]
    fn navigation_clamps_at_queue_ends() {
        let mut s = Scene::new(6, ASPECT);
        s.prev(0.0);
        assert_eq!(s.pending, None); // cannot go below 0
        for _ in 0..10 {
            s.next(0.0);
            s.confirm(0.0);
        }
        assert_eq!(s.pos, 5); // clamped at the end
        s.next(0.0);
        assert_eq!(s.pending, None);
    }

    /// Prefetch window = every drawable card (outgoing + all visible
    /// slots + the next entering), clamped to the queue — the whole
    /// on-screen stack, not a fixed numeric window.
    #[test]
    fn prefetch_indices_cover_the_drawn_stack_and_clamp() {
        let scene = Scene::new(40, ASPECT);
        let slots_len = scene.slots.len();
        // pos 0, no pending: k=-1 clamps away → indices 0..=slots.len().
        let idx = scene.prefetch_indices(40);
        assert!(idx.contains(&0));
        assert!(idx.contains(&slots_len), "next-entering card must prefetch");
        assert!(!idx.contains(&(slots_len + 1)));
        assert_eq!(idx.len(), slots_len + 1);

        // Pending staged at 5: the window shifts to base=5 (outgoing=4).
        let mut s2 = Scene::new(40, ASPECT);
        s2.pending = Some(5);
        let idx2 = s2.prefetch_indices(40);
        assert!(idx2.contains(&4)); // outgoing card keeps its cover
        assert!(idx2.contains(&5));
        assert!(idx2.contains(&(5 + slots_len)));

        // Queue shorter than the chain: only real indices.
        let s3 = Scene::new(3, ASPECT);
        assert_eq!(s3.prefetch_indices(3), vec![0, 1, 2]);
    }

    /// Missing-file eviction: the queue loses one entry and `rebind` keeps
    /// the position, so the same index now holds the NEXT track (play next).
    #[test]
    fn rebind_keeps_position_and_clamps_to_the_new_length() {
        let mut s = Scene::new(6, ASPECT);
        // Stage + confirm to pos 2.
        s.next(0.0);
        s.confirm(0.0);
        s.next(0.0);
        s.confirm(520.0);
        assert_eq!(s.pos, 2);

        // Evict a track before the current one: the queue shrinks to 5 and
        // the same index stays valid — it now holds what was next.
        s.rebind(5, 1_040.0);
        assert_eq!(s.len, 5);
        assert_eq!(s.pos, 2);
        assert_eq!(s.pending, None);

        // Evicting the LAST track clamps the position to the new end
        // (there is no "next": playback continues on what remains).
        let mut s2 = Scene::new(3, ASPECT);
        s2.next(0.0);
        s2.confirm(0.0);
        s2.next(0.0);
        s2.confirm(0.0);
        assert_eq!(s2.pos, 2);
        s2.rebind(2, 10.0);
        assert_eq!(s2.pos, 1);

        // A pending candidate is clamped too, never left out of range.
        let mut s3 = Scene::new(4, ASPECT);
        s3.next(0.0);
        s3.next(0.0);
        s3.next(0.0);
        assert_eq!(s3.pending, Some(3));
        s3.rebind(2, 20.0);
        assert_eq!(s3.pending, Some(1));
    }

    #[test]
    fn re_navigation_during_transition_retargets_from_current() {
        let mut s = Scene::new(6, ASPECT);
        s.next(0.0);
        s.update(260.0); // mid-morph
        s.confirm(260.0); // retargets from the mid-morph values
        let front = s.card(1).unwrap();
        // from == the mid-morph cur, so no jump discontinuity:
        let mid = s.card(1).unwrap().cur;
        assert!((front.from.x - mid.x).abs() < 1e-9);
        s.update(780.0); // 520 ms after the confirm
        let front = s.card(1).unwrap();
        assert!((front.cur.scale - 1.0).abs() < 1e-6);
    }

    #[test]
    fn tween_endpoints_are_exact() {
        let mut s = Scene::new(6, ASPECT);
        s.next(1000.0);
        s.update(1520.0); // exactly NP_STEP_MS later
        let staged = s.card(1).unwrap();
        assert_eq!(staged.cur.scale, staged.to.scale);
        assert_eq!(staged.cur.x, staged.to.x);
    }

    #[test]
    fn tween_midpoint_matches_easing() {
        let mut s = Scene::new(6, ASPECT);
        s.next(0.0);
        s.update(260.0); // 50% of 520 ms
        let staged = s.card(1).unwrap();
        let e = step_ease()(0.5) as f32;
        let want = staged.from.scale + (staged.to.scale - staged.from.scale) * e;
        assert!((staged.cur.scale - want).abs() < 1e-6);
    }

    #[test]
    fn tilt_fix_bounds() {
        assert!((super::Scene::tilt_fix(0.0) - 1.0).abs() < 1e-9);
        // At -42 deg: 1 + (1/cos42 - 1)*0.55 = 1.1901...
        let f = Scene::tilt_fix(-42.0);
        assert!(f > 1.19 && f < 1.20);
        // Never exceeds tiltFixMax.
        assert!(Scene::tilt_fix(89.0) <= np::TILT_FIX_MAX + 1e-6);
    }

    #[test]
    fn click_stages_side_card_and_confirms_current() {
        let mut s = Scene::new(6, ASPECT);
        s.click(3, 0.0);
        assert_eq!(s.pending, Some(3));
        s.click(3, 0.0);
        assert_eq!(s.pos, 3);
        assert_eq!(s.pending, None);
    }

    #[test]
    fn draw_order_is_far_first_with_outgoing_before_plus_one() {
        let mut s = Scene::new(6, ASPECT);
        s.next(0.0);
        s.confirm(0.0);
        let order = s.draw_order();
        let keys: Vec<(i32, i32)> = order.iter().map(|c| (10 - c.k.abs(), c.k)).collect();
        let mut sorted = keys.clone();
        sorted.sort();
        assert_eq!(
            keys, sorted,
            "painter order must be ascending renderOrder, k=-1 before k=+1"
        );
        assert!(keys.iter().any(|(_, k)| *k == -1));
    }

    /// Stability under repeated transitions (Phase 3 §2): 300
    /// pseudo-random navigation operations (deterministic LCG), each
    /// followed by frame updates, must keep every invariant the renderer
    /// relies on: bounded pos/pending, finite tween values, opacity in
    /// 0..=1, and a settled scene after quiescing.
    #[test]
    fn repeated_transitions_stay_stable() {
        let mut s = Scene::new(6, ASPECT);
        let mut rng: u64 = 0x5DEECE66D;
        let mut rand = move |n: u64| {
            rng = rng
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407)
                >> 17;
            rng % n
        };
        let mut now = 0.0f64;
        for _ in 0..300 {
            match rand(6) {
                0 => s.next(now),
                1 => s.prev(now),
                2 => s.confirm(now),
                3 => s.cancel(now),
                4 => {
                    let idx = rand(s.len as u64) as usize;
                    s.click(idx, now);
                }
                _ => {}
            }
            assert!(s.pos < s.len);
            assert!(s.pending.is_none_or(|p| p < s.len));
            // Advance a few frames.
            for _ in 0..4 {
                now += 16.7;
                s.update(now);
            }
            for c in &s.cards {
                let v = [c.cur.x, c.cur.y, c.cur.scale, c.cur.tilt, c.cur.opacity];
                for x in v {
                    assert!(x.is_finite(), "non-finite tween value in card {}", c.id);
                }
                assert!(
                    c.cur.opacity >= 0.0 && c.cur.opacity <= 1.0,
                    "opacity {} out of range in card {}",
                    c.cur.opacity,
                    c.id
                );
                assert!(c.cur.scale > 0.0, "scale must stay positive");
            }
        }
        // Quiesce: after a full transition duration the scene must settle
        // exactly on its targets.
        now += 600.0;
        s.update(now);
        for c in &s.cards {
            assert_eq!(c.cur.x, c.to.x, "card {} not settled (x)", c.id);
            assert_eq!(c.cur.scale, c.to.scale, "card {} not settled (scale)", c.id);
            assert_eq!(c.cur.opacity, c.to.opacity, "card {} not settled", c.id);
        }
    }
}

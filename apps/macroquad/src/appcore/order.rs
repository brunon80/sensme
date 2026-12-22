//! Persistent per-channel pseudo-random play order.
//!
//! The library scan walks the directory tree sequentially, so track ids —
//! and therefore the old id-sorted Now-Playing queue — arrive album by
//! album. This module gives every channel a pseudo-random play order that
//! is **saved**: generated once per channel (Fisher–Yates over a
//! system-entropy seed — "fake" random: random-looking, but stable forever
//! after persistence), reused on every re-entry, and kept in sync with
//! library changes — deleted ids lose their position, new ids are inserted
//! at deterministic pseudo-random positions. The order itself never
//! re-shuffles in place.
//!
//! `Entry::Newly` is excluded by design: its order is recency-based, and
//! that is its identity.
//!
//! Pure logic over the snapshot + settings — no worker, no audio device —
//! so every contract here is unit-testable.

use std::collections::HashSet;
use std::hash::{BuildHasher, Hasher};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::channels::Entry;

use super::candidate_ids;
use super::model::LibrarySnapshot;
use super::settings::PersistedSettings;

/// Ensure `entry`'s saved order covers the current library, mutating
/// `settings` in place. Returns `true` when `settings` changed (the caller
/// should persist).
///
/// - **First visit** (or after a wipe/rebuild, where no saved id is a
///   current candidate): generate a full Fisher–Yates shuffle from a
///   system-entropy seed and save it.
/// - **Deleted tracks**: pruned from the saved order — their position is
///   gone, the rest keeps its relative order.
/// - **New tracks**: inserted at deterministic pseudo-random positions (a
///   hash of the entry key + the track id), so they spread through the
///   queue instead of clumping at the tail.
pub fn ensure_channel_order(
    settings: &mut PersistedSettings,
    snapshot: &LibrarySnapshot,
    entry: Entry,
) -> bool {
    if entry == Entry::Newly {
        return false; // recency order — that IS its identity
    }
    let key = entry.key();
    let cands = candidate_ids(snapshot, settings, entry);
    if cands.is_empty() {
        // Empty channel: nothing to order (deletion sync is
        // `prune_channel_orders`' job; a re-populated channel takes the
        // fresh-generation path below).
        return false;
    }

    let order = settings.channel_orders.entry(key.to_string()).or_default();
    let cand_set: HashSet<u64> = cands.iter().copied().collect();

    // First visit, or every saved id died (wipe/rebuild): no saved order to
    // preserve → generate a fresh shuffle.
    if order.iter().all(|id| !cand_set.contains(id)) {
        let mut v = cands;
        shuffle_seeded(&mut v, random_seed());
        *order = v;
        return true;
    }

    // A saved order exists: prune deleted ids, insert new ones.
    let before = order.len();
    order.retain(|id| cand_set.contains(id));
    let mut changed = order.len() != before;

    let have: HashSet<u64> = order.iter().copied().collect();
    for id in cands {
        if have.contains(&id) {
            continue;
        }
        // Deterministic spread: the position hashes from the entry key +
        // track id over the GROWING list, so each inserted track lands at a
        // stable pseudo-random spot independent of when it was scanned, and
        // the existing order is never disturbed.
        let pos = (insert_hash(key, id) as usize) % (order.len() + 1);
        order.insert(pos, id);
        changed = true;
    }
    changed
}

/// Prune every saved order against the current snapshot: deleted/evicted
/// ids lose their position immediately, without waiting for their channel
/// to be re-entered. Returns `true` when `settings` changed.
///
/// This only drops globally dead ids. Per-entry candidate pruning (e.g. an
/// un-favourited track leaving the Favourites order) happens in
/// [`ensure_channel_order`] on the next visit — un-favouriting is a
/// settings change, not a library change, so no snapshot follows it.
pub fn prune_channel_orders(settings: &mut PersistedSettings, snapshot: &LibrarySnapshot) -> bool {
    if settings.channel_orders.is_empty() {
        return false;
    }
    let live: HashSet<u64> = snapshot.tracks.iter().map(|t| t.id).collect();
    let mut changed = false;
    for order in settings.channel_orders.values_mut() {
        let before = order.len();
        order.retain(|id| live.contains(id));
        if order.len() != before {
            changed = true;
        }
    }
    changed
}

/// Deterministic Fisher–Yates: same seed + same input → same permutation.
/// xorshift64 stream — no external RNG dependency; the order is generated
/// once and persisted, so stream quality only affects the initial spread.
fn shuffle_seeded(items: &mut [u64], seed: u64) {
    // A zero state would stall xorshift64; fold it to a constant instead.
    let mut s = if seed == 0 {
        0x9e37_79b9_7f4a_7c15
    } else {
        seed
    };
    let mut next = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    for i in (1..items.len()).rev() {
        let j = (next() % (i as u64 + 1)) as usize;
        items.swap(i, j);
    }
}

/// System-entropy seed for one-time order generation: mixed from the
/// nanosecond clock, the process id and a per-process random state, so two
/// runs (or two machines) never generate the same order — but once saved,
/// the order is stable forever. SplitMix64 finalizer spreads the entropy
/// into the low bits that `%` and the swaps consume.
fn random_seed() -> u64 {
    use std::collections::hash_map::RandomState;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let pid = u64::from(std::process::id());
    let salt: u64 = RandomState::new().build_hasher().finish();
    let mut z = nanos ^ (pid << 32) ^ salt;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// FNV-1a over the entry key + the track id's bytes → the insertion
/// position hash for a new track. Deterministic per (entry, id): the same
/// track always lands at the same relative spot in its channel's saved
/// order, independent of when it was scanned.
fn insert_hash(key: &str, id: u64) -> u64 {
    const PRIME: u64 = 0x100_0000_01b3;
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.bytes().chain(id.to_le_bytes()) {
        h ^= u64::from(b);
        h = h.wrapping_mul(PRIME);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::super::model::{ClassifiedTrack, N_CHANNELS};
    use super::*;

    /// Snapshot with every `id` belonging to channel `ch` only.
    fn snap_ch(ids: &[u64], ch: usize) -> LibrarySnapshot {
        LibrarySnapshot {
            tracks: ids
                .iter()
                .map(|&id| {
                    let mut channels = [false; N_CHANNELS];
                    channels[ch] = true;
                    ClassifiedTrack {
                        id,
                        path: format!("/m/{id}.mp3"),
                        title: format!("T{id}"),
                        artist: "A".into(),
                        album: "B".into(),
                        duration_ms: 1000,
                        modified_epoch: 0,
                        channels,
                        normalizer_gain: None,
                    }
                })
                .collect(),
        }
    }

    /// First visit generates a saved permutation; later visits keep it
    /// (never re-shuffled) and the queue follows it.
    #[test]
    fn first_visit_generates_and_later_visits_keep_the_order() {
        let ids: Vec<u64> = (1..=12).collect();
        let snap = snap_ch(&ids, 0);
        let mut s = PersistedSettings::default();
        assert!(ensure_channel_order(&mut s, &snap, Entry::Energetic));
        let first = s
            .channel_orders
            .get("energetic")
            .cloned()
            .expect("saved order");
        let mut sorted = first.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, ids, "the saved order is a permutation");
        // Re-entry: saved, not re-shuffled.
        assert!(!ensure_channel_order(&mut s, &snap, Entry::Energetic));
        assert_eq!(s.channel_orders.get("energetic"), Some(&first));
        // The queue plays in the saved order, not scan (id) order.
        let q = super::super::build_queue(&snap, &s, Entry::Energetic);
        assert_eq!(q.iter().map(|t| t.id).collect::<Vec<_>>(), first);
    }

    /// A deleted/evicted track loses its position in the saved list
    /// (pruned immediately on the snapshot change; a later visit is a
    /// no-op because the order is already in sync).
    #[test]
    fn deleted_track_loses_its_saved_position() {
        let mut s = PersistedSettings::default();
        s.channel_orders
            .insert("energetic".into(), vec![3, 1, 4, 2, 5]);
        // Track 4 deleted/evicted: gone from the snapshot.
        let snap = snap_ch(&[1, 2, 3, 5], 0);
        assert!(prune_channel_orders(&mut s, &snap));
        assert_eq!(s.channel_orders.get("energetic"), Some(&vec![3, 1, 2, 5]));
        assert!(!ensure_channel_order(&mut s, &snap, Entry::Energetic));
        // An empty saved-order map never reports a change.
        let mut empty = PersistedSettings::default();
        assert!(!prune_channel_orders(&mut empty, &snap));
    }

    /// New tracks insert at deterministic pseudo-random positions; the
    /// existing relative order is untouched, and the same input always
    /// produces the same result.
    #[test]
    fn new_track_inserts_without_reshuffling_the_saved_order() {
        let snap = snap_ch(&[2, 5, 7, 8, 9], 0); // 7 and 8 newly scanned
        let mut s = PersistedSettings::default();
        s.channel_orders.insert("energetic".into(), vec![5, 2, 9]);
        assert!(ensure_channel_order(&mut s, &snap, Entry::Energetic));
        let order = s.channel_orders.get("energetic").cloned().unwrap();
        assert_eq!(order.len(), 5);
        // Existing relative order preserved (subsequence check).
        let kept: Vec<u64> = order
            .iter()
            .copied()
            .filter(|id| [2, 5, 9].contains(id))
            .collect();
        assert_eq!(kept, vec![5, 2, 9]);
        // Deterministic: an identical second run lands the same way.
        let mut s2 = PersistedSettings::default();
        s2.channel_orders.insert("energetic".into(), vec![5, 2, 9]);
        assert!(ensure_channel_order(&mut s2, &snap, Entry::Energetic));
        assert_eq!(s2.channel_orders.get("energetic"), Some(&order));
    }

    /// A wipe/rebuild (every saved id dead) regenerates a fresh shuffled
    /// order over the new ids instead of falling back to scan order.
    #[test]
    fn wipe_regenerates_a_fresh_order() {
        let mut s = PersistedSettings::default();
        s.channel_orders.insert("energetic".into(), vec![1, 2, 3]);
        let snap = snap_ch(&[11, 12, 13], 0);
        assert!(ensure_channel_order(&mut s, &snap, Entry::Energetic));
        let mut order = s.channel_orders.get("energetic").cloned().unwrap();
        order.sort_unstable();
        assert_eq!(order, vec![11, 12, 13]);
    }

    /// The Favourites order tracks the favourites set: un-favourited ids
    /// are pruned on the next visit (favouriting is a settings change, so
    /// no snapshot follows it — the visit is the sync point).
    #[test]
    fn favourites_order_prunes_unfavoured_ids_on_visit() {
        let mut s = PersistedSettings::default();
        s.channel_orders.insert("favourites".into(), vec![2, 1, 3]);
        s.toggle_favourite(2); // only track 2 is a favourite now
        let snap = snap_ch(&[1, 2, 3], 0);
        assert!(ensure_channel_order(&mut s, &snap, Entry::Favourites));
        assert_eq!(s.channel_orders.get("favourites"), Some(&vec![2]));
    }

    /// `Newly` is never saved-ordered (recency is its identity), and an
    /// empty candidate set creates no entry.
    #[test]
    fn newly_is_never_ordered_and_empty_channels_are_noops() {
        let snap = snap_ch(&[1, 2], 0);
        let mut s = PersistedSettings::default();
        assert!(!ensure_channel_order(&mut s, &snap, Entry::Newly));
        assert!(s.channel_orders.is_empty());
        let empty = LibrarySnapshot::default();
        assert!(!ensure_channel_order(&mut s, &empty, Entry::Energetic));
        assert!(s.channel_orders.is_empty());
    }

    /// The seeded shuffle is deterministic per seed, seed-sensitive, and
    /// always a permutation.
    #[test]
    fn seeded_shuffle_is_deterministic_and_seed_sensitive() {
        let mut a: Vec<u64> = (1..=12).collect();
        let mut b: Vec<u64> = (1..=12).collect();
        shuffle_seeded(&mut a, 42);
        shuffle_seeded(&mut b, 42);
        assert_eq!(a, b);
        let mut c: Vec<u64> = (1..=12).collect();
        shuffle_seeded(&mut c, 43);
        assert_ne!(a, c, "two seeds produce different permutations");
        let mut sorted = a.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (1..=12).collect::<Vec<u64>>());
        // A zero seed must not stall the stream.
        let mut z: Vec<u64> = (1..=6).collect();
        shuffle_seeded(&mut z, 0);
        let mut sorted_z = z.clone();
        sorted_z.sort_unstable();
        assert_eq!(sorted_z, (1..=6).collect::<Vec<u64>>());
    }
}

//! Vendored-integrity gate (Phase 16, Gate A).
//!
//! Two independent guarantees:
//!   1. The five vendored production files are byte-identical to the Phase 14
//!      frozen release (SHA-256 pins below).
//!   2. The vendored crate still exposes the expected public API surface
//!      (compile-time: this test references every symbol the adapter depends on).
//!
//! SHA-256 is implemented here in pure `std` (no external dependency) so the
//! frozen `Cargo.toml` stays byte-identical. The implementation is first
//! self-validated against two NIST test vectors, then used to check the pins.

use std::fs;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// Pure-std SHA-256
// ---------------------------------------------------------------------------

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bitlen = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bitlen.to_be_bytes());

    for block in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(block[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, v) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(v);
        }
    }

    let mut out = [0u8; 32];
    for i in 0..8 {
        out[i * 4..i * 4 + 4].copy_from_slice(&h[i].to_be_bytes());
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

// ---------------------------------------------------------------------------
// Phase 14 pins
// ---------------------------------------------------------------------------

/// (relative path, expected SHA-256) for the complete production inventory.
const PINS: [(&str, &str); 5] = [
    (
        "Cargo.toml",
        "d22993b07220c07b99b70340851c07f32f887b84281b215eb3d7e04af32880c4",
    ),
    (
        "Cargo.lock",
        "ecbb549a9d4396057d7aac2add0363ba2468626a2413a13d7168a55c795f4f5a",
    ),
    (
        "src/lib.rs",
        "2145292f9f49e2ac0d4ffe33b1cf3fd78c70e66cc63efff461b67d312c52599a",
    ),
    (
        "src/tables.rs",
        "f6a23351f895df4efcef8d4865d6e7645894cd3058ef136dd079362c586e49d6",
    ),
    (
        "src/tables_resample.rs",
        "fc65f4c26a659c7a78fe883e9973fe09c874ca699c8720fe24240afac6f5326d",
    ),
];

fn manifest_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

#[test]
fn sha256_impl_matches_nist_vectors() {
    // Self-validate the hash implementation before trusting it on the pins.
    assert_eq!(
        hex(&sha256(b"")),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        hex(&sha256(b"abc")),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn vendored_files_match_phase14_pins() {
    let root = manifest_dir();
    for (rel, want) in PINS {
        let path = root.join(rel);
        let bytes = fs::read(&path)
            .unwrap_or_else(|e| panic!("cannot read vendored file {}: {e}", path.display()));
        let got = hex(&sha256(&bytes));
        assert_eq!(
            got, want,
            "vendored file {rel} drifted from the Phase 14 pin"
        );
    }
}

/// Compile-time public-surface gate: reference every frozen symbol the adapter
/// depends on. If any is renamed, removed, or its type changes, this test fails
/// to compile — catching accidental edits to the frozen source.
#[test]
fn public_surface_is_intact() {
    use sensme_orig::tables::{SLOT_CAT, SLOT_KIND};
    use sensme_orig::{
        analyze_native, categories_to_mask, native_downmix, native_rate_index, NativeChain,
        Session, CATEGORY_TO_BIT,
    };

    // Types / signatures the adapter relies on.
    let _: fn(&[i16], u32, u32) -> u32 = analyze_native;
    let _: fn(u32) -> Option<usize> = native_rate_index;
    let _: fn(&[i16], u32) -> Vec<i32> = native_downmix;
    let _: fn(&[i32], &[i32]) -> u32 = categories_to_mask;
    let _: [u32; 13] = CATEGORY_TO_BIT;
    let _: [i16; 20] = SLOT_CAT;
    let _: [i16; 20] = SLOT_KIND;

    // Session methods.
    let mut s = Session::configured();
    let _: fn(&mut Session, &[i32; 1024]) = Session::push_chunk_native;
    let _: fn(&mut Session) = Session::record_open_backfill;
    let _: fn(&Session, i32) -> Vec<i32> = Session::record_query;
    let _: fn(&Session) -> u32 = Session::channel_mask;
    let _: fn(&Session) -> [i64; 20] = Session::debug_pairs;
    let _: fn(&Session) -> ([i64; 20], i32, i32) = Session::debug_state;
    let _ = &mut s;

    // NativeChain methods.
    let _: fn(&[i16], u32, u32) -> Option<NativeChain> = NativeChain::new;
    let _: fn(&NativeChain) -> usize = NativeChain::len;
    let _: fn(&mut NativeChain) -> Option<[i32; 1024]> = NativeChain::next_chunk;
}

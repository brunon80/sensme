//! Bit-faithful port of the SensMe Channels (NPIA00013) offline analysis pipeline.
//!
//! Mirrors the PSP binary function-for-function (see RESEARCH_NOTES.md §6a and
//! docs/reverse-engineering/PSP_AUDIO_FEATURE_EXTRACTION_SPEC.md).
//! The session object is modeled as flat i32 memory (0x5328 bytes) exactly like
//! the original. Statistics read `min(chunk_count+1, 9)` consecutive ints from
//! each ring base (native `min` @0x10b7e8; phase-9 validated model).

pub mod tables;
pub mod tables_resample;
use tables::*;
use tables_resample::*;

// ------------------------------------------------------------- session layout
// Field offsets in i32 units (byte offset / 4), matching the PSP session object.
const M_B: usize = 0x2388 / 4; // buffer B: 1024 windowed samples (Q14 input)
const M_C: usize = 0x3388 / 4; // buffer C: 513 power-spectrum bins
const M_BANDS_A: usize = 0x3b8c / 4; // 40 Bark bands (ping-pong)
const M_BANDS_B: usize = 0x3c2c / 4;
const M_RING1: usize = 0x3ccc / 4; // centroid per chunk (9 slots)
const M_RING2: usize = 0x3cf0 / 4; // flux per chunk
const M_RING3: usize = 0x3d14 / 4; // rolloff per chunk
const M_RING4: usize = 0x3d38 / 4; // ZCR per chunk
const M_PAIRS: usize = 0x3d60 / 4; // 20 x i64 accumulated scores
const M_EXP0: usize = 0x3e00 / 4; // auto-range exponent (current chunk)
const M_EXP1: usize = 0x3e04 / 4; // exponent, previous
const M_EXP2: usize = 0x3e08 / 4; // exponent, two back
const M_DC: usize = 0x3e0c / 4; // DC-removal filter state
const M_FLAG: usize = 0x3e10 / 4; // query gate flag
const M_CHUNKS: usize = 0x3e14 / 4; // chunk counter
const M_RUNS: usize = 0x3e18 / 4; // classifier-run counter
const M_RATE: usize = 0x3e1c / 4; // rate index
const M_INIT1: usize = 0xc / 4; // session+0xc: configured flag (record_parse)
const M_INIT2: usize = 0x10 / 4; // session+0x10: finalized flag (record_open)
const MEM_INTS: usize = 0x5328 / 4;

const NCHUNK: usize = 1024; // samples per chunk @ 22050 Hz

// ------------------------------------------------------------- fixed-point helpers

/// MIPS arithmetic shift with the binary's `&32 → sign-fill` semantics.
pub fn ashr(v: i32, s: u32) -> i32 {
    if s & 32 != 0 {
        if v < 0 { -1 } else { 0 }
    } else {
        v >> (s & 31)
    }
}

/// `fix_shift` @0x10c204 with bits=0x20: saturate a 64-bit (hi:lo) pair to i32.
pub fn fix_shift(lo: i32, hi: i32) -> i32 {
    let v = ((hi as i64) << 32) | (lo as u32 as i64);
    v.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

/// Saturating clamp of a 64-bit value to i32.
pub fn sat64(v: i64) -> i32 {
    v.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

/// hi32 of the signed 64-bit square (the binary's `x*(x>>31)*2 + hi32(x*x)` idiom).
fn sqhi(x: i32) -> i32 {
    (((x as i64) * (x as i64)) >> 32) as i32
}

/// `fix_div` @0x10f9dc: fixed-point rsqrt Newton (7 iters, q in Q29).
/// q converges to 2^29 / sqrt(xn) where xn = x << t4 (xn in [2^30, 2^31)).
/// Callers reconstruct `x / sqrt(x·2^y)`-style normalizations via
/// `(q · value) >> (e + rem − 31)`; see `feat_flux`.
pub fn fix_div(x: i32, y: i32) -> (i32, i32) {
    if x <= 0 {
        return (0, y);
    }
    let a2 = 32 - x.leading_zeros() as i32; // bitlen (binary search result)
    let t4: u32 = if ((a2 + y) & 1) == 0 { (31 - a2) as u32 } else { (30 - a2) as u32 };
    let xn = (x as u32).wrapping_shl(t4 & 31) as i32;
    let mut q: i32 = 0x1000_0000; // 0.5 in Q29
    for _ in 0..7 {
        // w = signed(q²) >> 29   (Q29)
        let w = (((q as i64) * (q as i64)) >> 29) as i32;
        // u = signed(xn·w) >> 29 = xn_val·q_val²·2^30 (Q30)
        let u = (((xn as i64) * (w as i64)) >> 29) as i32;
        // v0 = 3/2 − xn·q²/2 in Q30
        let v0 = 0x6000_0000i32.wrapping_sub(u);
        // q' = signed(q·v0) >> 30 (Q29)
        q = (((q as i64) * (v0 as i64)) >> 30) as i32;
    }
    // rem = trunc((29 − t4 − y)/2) + 29: native adds the UNSIGNED sign bit
    // (`srl v1,31` → +1 when negative) then `sra 1` = truncate toward zero.
    let v1 = 29i32.wrapping_sub(t4 as i32).wrapping_sub(y);
    let rem = v1.wrapping_add((v1 >> 31) & 1) >> 1;
    (q, rem.wrapping_add(29))
}

/// `fix_div2` @0x10fbfc: signed division with up to 14 fractional bits.
/// Returns (quotient, extra_exp) where value ≈ quotient · 2^−exp_added.
fn fix_div2(num: i32, den: i32) -> (i32, i32) {
    if den == 0 {
        return (0, 0);
    }
    let mut n = num;
    let mut d = den;
    let mut sign: i32 = 0;
    if n < 0 {
        n = n.wrapping_neg();
        sign = -1;
    }
    if d < 0 {
        d = d.wrapping_neg();
        sign = !sign;
    }
    let mut rem = n % d;
    let mut q = n / d;
    let mut e = 0i32;
    loop {
        rem = rem.wrapping_mul(2);
        let q2 = q.wrapping_mul(2);
        if q2 < 0 {
            let mut out = q & 0x7fff_ffff;
            if sign < 0 {
                out = out.wrapping_neg();
            }
            return (out, e);
        }
        e += 1;
        let mut q2 = q2;
        if d <= rem {
            q2 = q2.wrapping_add(1);
            rem = rem.wrapping_sub(d);
        }
        q = q2;
        if e == 14 {
            break;
        }
    }
    let mut out = q;
    if sign < 0 {
        out = out.wrapping_neg();
    }
    (out, 14)
}

/// Native `fix_log2` @0x10f5e0 — a 25-step CORDIC preceded by an `ins`-mask
/// bit-length binary search. Returns `(log2|x| − 30) · 2^26` in Q26: the native
/// accumulator is initialised to `(a2 − 30) << 26` (`addiu $v0,$a2,-30` @0x10f67c
/// + delay-slot `sll $a1,$v0,26` @0x10f688). The earlier f64 port omitted that
/// −30·2²⁶ offset (D11-B); this is a faithful integer transliteration of the
/// raw-word disassembly (phase10b/d11_disasm.txt), validated bit-exact against
/// the mipsvm oracle over 66 probes and every captured `lv` value.
///
/// `LOG2_STEPS` (threshold, accumulator add, shift) is verbatim from the native
/// CORDIC body 0x10f680–0x10f9d8 (phase10b/d11_trace.py::NATIVE_LOG2_STEPS).
const LOG2_STEPS: [(u32, u32, u32); 25] = [
    (0x2AAAAAAB, 0xFDA8FF97, 1),  (0x33333333, 0xFEB6587B, 2),
    (0x38E38E39, 0xFF51FF2E, 3),  (0x3C3C3C3C, 0xFFA67024, 4),
    (0x3E0F83E1, 0xFFD28A59, 5),  (0x3F03F03F, 0xFFE91869, 6),
    (0x3F80FE04, 0xFFF480D8, 7),  (0x3FC03FC0, 0xFFFA3D8F, 8),
    (0x3FE00FF8, 0xFFFD1E10, 9),  (0x3FF003FF, 0xFFFE8EDA, 10),
    (0x3FF80100, 0xFFFF4761, 11), (0x3FFC0040, 0xFFFFA3AE, 12),
    (0x3FFE0010, 0xFFFFD1D6, 13), (0x3FFF0004, 0xFFFFE8EB, 14),
    (0x3FFF8001, 0xFFFFF475, 15), (0x3FFFC000, 0xFFFFFA3B, 16),
    (0x3FFFE000, 0xFFFFFD1D, 17), (0x3FFFF000, 0xFFFFFE8F, 18),
    (0x3FFFF800, 0xFFFFFF47, 19), (0x3FFFFC00, 0xFFFFFFA4, 20),
    (0x3FFFFE00, 0xFFFFFFD2, 21), (0x3FFFFF00, 0xFFFFFFE9, 22),
    (0x3FFFFF80, 0xFFFFFFF4, 23), (0x3FFFFFC0, 0xFFFFFFFA, 24),
    (0x3FFFFFE0, 0xFFFFFFFD, 25),
];

pub fn fix_log2(x: i32) -> i32 {
    let x = x as u32;
    let nx = (x as i32).wrapping_neg() as u32;
    // a1 = max(x, -x) by signed comparison (== |x|, incl. i32::MIN -> 0x80000000)
    let a1 = if (x as i32) >= (nx as i32) { x } else { nx };
    // a2 = bitlen(a1) via the ins-mask binary search (0x10f5ec–0x10f664)
    let mut t = a1;
    let mut a2: u32 = 0;
    if t & 0xFFFF_0000 != 0 { t >>= 16; a2 = 16; }
    if t & 0x0000_FF00 != 0 { t >>= 8; a2 += 8; }
    if t & 0x0000_00F0 != 0 { t >>= 4; a2 += 4; }
    if t & 0x0000_000C != 0 { t >>= 2; a2 += 2; }
    let v1: u32 = if t & 0x2 != 0 {
        t >>= 1;
        a2 += 1;
        u32::from(t != 0)
    } else {
        u32::from(t != 0)
    };
    a2 += v1;
    // a0 = x << (30 − a2); acc = (a2 − 30) << 26  (the native −30·2²⁶ offset)
    let mut a0 = x.wrapping_shl((30i32.wrapping_sub(a2 as i32) & 31) as u32);
    let mut acc = ((a2 as i32).wrapping_sub(30)).wrapping_shl(26) as u32;
    // 25 CORDIC steps (0x10f680–0x10f9d8): if a0 < thr: a0 += a0>>k; acc += add
    for (thr, add, k) in LOG2_STEPS {
        if (a0 as i32) < (thr as i32) {
            a0 = a0.wrapping_add(((a0 as i32) >> k) as u32);
            acc = acc.wrapping_add(add);
        }
    }
    // ret = acc − (a0 < 0x3ffffff0)  (0x10f9d8)
    let v0: u32 = u32::from((a0 as i32) < 0x3FFF_FFF0i32);
    (acc.wrapping_sub(v0)) as i32
}

/// `FUN_00116178`: signed 64×64 multiply (low 64 bits).
fn mul64(a: i64, b: i64) -> i64 {
    a.wrapping_mul(b)
}

/// `FUN_00116178` @0x116178: signed 64-bit division (Knuth long-division with
/// CLZ normalization, `divu`, quotient correction). Returns the quotient,
/// truncating toward zero (MIPS `div` semantics). NOT a multiply — the Phase-6
/// spec mislabelled this helper; see PSP_CATEGORY_SELECTION_REPORT.md.
fn div64(a: i64, b: i64) -> i64 {
    if b == 0 {
        return 0;
    }
    // Rust `/` already truncates toward zero for i64.
    a.wrapping_div(b)
}

// ------------------------------------------------------------- session

/// Analysis session: flat i32 memory mirroring the PSP session object.
pub struct Session {
    /// Flat i32 mirror of the PSP session object (see module docs).
    pub mem: Vec<i32>,
}

impl Default for Session {
    fn default() -> Self {
        Session { mem: vec![0; MEM_INTS] }
    }
}

fn pair_get(mem: &[i32], slot: usize) -> i64 {
    let lo = mem[M_PAIRS + slot * 2] as u64;
    let hi = mem[M_PAIRS + slot * 2 + 1] as i64;
    (hi << 32) | lo as i64
}

fn pair_set(mem: &mut [i32], slot: usize, v: i64) {
    mem[M_PAIRS + slot * 2] = v as i32;
    mem[M_PAIRS + slot * 2 + 1] = (v >> 32) as i32;
}

impl Session {
    /// Session with the `record_parse` configured flag set (session+0xc), which
    /// is what the PSP driver does before feeding chunks.
    pub fn configured() -> Self {
        let mut s = Self::default();
        s.mem[M_INIT1] = 1;
        s
    }

    /// Process one mono chunk of 1024 samples at 22050 Hz (`record_add` @0x10b514,
    /// mono/22050 path: samples scaled <<14 into buffer B).
    pub fn push_chunk(&mut self, pcm: &[i16; NCHUNK]) {
        // buffer B = s << 0xe
        for i in 0..NCHUNK {
            self.mem[M_B + i] = (pcm[i] as i32) << 14;
        }
        self.run_b_chain();
    }

    /// Phase 10A: process one chunk whose buffer-B content is already Q14 i32
    /// words produced by the native input chain (`native_input_chain`): the
    /// native downmix (`0x10d82c`, `(L+R)<<13`) plus the native fixed-point
    /// resampler. This is the entry point the PSP pipeline actually uses for
    /// 32000/44100/48000 input.
    pub fn push_chunk_native(&mut self, words: &[i32; NCHUNK]) {
        self.mem[M_B..M_B + NCHUNK].copy_from_slice(words);
        self.run_b_chain();
    }

    /// Everything after buffer B is filled: ZCR, DC removal, window, FFT,
    /// auto-range, power, Bark bands, scalars, statistics, normalize, classify.
    fn run_b_chain(&mut self) {
        let mem = &mut self.mem;
        let chunks = mem[M_CHUNKS] as u32;
        let idx = (chunks % 9) as usize;

        // ZCR (`feat_scalar_a` @0x10c6f0): count sign changes between
        // consecutive nonzero samples; zero samples don't update prev.
        let mut prev = mem[M_B];
        let mut zc: i32 = 0;
        for i in 1..NCHUNK {
            let cur = mem[M_B + i];
            if cur != 0 {
                zc = zc.wrapping_add(((cur ^ prev) as u32 >> 31) as i32);
                prev = cur;
            }
        }
        let zp = (zc as i64).wrapping_mul(0x468f_5c29i64);
        if std::env::var("SENSME_DEBUG").is_ok() && chunks < 2 {
            eprintln!("  chunk{chunks} zc={zc} ring4={:08x}", ((zp as u32) >> 10) | (((zp >> 32) as u32) << 22));
        }
        mem[M_RING4 + idx] = (((zp as u32) >> 10) | (((zp >> 32) as u32) << 22)) as i32;

        // DC removal (`buf_prep_a` @0x10d1f8): y = (x>>1) − (prev·0x7c29 >> 16)
        let mut dc = mem[M_DC];
        for i in 0..NCHUNK {
            let x = mem[M_B + i];
            mem[M_B + i] = (x >> 1) - ((dc as i64).wrapping_mul(0x7c29) >> 16) as i32;
            dc = x;
        }
        mem[M_DC] = dc;

        // window (`buf_prep_b` @0x10d250): x = (x·win16[i]) >> 14
        for i in 0..NCHUNK {
            let x = mem[M_B + i] as i64;
            mem[M_B + i] = ((x.wrapping_mul(WINDOW[i] as i64)) >> 14) as i32;
        }

        // FFT-1024 native fixed-point (`fft1024` @0x10cbdc): bitrev helper +
        // 2 pre-stages + 8 twiddled stages, sra1 scaling per stage.
        fft1024_native_inplace(&mut mem[M_B..M_B + NCHUNK]);

        // auto-range (`buf_prep_c` @0x10d2c0): shift so max|P| has MSB at bit 31
        let mut mx: u32 = 0;
        for i in 0..NCHUNK {
            let a = (mem[M_B + i] as i64).abs() as u32;
            if a > mx {
                mx = a;
            }
        }
        let bitlen = if mx == 0 { 0 } else { 32 - mx.leading_zeros() };
        if mx != 0 {
            let sh = 31 - bitlen;
            for i in 0..NCHUNK {
                mem[M_B + i] = mem[M_B + i].wrapping_shl(sh);
            }
        }
        // local_6c = 13 − bitlen + 21; exponent = 2·local_6c − 33
        let local_6c = 13i32.wrapping_sub(bitlen as i32).wrapping_add(21);
        mem[M_EXP0] = local_6c * 2 - 0x21;

        // power spectrum (`buf_prep_d` @0x10c74c): shift-THEN-add (phase-9
        // POWER_FOLD model, BIT-EXACT 15/15 vs captures; the old add-then-shift
        // form differed by 1 LSB when both halves are odd — finding F5):
        // C[0] = sqhi(P[0])>>1; C[512] = sqhi(P[512])>>1;
        // C[i] = (sqhi(P[i])>>1) + (sqhi(P[1024−i])>>1), i=1..511
        mem[M_C] = sqhi(mem[M_B]) >> 1;
        mem[M_C + 512] = sqhi(mem[M_B + 512]) >> 1;
        for i in 1..=511 {
            mem[M_C + i] = (sqhi(mem[M_B + i]) >> 1) + (sqhi(mem[M_B + 1024 - i]) >> 1);
        }

        // Bark bands (`buf_prep_e` @0x10c830): band[b] = Σ hi32(C[start+j]·w[j]).
        // Ping-pong: parity 0 → write B(0xf0b), other = A; parity 1 → write A.
        let (cur_base, other_base) = if chunks & 1 == 0 {
            (M_BANDS_B, M_BANDS_A)
        } else {
            (M_BANDS_A, M_BANDS_B)
        };
        let mut widx = 0usize;
        for b in 0..40 {
            let start = BAND_START[b] as usize;
            let len = BAND_LEN[b] as usize;
            let mut acc: i32 = 0;
            for j in 0..len {
                acc = acc.wrapping_add(
                    (((mem[M_C + start + j] as i64).wrapping_mul(BAND_W[widx + j] as i64)) >> 32) as i32,
                );
            }
            widx += len;
            mem[cur_base + b] = acc;
        }
        if std::env::var("SENSME_DEBUG").is_ok() && chunks < 2 {
            let mxp = (0..NCHUNK).map(|i| (mem[M_B + i] as i64).abs()).max().unwrap();
            let mxc = (0..513).map(|i| (mem[M_C + i] as i64).abs()).max().unwrap();
            let mxb = (0..40).map(|i| (mem[cur_base + i] as i64).abs()).max().unwrap();
            eprintln!("  chunk{chunks} maxP={mxp} maxC={mxc} maxBand={mxb} EXP0={}", mem[M_EXP0]);
        }

        // exponent chain (record_add order): EXP1 ← EXP0 before flux;
        // EXP2 ← EXP1 after flux. flux sees (EXP1=e_cur, EXP2=e_prev).
        mem[M_EXP1] = mem[M_EXP0];

        // centroid (`feat_scalar_b` @0x10c0f0) → ring1
        let cent = feat_centroid(&mem[M_C..M_C + 513]);
        mem[M_RING1 + idx] = cent;

        // rolloff-1/3 (`feat_scalar_c` @0x10c648) → ring3
        let roll = feat_rolloff(&mem[M_C..M_C + 513]);
        mem[M_RING3 + idx] = roll;

        // flux (`feat_scalar_d` @0x10c29c) → ring2
        if chunks == 0 {
            mem[M_RING2] = 0;
        } else {
            let f = feat_flux(mem, cur_base, other_base, mem[M_EXP1], mem[M_EXP2]);
            mem[M_RING2 + idx] = f;
        }
        mem[M_EXP2] = mem[M_EXP1];

        // statistics + classifier (record_add tail)
        if (chunks as i32) < 4 {
            mem[M_CHUNKS] = chunks as i32 + 1;
            return;
        }
        // native @0x10b7e8: s0 = chunks-8; min s0,0; s0 += 9  →  n = min(chunks+1, 9).
        // The stats NEVER read past the 9 ring slots (phase-9 N-CLAMP model,
        // BIT-EXACT 15/15; the earlier "unbounded read" note was a modeling error).
        let n = (chunks as i32 + 1).min(9);
        let m1 = stat_reduce(mem, M_RING1, n);
        let m2 = stat_reduce(mem, M_RING2, n);
        let m3 = stat_reduce(mem, M_RING3, n);
        let m4 = stat_reduce(mem, M_RING4, n);
        let w1 = stat_weighted(mem, M_RING1, n, 0x1f);
        let w2 = stat_weighted(mem, M_RING2, n, 0x19);
        let w3 = stat_weighted(mem, M_RING3, n, 0x1f);
        let w4 = stat_weighted(mem, M_RING4, n, 0x1e);
        if m4 != 0 {
            mem[M_RUNS] += 1;
        }
        let mut f = [m4, w4, m2, w2, m3, w3, m1, w1];
        feat_normalize(&mut f);
        if std::env::var("SENSME_DEBUG").is_ok() && chunks < 7 {
            eprintln!("  chunk{chunks} f={f:?} runs={}", mem[M_RUNS]);
        }
        if m4 != 0 {
            classifier(&f, mem);
            mem[M_CHUNKS] = chunks as i32 + 1;
            return;
        }
        mem[M_CHUNKS] = chunks as i32 + 1;
    }

    /// Debug view: accumulated pair scores + counters.
    pub fn debug_state(&self) -> ([i64; 20], i32, i32) {
        let mut p = [0i64; 20];
        for s in 0..20 {
            p[s] = pair_get(&self.mem, s);
        }
        (p, self.mem[M_RUNS], self.mem[M_CHUNKS])
    }

    /// Debug view: last 9 ring values (chronological) + EXP chain.
    pub fn debug_rings(&self) -> ([i32; 9], [i32; 9], [i32; 9], [i32; 9], [i32; 3]) {
        let chunks = self.mem[M_CHUNKS] as usize;
        let mut r = ([0i32; 9], [0i32; 9], [0i32; 9], [0i32; 9]);
        for k in 0..9 {
            let ri = ((chunks + k) % 9) as usize;
            r.0[k] = self.mem[M_RING1 + ri];
            r.1[k] = self.mem[M_RING2 + ri];
            r.2[k] = self.mem[M_RING3 + ri];
            r.3[k] = self.mem[M_RING4 + ri];
        }
        (r.0, r.1, r.2, r.3, [self.mem[M_EXP0], self.mem[M_EXP1], self.mem[M_EXP2]])
    }

    /// Debug view: the 20 accumulated pair scores (i64).
    pub fn debug_pairs(&self) -> [i64; 20] {
        let mut p = [0i64; 20];
        for s in 0..20 {
            p[s] = pair_get(&self.mem, s);
        }
        p
    }

    // ---- differential-harness seeding accessors (additive; no formula changes).
    // These seed the flat i32 memory mirror from captured PSP state so the
    // SCORE2MASK selection path (record_open_backfill + record_query +
    // categories_to_mask) can be exercised against a known pair/counter state.

    /// Seed the 20 score accumulators from captured state.
    pub fn set_pairs(&mut self, p: &[i64; 20]) {
        for s in 0..20 {
            pair_set(&mut self.mem, s, p[s]);
        }
    }
    pub fn set_runs(&mut self, v: i32) {
        self.mem[M_RUNS] = v;
    }
    pub fn set_chunks(&mut self, v: i32) {
        self.mem[M_CHUNKS] = v;
    }
    pub fn set_flag(&mut self, v: i32) {
        self.mem[M_FLAG] = v;
    }
    pub fn set_init(&mut self, a: i32, b: i32) {
        self.mem[M_INIT1] = a;
        self.mem[M_INIT2] = b;
    }

    /// Debug view: the feature vector that would be fed to the classifier
    /// for the current ring state (debug-only view; stats over n = chunks,
    /// mirroring the phase-9 driver accessor — the pipeline itself uses the
    /// clamped n = min(chunks+1, 9)).
    pub fn debug_features(&self) -> ([i32; 8], [i32; 8]) {
        let n = self.mem[M_CHUNKS];
        let m1 = stat_reduce(&self.mem, M_RING1, n);
        let m2 = stat_reduce(&self.mem, M_RING2, n);
        let m3 = stat_reduce(&self.mem, M_RING3, n);
        let m4 = stat_reduce(&self.mem, M_RING4, n);
        let w1 = stat_weighted(&self.mem, M_RING1, n, 0x1f);
        let w2 = stat_weighted(&self.mem, M_RING2, n, 0x19);
        let w3 = stat_weighted(&self.mem, M_RING3, n, 0x1f);
        let w4 = stat_weighted(&self.mem, M_RING4, n, 0x1e);
        let raw = [m4, w4, m2, w2, m3, w3, m1, w1];
        let mut f = raw;
        feat_normalize(&mut f);
        (raw, f)
    }

    /// The feature vector the pipeline actually computed for the most recently
    /// pushed chunk: stats over the clamped `n = min(chunks, 9)` (phase-9
    /// N-CLAMP model), i.e. the same `n` `run_b_chain` used. Returns
    /// `(raw, normalized)`; before the 5th chunk the pipeline does not compute
    /// features at all, so the values are the raw stats only.
    pub fn last_chunk_features(&self) -> ([i32; 8], [i32; 8]) {
        let chunks = self.mem[M_CHUNKS];
        let n = chunks.min(9);
        let m1 = stat_reduce(&self.mem, M_RING1, n);
        let m2 = stat_reduce(&self.mem, M_RING2, n);
        let m3 = stat_reduce(&self.mem, M_RING3, n);
        let m4 = stat_reduce(&self.mem, M_RING4, n);
        let w1 = stat_weighted(&self.mem, M_RING1, n, 0x1f);
        let w2 = stat_weighted(&self.mem, M_RING2, n, 0x19);
        let w3 = stat_weighted(&self.mem, M_RING3, n, 0x1f);
        let w4 = stat_weighted(&self.mem, M_RING4, n, 0x1e);
        let raw = [m4, w4, m2, w2, m3, w3, m1, w1];
        let mut f = raw;
        if chunks >= 4 {
            feat_normalize(&mut f);
        }
        (raw, f)
    }

    /// `record_open` @0x10b9c0 backfill: 4 extra classifier passes with
    /// n = 8,7,6,5 over the last 8 ring values (chronological order).
    pub fn record_open_backfill(&mut self) {
        let mem = &mut self.mem;
        let chunks = mem[M_CHUNKS];
        // gather last 8 ring values, oldest → newest
        let mut r1 = [0i32; 8];
        let mut r2 = [0i32; 8];
        let mut r3 = [0i32; 8];
        let mut r4 = [0i32; 8];
        for k in 0..8 {
            let ri = (((chunks + 1 + k as i32) % 9) as usize).min(8);
            r1[k] = mem[M_RING1 + ri];
            r2[k] = mem[M_RING2 + ri];
            r3[k] = mem[M_RING3 + ri];
            r4[k] = mem[M_RING4 + ri];
        }
        let mut n = 8i32;
        while n >= 5 {
            let m1 = stat_reduce_arr(&r1, n);
            let m2 = stat_reduce_arr(&r2, n);
            let m3 = stat_reduce_arr(&r3, n);
            let m4 = stat_reduce_arr(&r4, n);
            let w1 = stat_weighted_arr(&r1, n, 0x1f);
            let w2 = stat_weighted_arr(&r2, n, 0x19);
            let w3 = stat_weighted_arr(&r3, n, 0x1f);
            let w4 = stat_weighted_arr(&r4, n, 0x1e);
            if m4 != 0 {
                mem[M_RUNS] += 1;
            }
            let mut f = [m4, w4, m2, w2, m3, w3, m1, w1];
            feat_normalize(&mut f);
            if m4 != 0 {
                classifier(&f, mem);
            }
            n -= 1;
        }
        mem[M_INIT2] = 1; // session+0x10 finalized
    }

    /// `record_query` @0x10bce4 + `record_winner` @0x10f3b8 for one kind.
    /// kind 1 → raw slot ids; kind 2/3 → SLOT_CAT-mapped categories.
    pub fn record_query(&self, kind: i32) -> Vec<i32> {
        const SENT: i64 = 0x7fff_ffff_ffff_ffff;
        let mem = &self.mem;
        if mem[M_INIT1] == 0 || mem[M_INIT2] == 0 {
            return vec![];
        }
        let kf = match kind {
            1 => 1,
            2 => 0,
            3 => 1,
            _ => return vec![],
        };
        // filtered pair array (sentinel for slots of the other kind)
        let mut pairs = [SENT; 20];
        let mut nonzero = false;
        for s in 0..20 {
            if SLOT_KIND[s] as i32 == kf {
                pairs[s] = pair_get(mem, s);
                if pairs[s] != 0 {
                    nonzero = true;
                }
            }
        }
        if !nonzero {
            return vec![];
        }
        // first winner: strict argmin over slots excluding 10/14/15
        let mut w = -1i32;
        let mut blo = 0xffff_ffffu32;
        let mut bhi = 0x7fff_ffffi32;
        for s in 0..20 {
            if s == 10 || s == 14 || s == 15 {
                continue;
            }
            let lo = pairs[s] as u32;
            let hi = (pairs[s] >> 32) as i32;
            if hi < bhi || (hi == bhi && lo < blo) {
                w = s as i32;
                blo = lo;
                bhi = hi;
            }
        }
        // gate: found && (flag==1 || runs−4 < 1 || query_gate == 0)
        if !(w >= 0
            && (mem[M_FLAG] == 1
                || mem[M_RUNS].wrapping_sub(4) < 1
                || self.query_gate() == 0))
        {
            return vec![];
        }
        // second winner: strict argmin over slots passing slot_gate, excl 10/14/15
        // AND excl slots with no category (SLOT_CAT == -1: slots 10/14/15/18/19).
        // The native disasm explicitly skips 10/14/15; the captured corpus proves the
        // other cat=-1 slots (18/19) are also never selected as the category winner
        // (see PSP_CATEGORY_SELECTION_REPORT.md).
        let mut w2 = -1i32;
        let mut blo = 0xffff_ffffu32;
        let mut bhi = 0x7fff_ffffi32;
        for s in 0..20 {
            if s == 10 || s == 14 || s == 15 {
                continue;
            }
            if SLOT_CAT[s] as i32 == -1 {
                continue;
            }
            if self.slot_gate(&pairs, s) != 0 {
                continue;
            }
            let lo = pairs[s] as u32;
            let hi = (pairs[s] >> 32) as i32;
            if hi < bhi || (hi == bhi && lo < blo) {
                w2 = s as i32;
                blo = lo;
                bhi = hi;
            }
        }
        if w2 < 0 {
            return vec![];
        }
        let mut out = self.record_winner(&pairs, w2 as usize, kind);
        if mem[M_RUNS].wrapping_sub(4) > 0 {
            emit_categories(kind, mem, &mut out);
            emit_categories2(kind, mem, &mut out);
        }
        out
    }

    /// `record_winner` @0x10f3b8: collect slots with pair ≤ threshold.
    fn record_winner(&self, pairs: &[i64; 20], winner: usize, kind: i32) -> Vec<i32> {
        const SENT: i64 = 0x7fff_ffff_ffff_ffff;
        let p = pairs[winner];
        let mut thresh = if p <= 0 {
            p.wrapping_sub(div64(p, 200))
        } else {
            div64(p, 200).wrapping_add(p)
        };
        if winner == 0xc {
            thresh = pairs[3];
        }
        let mut out: Vec<i32> = Vec::new();
        for s in 0..20 {
            if pairs[s] > thresh || pairs[s] == SENT {
                continue;
            }
            if self.slot_gate(pairs, s) != 0 {
                continue;
            }
            if kind < 2 {
                if s != 10 && s != 14 && s != 15 {
                    out.push(s as i32);
                }
            } else {
                let c = SLOT_CAT[s] as i32;
                if c != -1 && !out.contains(&c) {
                    out.push(c);
                }
            }
        }
        out
    }

    /// `slot_gate` @0x10f260: reject slot if sat(pair[slot]/n) exceeds a
    /// fraction of sat(session_pair5/n).
    fn slot_gate(&self, pairs: &[i64; 20], slot: usize) -> i32 {
        let mem = &self.mem;
        let n = mem[M_RUNS].wrapping_sub(4) as i64;
        let v_slot = sat64(div64(pairs[slot], n));
        let v5 = sat64(div64(pair_get(mem, 5), n));
        if v_slot > 0x3fff {
            let t: i32 = match slot {
                3 => 0x5b6d_b6db,
                2 | 13 | 9 => 0x6aaa_aaab,
                8 => 0x745d_1746,
                6 => 0x7d7d_7d7d_u32 as i32,
                _ => return 0,
            };
            let prod = (v5 as i64).wrapping_mul(t as i64);
            let scaled = (((prod >> 32) as i32) << 1) | ((prod as u32 >> 31) as i32);
            if scaled < v_slot {
                return 1;
            }
        }
        0
    }

    /// `query_gate` @0x10eeb0 (verified against raw disasm).
    /// A = sat32(best·n), B = sat32(pair19·n), C = sat32(pair18·n), n = runs−4.
    /// Returns 1 (gate blocks) iff argmin(slot 5..19) == 19, or both
    /// (C−B)/C > 10% and (B−A)/B < 13%.
    fn query_gate(&self) -> i32 {
        let mem = &self.mem;
        let n = mem[M_RUNS].wrapping_sub(4);
        // walk slots 5..19, strict improvement updates best + index
        let mut best = pair_get(mem, 5);
        let mut argmin = 5usize;
        for s in 6..20 {
            if pair_get(mem, s) < best {
                best = pair_get(mem, s);
                argmin = s;
            }
        }
        let a = sat64(div64(best, n as i64));
        let b = sat64(div64(pair_get(mem, 19), n as i64));
        let c = sat64(div64(pair_get(mem, 18), n as i64));
        let d = c.wrapping_sub(b);
        // pct1 = 100·(C−B)/C as a fixed-point value with exponent e1
        let (q1, e1) = fix_div2(d, c);
        let e1 = e1.wrapping_sub(7);
        let x1 = mul64(q1 as i64, 100) >> 7;
        // (C−A)/C computed but only its exponent is stored (never compared)
        let (_q2, _e2) = fix_div2(c.wrapping_sub(a), c);
        // pct3 = 100·(B−A)/B with exponent e3
        let (q3, e3) = fix_div2(b.wrapping_sub(a), b);
        let e3 = e3.wrapping_sub(7);
        let x3 = mul64(q3 as i64, 100) >> 7;
        // build 64-bit constants 10·2^e1 and 13·2^e3 exactly as the binary does
        let (hi1, lo1) = if e1 < 1 {
            let ne = (-e1) as u32;
            let lo = if ne & 0x20 != 0 { 0 } else { (10u32 >> (ne & 31)) as i32 };
            (0i32, lo)
        } else {
            let lo = 10i32.wrapping_shl(e1 as u32 & 31);
            let hi = if e1 as u32 & 0x20 != 0 {
                0
            } else {
                5i32 >> (!e1 as u32 & 31)
            };
            (hi, lo)
        };
        let (hi2, lo2) = if e3 < 1 {
            let ne = (-e3) as u32;
            let lo = if ne & 0x20 != 0 { 0 } else { (13u32 >> (ne & 31)) as i32 };
            (0i32, lo)
        } else {
            let lo = 13i32.wrapping_shl(e3 as u32 & 31);
            let hi = if e3 as u32 & 0x20 != 0 {
                0
            } else {
                6i32 >> (!e3 as u32 & 31)
            };
            (hi, lo)
        };
        // signed 64 compares, mirroring the native branch at 0x10f0c0-0x10f18c:
        //   cmp1: 10·2^e1 < x1  (pct1 > 10)   [slt hi1,x1hi / sltu lo1,x1lo]
        //   cmp2: x3 < 13·2^e3  (pct3 < 13)   [slt x3hi,hi2 / sltu x3lo,lo2]
        // Native BLOCKS on the pct path iff pct1 > 10 AND pct3 < 13; the prior
        // port had cmp2 inverted (13·2^e3 < x3), see phase12c/divergence_query_gate.md.
        let cmp1 = (hi1 as i64) < (x1 >> 32) as i64
            || (hi1 == (x1 >> 32) as i32 && (lo1 as u32 as u64) < (x1 as u64));
        let cmp2 = ((x3 >> 32) as i32) < hi2
            || ((x3 >> 32) as i32 == hi2 && (x3 as u32) < (lo2 as u32));
        if argmin == 19 || (cmp1 && cmp2) {
            return 1;
        }
        0
    }

    /// Final 13-bit channel mask: `result_to_channel_mask` @0x4bd28.
    pub fn channel_mask(&self) -> u32 {
        let a = self.record_query(2);
        let b = self.record_query(3);
        categories_to_mask(&a, &b)
    }
}

// ------------------------------------------------------------- features

/// `feat_scalar_b` @0x10c0f0: spectral centroid (phase-9 CENTROID model,
/// BIT-EXACT on ring1 words 15/15; supersedes the F2-divergent form):
/// mom = i32-wrap Σ floor64(c[i]·(i+1))>>20 (full 64-bit product, low word
/// to fix_div2); q,e = fix_div2(mom,sum); q==0 → 0x40000000;
/// limit = 0x200<<(e−10) (e>10) else 0x200>>(10−e); q ≥ limit → 0x7fffffff;
/// x = q<<((32−e)&31), return x − (x>>9).
fn feat_centroid(c: &[i32]) -> i32 {
    let mut sum: i32 = 0;
    for i in 0..513 {
        sum = sum.wrapping_add(c[i] >> 10);
    }
    // native @0x10c134-0x10c184: per-term product C[i]·(i+1) is a full 64-bit
    // product, >>20 via srl+sll-merge (not a 32-bit truncate); terms accumulate
    // in 32-bit t5 (addu). Validated 3949/3949 vs run-1 rings_post captures.
    let mut mom64: i64 = 0;
    for i in 0..513 {
        mom64 = mom64.wrapping_add(((c[i] as i64).wrapping_mul((i + 1) as i64)) >> 20);
    }
    let mom = mom64 as i32; // native hands the low word to fix_div (a0)
    let (q, e) = fix_div2(mom, sum);
    if q == 0 {
        return 0x4000_0000;
    }
    // a0 = e − 10; limit = 0x200 << a0 (a0>0) else 0x200 >> −a0
    let limit = if e > 10 {
        0x200i32.wrapping_shl((e - 10) as u32)
    } else {
        0x200i32.wrapping_shr((10 - e) as u32)
    };
    if q >= limit {
        return 0x7fff_ffff;
    }
    let x = q.wrapping_shl((32 - e) as u32 & 31);
    x.wrapping_sub(x >> 9)
}

/// `feat_scalar_c` @0x10c648: rolloff at 1/3 energy.
fn feat_rolloff(c: &[i32]) -> i32 {
    let mut total: i32 = 0;
    for i in 0..513 {
        total = total.wrapping_add(c[i] >> 10);
    }
    // total/3 via the 0x6ccccccd magic (signed)
    let third = {
        let p = (total as i64).wrapping_mul(0x6ccc_cccdu32 as i64);
        (((p >> 32) as i32) << 1 | ((p as u32) >> 31) as i32)
    };
    let mut cum: i32 = 0;
    for bin in 0..513 {
        cum = cum.wrapping_add(c[bin] >> 10);
        if third <= cum {
            if bin < 512 {
                // disasm: sll $v1,$a3,0x16 ; sra $v0,$v1,9 ; subu $v0,$v1,$v0
                let v = (bin as i32) << 22;
                return v - (v >> 9);
            }
            return 0x7fff_ffff;
        }
    }
    0x7fff_ffff
}

/// `feat_scalar_d` @0x10c29c: normalized band-spectrum difference (flux).
/// arr1[b] = sat32((q1·cur[b]) >> (e_cur+rem1−31)); arr2[b] likewise with q2;
/// flux = Σ sqhi(arr1[b]−arr2[b]) >> 5.
/// Loop bounds: `li t3,0xa0` with byte-offset counters (`addiu t1,t1,4`) →
/// 0xa0 bytes = 40 words, exactly the band arrays (no over-read; phase-9
/// FLUX-40word model, BIT-EXACT on ring2 words 15/15).
fn feat_flux(mem: &[i32], cur: usize, other: usize, e_cur: i32, e_prev: i32) -> i32 {
    let mut sd: i32 = 0; // Σ sqhi(cur)>>6
    let mut se: i32 = 0; // Σ sqhi(other)>>6
    for b in 0..40 {
        sd = sd.wrapping_add(sqhi(mem[cur + b]) >> 6);
        se = se.wrapping_add(sqhi(mem[other + b]) >> 6);
    }
    let (q1, rem1) = fix_div(sd, e_cur.wrapping_mul(2).wrapping_sub(0x26));
    let (q2, rem2) = fix_div(se, e_prev.wrapping_mul(2).wrapping_sub(0x26));
    let mut arr1 = [0i32; 40];
    let mut arr2 = [0i32; 40];
    let s3 = e_cur.wrapping_add(rem1).wrapping_sub(0x1f);
    for b in 0..40 {
        let prod = (q1 as i64).wrapping_mul(mem[cur + b] as i64);
        let t = if s3 > 0 {
            (prod >> (s3 as u32 & 63)) as i64
        } else if s3 < 0 {
            prod.wrapping_shl((-s3) as u32 & 63)
        } else {
            prod
        };
        arr1[b] = fix_shift(t as i32, (t >> 32) as i32);
    }
    let s4 = e_prev.wrapping_add(rem2).wrapping_sub(0x1f);
    for b in 0..40 {
        let prod = (q2 as i64).wrapping_mul(mem[other + b] as i64);
        let t = if s4 > 0 {
            (prod >> (s4 as u32 & 63)) as i64
        } else if s4 < 0 {
            prod.wrapping_shl((-s4) as u32 & 63)
        } else {
            prod
        };
        arr2[b] = fix_shift(t as i32, (t >> 32) as i32);
    }
    let mut acc: i32 = 0;
    for b in 0..40 {
        let d = arr1[b].wrapping_sub(arr2[b]);
        acc = acc.wrapping_add(sqhi(d) >> 5);
    }
    acc
}

// ------------------------------------------------------------- statistics

/// Read a session word. Reads past the end of the session struct return 0:
/// the original reads adjacent heap memory there (MIPS does not bounds
/// check), and fresh heap pages are zero.
fn mem_get(mem: &[i32], idx: usize) -> i32 {
    mem.get(idx).copied().unwrap_or(0)
}

/// `stat_reduce` @0x10c8cc: mean over `n` consecutive ints (>>4 then <<4).
/// Native: sum accumulates with `addu` (32-bit wrap), signed truncating `div`,
/// then `sll 4` (wrap). Validated against run-1 feat_pre captures.
fn stat_reduce(mem: &[i32], base: usize, n: i32) -> i32 {
    let mut s: i32 = 0;
    for i in 0..n {
        s = s.wrapping_add(mem_get(mem, base + i as usize) >> 4);
    }
    (s.wrapping_div(n) as i64 * 16) as i32
}

/// `stat_reduce` over a plain slice (`record_open` backfill).
fn stat_reduce_arr(a: &[i32], n: i32) -> i32 {
    let mut s: i32 = 0;
    for i in 0..n {
        s = s.wrapping_add(a[i as usize] >> 4);
    }
    (s.wrapping_div(n) as i64 * 16) as i32
}

/// `stat_weighted` @0x10c908: std-like statistic via fix_div.
fn stat_weighted(mem: &[i32], base: usize, n: i32, p: i32) -> i32 {
    stat_weighted_core((0..n).map(|i| mem_get(mem, base + i as usize)), n, p)
}

/// `stat_weighted` over a plain slice (`record_open` backfill).
fn stat_weighted_arr(a: &[i32], n: i32, p: i32) -> i32 {
    stat_weighted_core((0..n).map(|i| a[i as usize]), n, p)
}

fn stat_weighted_core(vals: impl Iterator<Item = i32>, n: i32, p: i32) -> i32 {
    let vals: Vec<i32> = vals.collect();
    // native @0x10c944-0x10c974: sum with addu (32-bit wrap), signed trunc div,
    // mean16 = (sum/n) << 4 (wrap)
    let mut sum: i32 = 0;
    for x in &vals {
        sum = sum.wrapping_add(x >> 4);
    }
    let mean16 = sum.wrapping_div(n).wrapping_shl(4);
    let mut acc: i32 = 0;
    for x in vals {
        let d64 = x as i64 - mean16 as i64;
        let dev = d64.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
        acc = acc.wrapping_add(sqhi(dev) >> 4);
    }
    let var = acc.wrapping_div(n).wrapping_shl(4);
    if std::env::var("SENSME_DEBUG").is_ok() {
        eprintln!("  stat_w p={p} n={n} mean16={mean16} acc={acc} var={var}");
    }
    let y = p * 2 - 32;
    let (q, rem) = fix_div(var, y);
    if std::env::var("SENSME_DEBUG").is_ok() {
        eprintln!("    fix_div({var},{y}) -> q={q} rem={rem}");
    }
    // native @0x10ca94: 64-bit signed mult q·var, then the srlv/sllv/or merge
    // shifts the FULL product right by (y + rem − p) (left if negative).
    // (phase-9 F1 model: the old hi32-only shift dropped the low word.)
    let prod = (q as i64).wrapping_mul(var as i64);
    let s = y + rem - p;
    if s >= 0 {
        if s >= 32 {
            ((prod >> 32) as i32).wrapping_shr((s as u32) & 31)
        } else {
            (prod >> s) as i32
        }
    } else {
        prod.wrapping_shl((-s) as u32 & 63) as i32
    }
}

// ------------------------------------------------------------- normalize

/// `feat_normalize` @0x10d3c4 (effective shifts from the byte-pair constants:
/// f1 log pre-shift 21, target 2^35, post-shift 5; f0 >>28 (off>>1);
/// f1 affine >>24 (off>>5); f2 >>23; f3..f7 >>29 (off>>6)).
pub fn feat_normalize(f: &mut [i32; 8]) {
    // f1 log pass: v = (f1·sc1_log)>>21 + 1367135488; while v > 2^35: v>>=1, corr += 2^26
    // D11-A: the log-product scale is the native word at 0x76DDA4 = NORM_MISC[1]
    // (2047715991), NOT the affine scale NORM_SCALE[1] (212917186). Native op
    // 0x10d400 `lw $v1,-0x225c($v0)` + 0x10d40c `mult $a0,$v1` (signed 32x32->64).
    let prod = (f[1] as i64).wrapping_mul(NORM_MISC[1] as i64);
    let mut v = (prod >> 21).wrapping_add(NORM_MISC[2] as i64);
    let mut corr: i32 = 0;
    while v > (1i64 << 35) {
        v >>= 1;
        corr = corr.wrapping_add(0x0400_0000);
    }
    let lv = (v >> 5) as i32;
    let f1log = (((fix_log2(lv).wrapping_add(corr) as i64).wrapping_mul(0x4d10_4d42)) >> 32) as i32;
    // f1 affine on the log value: sat32(((f1log − off1>>5)·sc1) >> 24)
    let p1 = ((f1log.wrapping_sub(NORM_OFFSET[1] >> 5)) as i64).wrapping_mul(NORM_SCALE[1] as i64);
    f[1] = sat64(p1 >> 24);
    // f0: sat32(((f0 − off0>>1)·sc0) >> 28)
    let p0 = ((f[0].wrapping_sub(NORM_OFFSET[0] >> 1)) as i64).wrapping_mul(NORM_SCALE[0] as i64);
    f[0] = sat64(p0 >> 28);
    // f2: sat32(((f2 − off2>>6)·sc2) >> 23)
    let p2 = ((f[2].wrapping_sub(NORM_OFFSET[2] >> 6)) as i64).wrapping_mul(NORM_SCALE[2] as i64);
    f[2] = sat64(p2 >> 23);
    // f3: sat32(((f3 − off3>>6)·sc3) >> 23)   (same product shift as f2)
    let p3 = ((f[3].wrapping_sub(NORM_OFFSET[3] >> 6)) as i64).wrapping_mul(NORM_SCALE[3] as i64);
    f[3] = sat64(p3 >> 23);
    // f4..f7: sat32(((fk − offk)·sck) >> 29)   (offsets NOT shifted)
    for k in 4..8 {
        let pk = ((f[k].wrapping_sub(NORM_OFFSET[k])) as i64).wrapping_mul(NORM_SCALE[k] as i64);
        f[k] = sat64(pk >> 29);
    }
}

// ------------------------------------------------------------- GMM classifier

/// `score_kernel` @0x10fcb4: −Σ (L_i·d)² with d = (x−μ)>>1.
fn score_kernel(x: &[i32; 8], mean: &[i32], chol: &[i32]) -> i32 {
    // d[k] = sat32(x[k] − (mean[k] >> 1))   (mean shifted first, then saturating sub)
    let mut d = [0i32; 8];
    for k in 0..8 {
        let diff = x[k] as i64 - (mean[k] >> 1) as i64;
        d[k] = diff.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
    }
    // score = −Σ_i ((v_i² as i64) >> 31) as i32,  v_i = Σ_{j≤i} (chol[i][j]·d[j]) >> 32
    let mut score: i32 = 0;
    for i in 0..8 {
        let mut v: i32 = 0;
        for j in 0..=i {
            v = v.wrapping_add(((chol[i * 8 + j] as i64 * d[j] as i64) >> 32) as i32);
        }
        score = score.wrapping_sub((((v as i64 * v as i64) >> 31) as i32));
    }
    score
}

/// `classifier` @0x10fe90: pairs[c] −= max_g(bias>>13 − mahal_g).
fn classifier(f: &[i32; 8], mem: &mut [i32]) {
    for c in 0..20 {
        let mut best = i32::MIN;
        for g in 0..3 {
            let mean = &MEANS[(c * 3 + g) * 8..];
            let chol = &CHOL[(c * 3 + g) * 64..];
            let s = score_kernel(f, mean, chol).wrapping_add(BIAS[c * 3 + g] >> 13);
            if s > best {
                best = s;
            }
        }
        let p = pair_get(mem, c);
        pair_set(mem, c, p.wrapping_sub(best as i64));
    }
}

// ------------------------------------------------------------- emit rules

/// `emit_categories` @0x10ecb0 (kind 3 post-rule).
/// v12=sat(p12/n), v7=sat(p7/n), v16=sat(p16/n), n=runs−4.
/// If out contains rock (8) (and v12>0) at index i, and 0.978·v7 < v12 or
/// 0.978·v16 < v12: if out contains active (5) → remove entry i; else out[i]=5.
fn emit_categories(kind: i32, mem: &[i32], out: &mut Vec<i32>) {
    if kind != 3 {
        return;
    }
    let n = mem[M_RUNS].wrapping_sub(4) as i64;
    let v12 = sat64(div64(pair_get(mem, 12), n)); // 0x3dc0 -> pair[12]
    let v7 = sat64(div64(pair_get(mem, 7), n));    // 0x3d98 -> pair[7]
    let v16 = sat64(div64(pair_get(mem, 16), n));  // 0x3de0 -> pair[16]
    // loop1: first index of rock (8); only counts when v12 > 0, else keep scanning
    let mut idx7 = 0usize;
    let mut bvar1 = false;
    for i in 0..out.len().min(20) {
        if out[i] == 8 && v12 > 0 {
            bvar1 = true;
            idx7 = i;
            break;
        }
    }
    if !bvar1 {
        return;
    }
    // loop2: out contains active (5)
    let bvar2 = out.iter().take(20).any(|&v| v == 5);
    let frac = |x: i32| -> i32 {
        let p = (x as i64).wrapping_mul(0x7d2f_1aa0u32 as i64);
        (((p >> 32) << 1) | ((p as u32) >> 31) as i64) as i32
    };
    if frac(v7) < v12 || frac(v16) < v12 {
        if bvar2 {
            if idx7 < 19 && idx7 < out.len() {
                out.remove(idx7);
            }
        } else if idx7 < out.len() {
            out[idx7] = 5;
        }
    }
}

/// `emit_categories2` @0x10eaf0 (kind 3 post-rule).
/// v9=sat(p9/n), v6=sat(p6/n), v17=sat(p17/n). If out contains sad (10) at
/// index i and 0.463·v9 < min(v6,v17): if out contains twilight (9) → remove
/// entry i; else out[i]=9 (sad → twilight).
fn emit_categories2(kind: i32, mem: &[i32], out: &mut Vec<i32>) {
    if kind != 3 {
        return;
    }
    let n = mem[M_RUNS].wrapping_sub(4) as i64;
    let v9 = sat64(div64(pair_get(mem, 9), n));   // 0x3da8 -> pair[9]
    let v6 = sat64(div64(pair_get(mem, 6), n));   // 0x3d90 -> pair[6]
    let v17 = sat64(div64(pair_get(mem, 17), n)); // 0x3de8 -> pair[17]
    // loop1: out contains twilight (9) (DAT_0077439a)
    let bvar1 = out.iter().take(20).any(|&v| v == 9);
    // loop2: first index of sad (10); absent → return
    let idx10 = match out.iter().take(20).position(|&v| v == 10) {
        Some(i) => i,
        None => return,
    };
    let m = if v6 <= v17 { v6 } else { v17 }; // min(v6,v17)
    if m < 1 {
        return;
    }
    let p = (v9 as i64).wrapping_mul(0x7684_bda1u32 as i64);
    let scaled = ((((p >> 32) << 1) | ((p as u32) >> 31) as i64) as i32);
    if scaled < m {
        if bvar1 {
            if idx10 < 19 && idx10 < out.len() {
                out.remove(idx10);
            }
        } else if idx10 < out.len() {
            out[idx10] = 9;
        }
    }
}

// ------------------------------------------------------------- category → mask

/// Category ID → DB bit (`result_to_channel_mask` @0x4bd28).
pub const CATEGORY_TO_BIT: [u32; 13] = [
    0x400, // 0  jazz
    0x010, // 1  midnight
    0x001, // 2  morning
    0x008, // 3  night
    0x002, // 4  daytime
    0x020, // 5  active
    0x040, // 6  slow
    0x100, // 7  happy
    0x1000,// 8  rock
    0x004, // 9  twilight
    0x080, // 10 sad
    0x200, // 11 ballad
    0x800, // 12 dance
];

pub fn categories_to_mask(a: &[i32], b: &[i32]) -> u32 {
    let mut m = 0u32;
    for arr in [a, b] {
        for &id in arr.iter() {
            if id < 0 {
                continue;
            }
            if let Some(&bit) = CATEGORY_TO_BIT.get(id as usize) {
                m |= bit;
            }
        }
    }
    m
}

// ------------------------------------------------------------- FFT

/// Native fixed-point FFT-1024 (`fft1024` @0x10cbdc + bitrev helper @0x10caf4),
/// ported instruction-for-instruction from the EBOOT sequence validated
/// bit-exactly against 3,890 captured chunks by `phase9/mipsvm.py`
/// (see native_fft_reproduction in phase9/capture_manifest.json).
///
/// The routine works on the 1024 i32 words with FLAT WORD INDEXING exactly as
/// the disassembly does (verified by VM memory-access traces: every lw/sw
/// address, the twiddle-table indices, and the stage geometry below were
/// extracted empirically from `mipsvm` runs, not inferred).
///
/// Structure (disasm 0x10cbdc–0x10cfdc):
/// 1. bitrev helper: net 32-bit word permutation `BITREV_PERM` (position →
///    source; standard 10-bit bit-reversal, extracted empirically by probing
///    the helper in the MIPS VM, phase9/bitrev_perm.json).
/// 2. pre-stage 1 (0x10cc3c): butterflies on adjacent word pairs across the
///    whole buffer, `sra 1` on each input before add/sub.
/// 3. pre-stage 2 (0x10cc78): distance-2 word butterflies; the two middle
///    words are only `sra 1`-scaled.
/// 4. stages t2 = 2..9 (0x10ccec), half = 2^(t2-1), block = 2^t2 (words):
///    - j=0 butterflies (0x10cd14): pairs (k, k+half) for k = 0..n-half
///      step half, `(a>>1) ± (b>>1)` (addu/subu);
///    - twiddle loop j=1..half-1 (0x10cdb4): tables `FFT_COS`@0x773f88 /
///      `FFT_SIN`@0x773b88 (512-entry Q15 full-circle: sin[k] =
///      −32768·sin(2πk/1024)), index `j << (10−t2)`; each product is the
///      signed >>16 idiom `(hi<<16)|(lo>>>16)` = floor64(p/2^16) (multu +
///      sign-extension madds); with pj=base+j, pmj=base+half−j,
///      pmj2=base+half+j, pbj=base+block−j:
///      t1 = ((wc·w[pmj2])>>16) + ((ws·w[pbj])>>16),
///      t2v = ((ws·w[pmj2])>>16) − ((wc·w[pbj])>>16),
///      w[pj]=(w[pj]>>1)+t1, w[pmj]=(w[pj]>>1)−t1,
///      w[pmj2]=t2v−(w[pbj]>>1), w[pbj]=(w[pbj]>>1)+t2v (addu/subu);
///    - tail loop (0x10cf78): words i = half..n−1 (step block) and
///      i+half get an extra `sra 1` — words half..2·half−1 are therefore
///      scaled twice (once by the j=0 butterfly result, once here); this is
///      native behavior, reproduced exactly.
/// Total scaling ≈ 2^-10. No floating point anywhere.
pub fn fft1024_native_inplace(buf: &mut [i32]) {
    debug_assert_eq!(buf.len(), NCHUNK);
    const N: usize = 1024;
    // 1. bit-reversal permutation (helper @0x10caf4 net effect)
    let mut tmp = [0i32; NCHUNK];
    for i in 0..NCHUNK {
        tmp[i] = buf[BITREV_PERM[i] as usize];
    }
    buf.copy_from_slice(&tmp);

    // 2. pre-stage 1: adjacent word pairs (0x10cc3c)
    for p in (0..N).step_by(2) {
        let a = buf[p] >> 1;
        let b = buf[p + 1] >> 1;
        buf[p] = a.wrapping_add(b);
        buf[p + 1] = a.wrapping_sub(b);
    }
    // 3. pre-stage 2: distance-2 word pairs (0x10cc78; middle words only scaled)
    for p in (0..N).step_by(4) {
        let a0 = buf[p] >> 1;
        let a1 = buf[p + 1] >> 1;
        let a2 = buf[p + 2] >> 1;
        let a3 = buf[p + 3] >> 1;
        buf[p] = a0.wrapping_add(a2);
        buf[p + 1] = a1;
        buf[p + 2] = a0.wrapping_sub(a2);
        buf[p + 3] = a3;
    }
    // 4. main stages t2 = 2..9 (flat word indexing; geometry and the twiddle
    //    access extracted from VM memory-op traces + capstone disassembly of
    //    0x10ccec..0x10d1dc). Per stage half = 2^t2, block = 2*half:
    //    - j=0 butterflies (0x10cd14): pairs (base, base+half), (a>>1)±(b>>1);
    //    - twiddle loop j = 1..half/2-1 (main path 0x10cdb4 for t2<5, second
    //      function 0x10d04c for t2>=5 — same math): table index ti = j <<
    //      (9-t2); ws = FFT_COS[ti] (cos table @0x773f88), wc = FFT_SIN[ti]
    //      (sin table @0x773b88). Each product is the native multu +
    //      sign-correction-madd idiom `prod()` below (NOT arithmetic >>16).
    //      With A=w[pj], B=w[pmj], C=w[pmj2], D=w[pbj] for pj=base+j,
    //      pmj=base+half-j, pmj2=base+half+j, pbj=base+block-j:
    //        t1v = prod(C,ws)+prod(D,wc); t4v = prod(D,ws)-prod(C,wc);
    //        w[pj]=(A>>1)+t1v; w[pmj]=(A>>1)-t1v;
    //        w[pmj2]=t4v-(B>>1); w[pbj]=(B>>1)+t4v;
    //    - tail loop (0x10cf78): extra sra 1 on words at half/2 + k*block and
    //      3*half/2 + k*block (the j=half/2 positions).
    for t2 in 2..10u32 {
        let half = 1usize << t2;
        let block = half << 1;
        // j=0 butterflies: pairs (base, base+half) (0x10cd14)
        for base in (0..N).step_by(block) {
            let a = buf[base] >> 1;
            let b = buf[base + half] >> 1;
            buf[base] = a.wrapping_add(b);
            buf[base + half] = a.wrapping_sub(b);
        }
        // twiddle loop j=1..half/2-1
        let sh = 9 - t2;
        for j in 1..(half / 2) {
            let ti = (j << sh) as usize; // table index = j << (9-t2)
            let ws = FFT_COS[ti] as i32; // cos table @0x773f88
            let wc = FFT_SIN[ti] as i32; // sin table @0x773b88
            for base in (0..N).step_by(block) {
                let pj = base + j;
                let pmj = base + half - j;
                let pmj2 = base + half + j;
                let pbj = base + block - j;
                let a = buf[pj];
                let b = buf[pmj];
                let c = buf[pmj2];
                let d = buf[pbj];
                let t1v = prod(c, ws).wrapping_add(prod(d, wc));
                let t4v = prod(d, ws).wrapping_sub(prod(c, wc));
                buf[pj] = (a >> 1).wrapping_add(t1v);
                buf[pmj] = (a >> 1).wrapping_sub(t1v);
                buf[pmj2] = t4v.wrapping_sub(b >> 1);
                buf[pbj] = (b >> 1).wrapping_add(t4v);
            }
        }
        // tail loop (0x10cf78): sra 1 on half/2 + k*block and 3half/2 + k*block
        let a0 = half / 2;
        let mut k = 0usize;
        while a0 + k * block < N {
            buf[a0 + k * block] >>= 1;
            buf[half + a0 + k * block] >>= 1;
            k += 1;
        }
    }
}

/// Native twiddle product idiom (multu + two sign-correction madds, then
/// `(hi<<16)|(lo>>>16)` on the *unsigned* 64-bit product). This is NOT the
/// same as an arithmetic `>>16` of the signed product: the Allegrex sequence
/// keeps the unsigned low word's high half and the corrected accumulator's
/// low half. Validated bit-exact against 3970 native FFT captures (phase 10A).
#[inline]
fn prod(x: i32, w: i32) -> i32 {
    let p = (x as u32 as u64).wrapping_mul(w as u32 as u64);
    let lo0 = (p & 0xFFFF_FFFF) as u32;
    let hi0 = ((p >> 32) & 0xFFFF_FFFF) as u32;
    let sx = if x < 0 { -1i64 } else { 0 };
    let sw = if w < 0 { -1i64 } else { 0 };
    let lo1 = ((hi0 as i32 as i64).wrapping_add((w as i64).wrapping_mul(sx))) as u32;
    let lo2 = ((lo1 as i32 as i64).wrapping_add((x as i64).wrapping_mul(sw))) as u32;
    ((lo2.wrapping_shl(16) | (lo0 >> 16)) as u32) as i32
}

/// Radix-2 DIF-style FFT on 512 interleaved complex pairs (1024 ints), with
/// >>1 (floor) scaling per stage, matching `spectral_stage` @0x10cbdc scaling.
/// RETAINED for differential comparison only (superseded by
/// `fft1024_native_inplace`, phase 10A); not used by the production pipeline.
pub fn fft512_inplace(buf: &mut [i32]) {
    let mut re = [0f64; 512];
    let mut im = [0f64; 512];
    for i in 0..512 {
        re[i] = buf[2 * i] as f64;
        im[i] = buf[2 * i + 1] as f64;
    }
    // bit-reversal permutation
    let mut j = 0usize;
    for i in 1..512 {
        let mut bit = 512 >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    // stages with per-stage halving (floor, like sra)
    let mut len = 2;
    while len <= 512 {
        let ang = -std::f64::consts::PI * 2.0 / len as f64;
        let (ws, wc) = (ang.sin(), ang.cos());
        let half = len / 2;
        let mut i = 0;
        while i < 512 {
            let (mut si, mut ci) = (1.0f64, 1.0f64);
            for k in 0..half {
                let a = i + k;
                let b = a + half;
                let tr = re[b] * ci - im[b] * si;
                let ti = re[b] * si + im[b] * ci;
                re[b] = ((re[a] - tr) * 0.5).floor();
                im[b] = ((im[a] - ti) * 0.5).floor();
                re[a] = ((re[a] + tr) * 0.5).floor();
                im[a] = ((im[a] + ti) * 0.5).floor();
                let ns = si * wc + ci * ws;
                ci = ci * wc - si * ws;
                si = ns;
            }
            i += len;
        }
        len <<= 1;
    }
    for i in 0..512 {
        buf[2 * i] = re[i].clamp(i32::MIN as f64, i32::MAX as f64) as i32;
        buf[2 * i + 1] = im[i].clamp(i32::MIN as f64, i32::MAX as f64) as i32;
    }
}

// ------------------------------------------------------------- top-level

/// Analyze mono 22050 Hz i16 PCM → 13-bit channel mask.
pub fn analyze_mono_22050(pcm: &[i16]) -> u32 {
    let mut s = Session::default();
    s.mem[M_INIT1] = 1; // record_parse configured the session
    for chunk in pcm.chunks(NCHUNK) {
        if chunk.len() < NCHUNK {
            break;
        }
        let mut c = [0i16; NCHUNK];
        c.copy_from_slice(chunk);
        s.push_chunk(&c);
    }
    s.record_open_backfill();
    s.channel_mask()
}

/// Resample arbitrary-rate mono/stereo i16 PCM to 22050 Hz mono using a
/// windowed-sinc resampler (the PSP path uses FIR kernels @0x76dd10 etc.;
/// this is the accuracy-equivalent replacement).
pub fn resample_to_22050(pcm: &[i16], rate: u32, channels: u32) -> Vec<i16> {
    let ch = channels.max(1) as usize;
    let mono: Vec<f64> = if ch == 1 {
        pcm.iter().map(|&s| s as f64).collect()
    } else {
        pcm.chunks_exact(2).map(|p| (p[0] as f64 + p[1] as f64) * 0.5).collect()
    };
    if rate == 22050 {
        return mono.iter().map(|&v| v.clamp(i16::MIN as f64, i16::MAX as f64) as i16).collect();
    }
    let ratio = 22050.0 / rate as f64;
    let taps = 64usize;
    let out_len = (mono.len() as f64 * ratio) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let center = i as f64 / ratio;
        let mut acc = 0.0f64;
        let lo = (center.floor() as usize).saturating_sub(taps / 2);
        for k in 0..taps {
            let idx = lo + k;
            if idx >= mono.len() {
                break;
            }
            let x = idx as f64 - center;
            let w = if x == 0.0 {
                1.0
            } else {
                let px = std::f64::consts::PI * x * ratio;
                px.sin() / px
            };
            let win = 0.5 + 0.5 * (std::f64::consts::PI * (k as f64 / taps as f64)).cos();
            acc += mono[idx] * w * win;
        }
        out.push(acc.clamp(i16::MIN as f64, i16::MAX as f64) as i16);
    }
    out
}

// ------------------------------------------------- native input chain (10A)

/// Rate → native session rate index (`session_init` @0x10b2e4). Returns `None`
/// for rates the PSP session rejects.
pub fn native_rate_index(rate: u32) -> Option<usize> {
    match rate {
        22050 => Some(0),
        32000 => Some(1),
        44100 => Some(2),
        48000 => Some(3),
        _ => None,
    }
}

/// Native downmix: stereo `0x10d82c` computes `((int16)L + (int16)R) << 13`
/// (Q14 mean ×2); the mono path (`record_add` @0x10b560) computes `s << 14`.
/// Output words are the Q14 values the native pipeline puts in buffer B.
pub fn native_downmix(pcm: &[i16], channels: u32) -> Vec<i32> {
    if channels > 1 {
        pcm.chunks_exact(2)
            .map(|p| (p[0] as i32).wrapping_add(p[1] as i32).wrapping_shl(13))
            .collect()
    } else {
        pcm.iter().map(|&s| (s as i32) << 14).collect()
    }
}

/// 44100→22050 decimation FIR (`FUN_0010d860`, 40 taps @0x76dd10, decimate 2).
///
/// Output `y[g] = Σ_{j=0..39} (tap[j] · x[2g−37+j]) >> 16`, accumulated with
/// wrapping 32-bit adds, samples outside the input range read as zero (the
/// native history buffer is zero-initialised at session start). The per-tap
/// product is the native `(hi<<16)|(lo>>16)` idiom, which is exactly the low
/// 32 bits of the arithmetic `>>16` of the signed 64-bit product.
///
/// Validated BIT-EXACT against the Phase-9 captures: 18/18 prepared dirs ×
/// 969 chunks × 1024 words (`resampled.bin`), and 0/992256 mismatches on the
/// whole-stream model for prepared_a00.
pub fn fir_decimate_44100(x: &[i32]) -> Vec<i32> {
    let n = x.len() / 2;
    let mut y = Vec::with_capacity(n);
    let len = x.len() as i64;
    for g in 0..n {
        let mut acc: i64 = 0;
        let base = 2 * g as i64 - 37;
        for j in 0..40 {
            let idx = base + j as i64;
            if idx >= 0 && idx < len {
                acc += (FIR_44100[j] as i64 * x[idx as usize] as i64) >> 16;
            }
        }
        y.push(acc as i32);
    }
    y
}

/// 32000 / 48000 → 22050 polyphase resampler (`FUN_0010e324` / `FUN_0010de5c`).
///
/// The native resampler is **chunk-synchronous**: the driver calls it once per
/// full input chunk of `IN = RS_IN_FRAMES[rate_idx]` stereo frames, and the
/// function runs a continuous rational resampler *within* that chunk, then
/// reduces its phase accumulator by `DEN · IN` (the epilogue write-back to
/// `session+0x3e20`) and carries the last `HIST = RS_HIST[rate_idx]` input words
/// into the next call (`FUN_00137cbc`). Each call's output is zero-padded to
/// 0x400 (1024) words.
///
/// Per output sample, with `phase` the persistent accumulator, `i = floor(phase/DEN)`
/// and `branch = phase − DEN·i` (0 .. DEN−1):
/// ```text
/// 32000 (TAPS=16, 2·TAPS=32 taps):
///   sp  = (branch == DEN−1)                       ; special path @0x10ead8
///   b2  = DEN−1 if sp else DEN−2−branch
///   t in 0..TAPS     : c = P[branch][t+1] if sp else P[branch][t]
///   t in TAPS..2TAPS : c = P[b2][2·TAPS−1−t]
/// 48000 (TAPS=40, single row):
///   t in 0..TAPS     : c = P[branch][t]
///   sample = xbuf[HIST + i − t]                   ; xbuf = history ++ chunk
///   acc = Σ (sample · c) >> 16                    ; per-term arithmetic >>16,
///                                                  ;   wrapping i32 sum
///   out = acc << 1                                ; wrapping i32 (0x10d908 sll 1)
///   phase += PHINC ; ni = i + ADV ; i = ni − (phase < DEN·ni ? 1 : 0)
/// ```
/// The `branch == DEN−1` special path reads `P[DEN−1][t+1]` with a contiguous
/// halfword pointer; at `t == TAPS−1` that reads the one-past-the-bank config
/// word `POLY_32000_OVERFLOW`.
///
/// VALIDATED BIT-EXACT (Phase 13B) against the Phase-12C per-chunk
/// `resampled_pre_dc` captures: 11 full 969-chunk streams (6× 32000, 5× 48000),
/// 0 mismatches, plus exact per-chunk phase carry (32000: 7055→49→83, final 321;
/// 48000: final 212) and history carry across chunk boundaries.
pub fn polyphase_resample(x: &[i32], rate_idx: usize) -> Vec<i32> {
    let (den, phinc, adv, taps, hist_n, in_frames, init_phase, bank): (
        i32, i32, i32, usize, usize, usize, i32, &[i16],
    ) = match rate_idx {
        1 => (RS_DEN[1], RS_PHINC[1], RS_ADV[1], RS_TAPS[1] as usize,
              RS_HIST[1] as usize, RS_IN_FRAMES[1] as usize, RS_INIT_PHASE[1], &POLY_32000),
        3 => (RS_DEN[3], RS_PHINC[3], RS_ADV[3], RS_TAPS[3] as usize,
              RS_HIST[3] as usize, RS_IN_FRAMES[3] as usize, RS_INIT_PHASE[3], &POLY_48000),
        _ => return Vec::new(),
    };
    let out_frames = den * in_frames as i32; // loop bound: phase < DEN · IN
    let mut out: Vec<i32> = Vec::new();
    if x.len() < in_frames {
        return out;
    }
    let mut hist = vec![0i32; hist_n];
    let mut phase = init_phase;
    for chunk in x.chunks(in_frames) {
        if chunk.len() < in_frames {
            break; // native feeds only full IN-frame chunks; a partial tail is dropped
        }
        // Staging buffer: [history words][current chunk words], matching the
        // native i32 buffer at a0 (history zero-initialised at session start).
        let mut xbuf = Vec::with_capacity(hist_n + in_frames);
        xbuf.extend_from_slice(&hist);
        xbuf.extend_from_slice(chunk);

        let nout_start = out.len();
        let mut i = phase.div_euclid(den);
        while phase < out_frames {
            let branch = phase - i * den; // 0 .. den-1
            let mut acc: i32 = 0;
            if rate_idx == 1 {
                // 32000: 2·TAPS taps, with the branch == DEN-1 special path.
                let taps_i = taps as i32;
                let sp = branch == den - 1;
                let b2 = if sp { den - 1 } else { den - 2 - branch };
                for t in 0..(2 * taps) {
                    let ti = t as i32;
                    let c: i16 = if t < taps {
                        if sp {
                            let idx = (branch * taps_i + ti + 1) as usize;
                            if idx < bank.len() { bank[idx] } else { POLY_32000_OVERFLOW }
                        } else {
                            bank[(branch * taps_i + ti) as usize]
                        }
                    } else {
                        bank[(b2 * taps_i + (2 * taps_i - 1 - ti)) as usize]
                    };
                    let s = xbuf[(hist_n as i32 + i - ti) as usize];
                    acc = acc.wrapping_add(((c as i64 * s as i64) >> 16) as i32);
                }
            } else {
                // 48000: TAPS taps, single coefficient row, no special path.
                let taps_i = taps as i32;
                for t in 0..taps {
                    let ti = t as i32;
                    let c = bank[(branch * taps_i + ti) as usize];
                    let s = xbuf[(hist_n as i32 + i - ti) as usize];
                    acc = acc.wrapping_add(((c as i64 * s as i64) >> 16) as i32);
                }
            }
            out.push(acc.wrapping_mul(2));
            phase += phinc;
            let ni = i + adv;
            i = ni - if phase < den * ni { 1 } else { 0 };
        }
        // Zero-pad this chunk's output to 0x400 words (native chunk buffer).
        while out.len() < nout_start + NCHUNK {
            out.push(0);
        }
        // Carry the last HIST input words and the reduced phase into the next chunk.
        hist.copy_from_slice(&chunk[chunk.len() - hist_n..]);
        phase -= out_frames;
    }
    out
}

/// Full native input chain: PCM at any PSP-supported rate/channels → the Q14
/// i32 word stream the native pipeline feeds into buffer B.
///
/// Returns `None` for unsupported rates. 22050 input is copied verbatim after
/// the mono `<<14` scaling (`record_add` @0x10b5a4).
pub fn native_input_chain(pcm: &[i16], rate: u32, channels: u32) -> Option<Vec<i32>> {
    let ridx = native_rate_index(rate)?;
    let dm = native_downmix(pcm, channels);
    let y = match ridx {
        0 => dm,
        2 => fir_decimate_44100(&dm),
        1 | 3 => polyphase_resample(&dm, ridx),
        _ => unreachable!(),
    };
    Some(y)
}

/// Chunked driver over the native input chain: produces the 1024-word Q14
/// chunks the session consumes.
///
/// The native resampler windows span chunk boundaries and the native session
/// carries the tail in its history buffer (`FUN_00137cbc`); the whole-stream
/// model in `native_input_chain` reproduces that carry exactly (validated
/// bit-exact across all 969 chunks of every capture), so the driver computes
/// the stream once and hands out 1024-word slices.
#[derive(Debug, Clone)]
pub struct NativeChain {
    words: Vec<i32>,
    pos: usize,
}

impl NativeChain {
    pub fn new(pcm: &[i16], rate: u32, channels: u32) -> Option<Self> {
        Some(Self { words: native_input_chain(pcm, rate, channels)?, pos: 0 })
    }

    /// Total Q14 words produced by the chain.
    pub fn len(&self) -> usize {
        self.words.len()
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// Next full 1024-word chunk, or `None` when fewer than 1024 words remain
    /// (the native pipeline also stops at a partial chunk).
    pub fn next_chunk(&mut self) -> Option<[i32; NCHUNK]> {
        if self.words.len() - self.pos < NCHUNK {
            return None;
        }
        let mut c = [0i32; NCHUNK];
        c.copy_from_slice(&self.words[self.pos..self.pos + NCHUNK]);
        self.pos += NCHUNK;
        Some(c)
    }
}

/// Analyze PCM at a PSP-supported rate/channels through the native input chain
/// (phase 10A) → 13-bit channel mask.
pub fn analyze_native(pcm: &[i16], rate: u32, channels: u32) -> u32 {
    let words = match native_input_chain(pcm, rate, channels) {
        Some(w) => w,
        None => return 0,
    };
    let mut s = Session::default();
    s.mem[M_INIT1] = 1;
    for chunk in words.chunks(NCHUNK) {
        if chunk.len() < NCHUNK {
            break;
        }
        let mut c = [0i32; NCHUNK];
        c.copy_from_slice(chunk);
        s.push_chunk_native(&c);
    }
    s.record_open_backfill();
    s.channel_mask()
}

/// Analyze PCM at an arbitrary rate/channels → 13-bit channel mask.
pub fn analyze(pcm: &[i16], rate: u32, channels: u32) -> u32 {
    let mono = resample_to_22050(pcm, rate, channels);
    analyze_mono_22050(&mono)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mask_mapping() {
        assert_eq!(categories_to_mask(&[0, 2], &[5]), 0x400 | 0x001 | 0x020);
    }
    #[test]
    fn fix_div_sqrt() {
        // q must converge near the fixed point of q·(3/2 − xn·q²) (Q29)
        let (q1, r1) = fix_div(0x0100_0000, 30);
        let (q2, r2) = fix_div(0x00ab_cd00, 18);
        assert!(q1 > 0 && q2 > 0, "q1={q1:#x} q2={q2:#x}");
        assert!(r1 > 0 && r2 > 0);
    }
    #[test]
    fn pipeline_runs() {
        let n = 22050 * 3;
        let sine: Vec<i16> = (0..n)
            .map(|i| {
                (6000.0 * (2.0 * std::f64::consts::PI * 1000.0 * i as f64 / 22050.0).sin()) as i16
            })
            .collect();
        // deterministic pseudo-noise
        let mut st = 0x1234_5678u32;
        let noise: Vec<i16> = (0..n)
            .map(|_| {
                st = st.wrapping_mul(1664525).wrapping_add(1013904223);
                ((st >> 15) as i16) & 0x7fff
            })
            .collect();
        let run = |pcm: &[i16]| -> Session {
            let mut s = Session::default();
            s.mem[M_INIT1] = 1;
            for chunk in pcm.chunks(NCHUNK) {
                if chunk.len() < NCHUNK {
                    break;
                }
                let mut c = [0i16; NCHUNK];
                c.copy_from_slice(chunk);
                s.push_chunk(&c);
            }
            s.record_open_backfill();
            s
        };
        let s1 = run(&sine);
        let s2 = run(&noise);
        // The classifier must discriminate between different signals
        // (a pure sine may legitimately map to no channel).
        assert_ne!(s1.debug_pairs(), s2.debug_pairs(), "pairs must differ");
    }
}

//! Isolated local audio playback (Phase 9 Tier 2).
//!
//! The Moodwave engine has **no playback subsystem** (discovery §8): its decode
//! path is analysis-only (a bounded ≈45 s window) and is not an audio pipeline.
//! This module is a deliberately integrated local component — `rodio` (which
//! reuses symphonia for decode) over the platform output stream — kept fully
//! isolated from the render loop and the engine worker.
//!
//! Dynamic Normalizer (ADR-018): with the Sound Settings toggle ON, every
//! track plays at the static gain stored at analysis time (unity when the
//! record predates the feature). The gain is applied by a per-sample f32 gain
//! filter in front of the sink — the same domain as the web shell's Web Audio
//! `GainNode` — and every gain change (track switch or live toggle) glides
//! over the original mixer's ramp interval: 3136 samples ≈ 71 ms @44.1 kHz
//! (RE report §5; web parity `player.ts` `RAMP_SEC`).
//!
//! Honesty contract: if no audio device is available (e.g. a headless CI or a
//! WSL session without an ALSA server), or the binary was built with the
//! `playback` feature disabled, `device_error` is set and playback commands
//! report that error instead of pretending audio started. The UI's play/pause
//! transport state is a legitimate UI state; it never claims a fake audio
//! success.

#[cfg(feature = "playback")]
use rodio::Source;
#[cfg(feature = "playback")]
use std::sync::atomic::{AtomicU32, Ordering};
#[cfg(feature = "playback")]
use std::sync::mpsc::{self, Receiver, TryRecvError};
#[cfg(feature = "playback")]
use std::sync::Arc;
#[cfg(feature = "playback")]
use std::thread;
#[cfg(feature = "playback")]
use std::time::Duration;

/// PSP mixer ramp interval, in samples: the original's ramp engine steps over
/// 0x70 chunks × 28 samples per gain change (RE report §5) — 3136 samples,
/// ≈ 71 ms @44.1 kHz. Every gain change here glides over exactly this many
/// samples (sample-driven, like the original's chunk-driven ramp).
#[cfg(feature = "playback")]
const RAMP_SAMPLES: usize = 3136;

/// UI thread → audio thread gain signal (ADR-018). The UI writes the new
/// target and bumps the generation; the audio thread ([`GainSource`]) picks
/// it up on its next sample and glides over the ramp interval. Atomics only —
/// no lock is ever taken on the audio thread.
#[cfg(feature = "playback")]
struct GainSignal {
    target_bits: AtomicU32,
    generation: AtomicU32,
}

#[cfg(feature = "playback")]
impl GainSignal {
    fn new(target: f32) -> Arc<Self> {
        Arc::new(Self {
            target_bits: AtomicU32::new(target.to_bits()),
            // Generation 1: a fresh signal always carries a pending target,
            // so the first sample ramps in from the previous gain.
            generation: AtomicU32::new(1),
        })
    }

    /// Retarget the gain (live toggle / next track). Cheap: the audio thread
    /// notices on its next sample. The `SeqCst` fetch_add after the relaxed
    /// store is the release that publishes the target to the reader's
    /// `Acquire` load of the generation.
    fn set(&self, target: f32) {
        self.target_bits.store(target.to_bits(), Ordering::Relaxed);
        self.generation.fetch_add(1, Ordering::SeqCst);
    }
}

/// Per-sample gain filter with the PSP's 3136-sample ramp (ADR-018). Wraps
/// the decoded stream (rodio `Decoder` converted to f32) and multiplies every
/// sample by the current ramped gain. All ramp state lives on the audio
/// thread — the only shared piece is the atomic [`GainSignal`], so the UI
/// thread never blocks playback and the audio thread never waits on it.
#[cfg(feature = "playback")]
struct GainSource<S> {
    inner: S,
    signal: Arc<GainSignal>,
    /// Last signal generation consumed (0 = none yet: the pending target
    /// always ramps in, even for the very first track).
    applied_gen: u32,
    /// Gain applied to the most recently produced sample.
    current: f32,
    ramp_start: f32,
    ramp_target: f32,
    ramp_done: usize,
    ramp_total: usize,
}

#[cfg(feature = "playback")]
impl<S: Source<Item = f32>> GainSource<S> {
    /// `start_gain` is the level the stream begins from — the previous
    /// playback's last gain — so a track switch glides from the old level
    /// instead of jumping (web parity: `setGain` ramps from the current
    /// value).
    fn new(inner: S, signal: Arc<GainSignal>, start_gain: f32) -> Self {
        Self {
            inner,
            signal,
            applied_gen: 0,
            current: start_gain,
            ramp_start: start_gain,
            ramp_target: start_gain,
            ramp_done: 0,
            ramp_total: 0,
        }
    }

    fn begin_ramp(&mut self, target: f32) {
        self.ramp_start = self.current;
        self.ramp_target = target;
        self.ramp_done = 0;
        if (target - self.current).abs() < f32::EPSILON {
            // Already there: no glide, and exact (assignment, not
            // interpolation).
            self.current = target;
            self.ramp_total = 0;
        } else {
            self.ramp_total = RAMP_SAMPLES;
        }
    }

    fn advance_ramp(&mut self) {
        if self.ramp_done < self.ramp_total {
            self.ramp_done += 1;
            let p = self.ramp_done as f32 / self.ramp_total as f32;
            self.current = self.ramp_start + (self.ramp_target - self.ramp_start) * p;
        } else {
            // Ramp complete (or never started): hold exactly on target.
            self.current = self.ramp_target;
        }
    }
}

#[cfg(feature = "playback")]
impl<S> Iterator for GainSource<S>
where
    S: Source<Item = f32>,
{
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let s = self.inner.next()?;
        // Pick up a retarget written by the UI thread (live toggle, or the
        // pending target of a fresh track) and start the glide.
        let gen = self.signal.generation.load(Ordering::Acquire);
        if gen != self.applied_gen {
            self.applied_gen = gen;
            let target = f32::from_bits(self.signal.target_bits.load(Ordering::Acquire));
            self.begin_ramp(target);
        }
        self.advance_ramp();
        Some(s * self.current)
    }
}

#[cfg(feature = "playback")]
impl<S> Source for GainSource<S>
where
    S: Source<Item = f32>,
{
    fn current_frame_len(&self) -> Option<usize> {
        self.inner.current_frame_len()
    }
    fn channels(&self) -> u16 {
        self.inner.channels()
    }
    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }
    /// OS scrub support (media session seek): delegate to the decoder so a
    /// seek lands on the underlying source instead of failing with the
    /// trait's default `NotSupported`.
    fn try_seek(&mut self, position: Duration) -> Result<(), rodio::source::SeekError> {
        self.inner.try_seek(position)
    }
}

/// Owns the output stream + the current sink. Lives on the UI thread; audio
/// mixing runs on cpal's own thread, so it never blocks rendering.
#[cfg(feature = "playback")]
pub struct Playback {
    // The OutputStream must stay alive for audio to keep playing; it is held
    // here and dropped only on shutdown.
    _stream: Option<rodio::OutputStream>,
    handle: Option<rodio::OutputStreamHandle>,
    sink: Option<rodio::Sink>,
    /// Short-lived sink for the startup soundscape (UI_SPEC §10). Kept alive
    /// until the buffer ends; replaced (not queued) on re-play so a
    /// second launch never stacks sounds.
    jingle_sink: Option<rodio::Sink>,
    /// Generated off the render thread; consumed once the PCM is ready.
    jingle_pending: Option<Receiver<Vec<f32>>>,
    /// Live gain retarget signal for the current sink (ADR-018): `None` when
    /// nothing is playing.
    gain_signal: Option<Arc<GainSignal>>,
    /// Last applied playback gain — the starting level of the next ramp.
    last_gain: f32,
    pub device_error: Option<String>,
    pub current_path: Option<String>,
    pub playing: bool,
}

#[cfg(feature = "playback")]
impl Default for Playback {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "playback")]
impl Playback {
    pub fn new() -> Self {
        match rodio::OutputStream::try_default() {
            Ok((stream, handle)) => Playback {
                _stream: Some(stream),
                handle: Some(handle),
                sink: None,
                jingle_sink: None,
                jingle_pending: None,
                gain_signal: None,
                last_gain: 1.0,
                device_error: None,
                current_path: None,
                playing: false,
            },
            Err(e) => Playback {
                _stream: None,
                handle: None,
                sink: None,
                jingle_sink: None,
                jingle_pending: None,
                gain_signal: None,
                last_gain: 1.0,
                device_error: Some(e.to_string()),
                current_path: None,
                playing: false,
            },
        }
    }

    /// Start (or restart) playback of `path` at the given Dynamic
    /// Normalizer gain (ADR-018: the stored per-track gain when the Sound
    /// Settings toggle is ON, unity otherwise). The gain glides in from the
    /// previous playback's level over the PSP ramp interval. Returns `Err`
    /// with the reason (no device, unreadable file, undecodable audio) —
    /// never a silent no-op.
    pub fn play(&mut self, path: &str, gain: f32) -> Result<(), String> {
        let handle = self.handle.as_ref().ok_or_else(|| {
            self.device_error
                .clone()
                .unwrap_or_else(|| "no audio device".to_string())
        })?;
        let file = std::fs::File::open(path).map_err(|e| format!("open {path}: {e}"))?;
        // Decode (rodio reuses symphonia) → f32 domain → per-sample gain.
        // The Decoder yields i16; converting to f32 HERE applies the gain at
        // full precision instead of quantizing at i16 (the sink would convert
        // to f32 anyway — same domain as the web shell's GainNode).
        let gain = gain.max(0.0);
        let decoder = rodio::Decoder::new(std::io::BufReader::new(file))
            .map_err(|e| format!("play {path}: {e}"))?;
        let signal = GainSignal::new(gain);
        let source = GainSource::new(
            decoder.convert_samples::<f32>(),
            Arc::clone(&signal),
            self.last_gain,
        );
        if let Some(old) = self.sink.take() {
            old.stop();
        }
        self.gain_signal = None;
        let sink = rodio::Sink::try_new(handle).map_err(|e| format!("play {path}: {e}"))?;
        sink.append(source);
        self.sink = Some(sink);
        self.gain_signal = Some(signal);
        self.last_gain = gain;
        self.current_path = Some(path.to_string());
        self.playing = true;
        Ok(())
    }

    /// Start synthesizing the startup soundscape without blocking rendering.
    pub fn play_jingle(&mut self) -> Result<(), String> {
        self.handle.as_ref().ok_or_else(|| {
            self.device_error
                .clone()
                .unwrap_or_else(|| "no audio device".to_string())
        })?;
        let (tx, rx) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("moodwave-startup-audio".to_string())
            .spawn(move || {
                let _ = tx.send(crate::jingle::synth());
            })
            .map_err(|e| format!("start startup audio synthesis: {e}"))?;
        self.jingle_pending = Some(rx);
        Ok(())
    }

    /// Queue the synthesized startup sound once the background worker has
    /// finished. Called on the UI thread; empty polls never wait.
    pub fn update_jingle(&mut self) -> Result<(), String> {
        let samples = match self.jingle_pending.as_ref() {
            Some(rx) => match rx.try_recv() {
                Ok(samples) => samples,
                Err(TryRecvError::Empty) => return Ok(()),
                Err(TryRecvError::Disconnected) => {
                    self.jingle_pending = None;
                    return Err("startup audio synthesis worker stopped".to_string());
                }
            },
            None => return Ok(()),
        };
        self.jingle_pending = None;
        let handle = self
            .handle
            .as_ref()
            .ok_or_else(|| "audio device closed before startup sound was ready".to_string())?;
        let src = rodio::buffer::SamplesBuffer::new(1, crate::jingle::SAMPLE_RATE, samples);
        let sink = rodio::Sink::try_new(handle).map_err(|e| format!("startup audio: {e}"))?;
        sink.append(src);
        self.jingle_sink = Some(sink);
        Ok(())
    }

    /// Live gain change (Sound Settings toggle, ADR-018): the playing sink
    /// glides to the new gain over the PSP ramp interval; with nothing
    /// playing the value is simply remembered for the next track.
    pub fn set_gain(&mut self, gain: f32) {
        let gain = gain.max(0.0);
        self.last_gain = gain;
        if let Some(sig) = &self.gain_signal {
            sig.set(gain);
        }
    }

    pub fn pause(&mut self) {
        if let Some(s) = &self.sink {
            s.pause();
        }
        self.playing = false;
    }

    pub fn resume(&mut self) {
        if let Some(s) = &self.sink {
            s.play();
        }
        self.playing = true;
    }

    /// True when the current sink has drained (playback ended naturally).
    pub fn finished(&self) -> bool {
        self.sink.as_ref().map(|s| s.empty()).unwrap_or(false)
    }

    /// The playhead position of the current sink in milliseconds
    /// (media-session position ticker). `None` when nothing is playing.
    pub fn position_ms(&self) -> Option<u64> {
        self.sink
            .as_ref()
            .map(|s| s.get_pos().as_millis().min(u64::MAX as u128) as u64)
    }

    /// Seek the playing sink to `pos` (OS scrub bar / MPRIS `Seek`).
    /// `false` when nothing is playing or the decoder cannot seek — the
    /// caller keeps the UI honest rather than pretending the seek landed.
    pub fn try_seek(&self, pos: Duration) -> bool {
        match &self.sink {
            Some(s) => s.try_seek(pos).is_ok(),
            None => false,
        }
    }

    pub fn stop(&mut self) {
        if let Some(s) = self.sink.take() {
            s.stop();
        }
        self.gain_signal = None;
        self.playing = false;
        self.current_path = None;
    }
}

/// Feature-disabled build: the same API, but every command reports the
/// missing support — never a fake success (AGENTS.md §3).
#[cfg(not(feature = "playback"))]
#[derive(Default)]
pub struct Playback {
    pub device_error: Option<String>,
    pub current_path: Option<String>,
    pub playing: bool,
}

#[cfg(not(feature = "playback"))]
impl Playback {
    pub fn new() -> Self {
        Playback {
            device_error: Some("built without audio support (`playback` feature)".to_string()),
            current_path: None,
            playing: false,
        }
    }

    pub fn play(&mut self, path: &str, _gain: f32) -> Result<(), String> {
        Err(self
            .device_error
            .clone()
            .unwrap_or_else(|| format!("no audio device for {path}")))
    }

    /// No audio support in this build: return the reason instead of
    /// silently claiming that the startup sound played.
    pub fn play_jingle(&mut self) -> Result<(), String> {
        Err(self
            .device_error
            .clone()
            .unwrap_or_else(|| "built without audio support (`playback` feature)".to_string()))
    }

    pub fn update_jingle(&mut self) -> Result<(), String> {
        Ok(())
    }

    pub fn set_gain(&mut self, _gain: f32) {}
    pub fn pause(&mut self) {}
    pub fn resume(&mut self) {}
    pub fn finished(&self) -> bool {
        false
    }
    pub fn position_ms(&self) -> Option<u64> {
        None
    }
    pub fn try_seek(&self, _pos: std::time::Duration) -> bool {
        false
    }
    pub fn stop(&mut self) {}
}

/// Gain-filter math tests (ADR-018). No audio device involved: [`GainSource`]
/// is driven directly with a constant synthetic source, so the ramp contract
/// — exact interval, linear glide, exact landing, live retarget — is checked
/// sample by sample.
#[cfg(all(test, feature = "playback"))]
mod gain_tests {
    use super::*;

    /// Constant-value f32 source: every sample is `value` until exhausted.
    struct ConstSource {
        remaining: usize,
        value: f32,
    }

    impl Iterator for ConstSource {
        type Item = f32;
        fn next(&mut self) -> Option<f32> {
            if self.remaining == 0 {
                None
            } else {
                self.remaining -= 1;
                Some(self.value)
            }
        }
    }

    impl Source for ConstSource {
        fn current_frame_len(&self) -> Option<usize> {
            Some(self.remaining)
        }
        fn channels(&self) -> u16 {
            1
        }
        fn sample_rate(&self) -> u32 {
            44_100
        }
        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }

    fn run(src: &mut GainSource<ConstSource>, n: usize) -> Vec<f32> {
        (0..n).filter_map(|_| src.next()).collect()
    }

    #[test]
    fn unchanged_gain_is_applied_exactly() {
        // First track at unity (the default starting level): the pending
        // target equals the start gain → no glide, exact pass-through.
        let signal = GainSignal::new(1.0);
        let mut src = GainSource::new(
            ConstSource {
                remaining: 10,
                value: 0.25,
            },
            signal,
            1.0,
        );
        let out = run(&mut src, 10);
        assert_eq!(out.len(), 10);
        for s in out {
            assert_eq!(s, 0.25);
        }
    }

    #[test]
    fn track_change_glides_from_previous_gain_over_the_ramp() {
        // Previous level 1.0, new track's stored gain 0.5: the output glides
        // linearly from 1.0 to 0.5 over exactly RAMP_SAMPLES samples, lands
        // exactly on 0.5, then holds.
        let signal = GainSignal::new(0.5);
        let n = 2 * RAMP_SAMPLES + 100;
        let mut src = GainSource::new(
            ConstSource {
                remaining: n,
                value: 1.0,
            },
            signal,
            1.0,
        );
        let out = run(&mut src, n);
        let step = (0.5 - 1.0) / RAMP_SAMPLES as f32;
        for (i, s) in out.iter().enumerate().take(RAMP_SAMPLES) {
            let want = 1.0 + step * (i as f32 + 1.0);
            assert!((s - want).abs() < 1e-6, "sample {i}: {s} vs {want}");
        }
        // Exact landing (assignment, not interpolation), then held.
        assert_eq!(out[RAMP_SAMPLES], 0.5);
        assert!(out[RAMP_SAMPLES + 1..].iter().all(|&s| s == 0.5));
    }

    #[test]
    fn live_toggle_reramps_from_the_current_level() {
        // Play 1.0 → 0.5, pull partway through the glide, then toggle to
        // 2.0: the ramp restarts from the mid-glide level and lands exactly
        // on 2.0 after a fresh full interval.
        let signal = GainSignal::new(0.5);
        let mut src = GainSource::new(
            ConstSource {
                remaining: 5 * RAMP_SAMPLES,
                value: 1.0,
            },
            Arc::clone(&signal),
            1.0,
        );
        let partial = RAMP_SAMPLES / 4;
        let _ = run(&mut src, partial);
        signal.set(2.0);
        let out = run(&mut src, RAMP_SAMPLES + 10);
        // Level at the moment of the toggle (mid-glide, exact f32 math:
        // 1.0 - 0.5·(partial/RAMP) with partial = RAMP/4 → 0.875).
        let mid = 1.0 + (0.5 - 1.0) * (partial as f32 / RAMP_SAMPLES as f32);
        let step = (2.0 - mid) / RAMP_SAMPLES as f32;
        for (i, s) in out.iter().enumerate().take(RAMP_SAMPLES) {
            let want = mid + step * (i as f32 + 1.0);
            assert!((s - want).abs() < 1e-6, "sample {i}: {s} vs {want}");
        }
        assert_eq!(out[RAMP_SAMPLES], 2.0);
        assert!(out[RAMP_SAMPLES + 1..].iter().all(|&s| s == 2.0));
    }

    #[test]
    fn zero_gain_mutes_exactly() {
        // A stored gain of 0.0 (degenerate, but the mapping can produce it
        // only via the ceiling clamp on a silent-adjacent record): the
        // output is exact silence after the glide.
        let signal = GainSignal::new(0.0);
        let n = RAMP_SAMPLES + 10;
        let mut src = GainSource::new(
            ConstSource {
                remaining: n,
                value: 0.9,
            },
            signal,
            1.0,
        );
        let out = run(&mut src, n);
        assert!(out[..RAMP_SAMPLES].iter().all(|&s| s >= 0.0));
        assert!(out[RAMP_SAMPLES..].iter().all(|&s| s == 0.0));
    }
}

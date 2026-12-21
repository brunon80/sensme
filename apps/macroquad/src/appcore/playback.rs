//! Isolated local audio playback (Phase 9 Tier 2).
//!
//! The Moodwave engine has **no playback subsystem** (discovery §8): its decode
//! path is analysis-only (a bounded ≈45 s window) and is not an audio pipeline.
//! This module is a deliberately integrated local component — `rodio` (which
//! reuses symphonia for decode) over the platform output stream — kept fully
//! isolated from the render loop and the engine worker.
//!
//! Honesty contract: if no audio device is available (e.g. a headless CI or a
//! WSL session without an ALSA server), or the binary was built with the
//! `playback` feature disabled, `device_error` is set and playback commands
//! report that error instead of pretending audio started. The UI's play/pause
//! transport state is a legitimate UI state; it never claims a fake audio
//! success.

/// Owns the output stream + the current sink. Lives on the UI thread; audio
/// mixing runs on cpal's own thread, so it never blocks rendering.
#[cfg(feature = "playback")]
pub struct Playback {
    // The OutputStream must stay alive for audio to keep playing; it is held
    // here and dropped only on shutdown.
    _stream: Option<rodio::OutputStream>,
    handle: Option<rodio::OutputStreamHandle>,
    sink: Option<rodio::Sink>,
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
                device_error: None,
                current_path: None,
                playing: false,
            },
            Err(e) => Playback {
                _stream: None,
                handle: None,
                sink: None,
                device_error: Some(e.to_string()),
                current_path: None,
                playing: false,
            },
        }
    }

    /// Start (or restart) playback of `path`. Returns `Err` with the reason
    /// (no device, unreadable file, undecodable audio) — never a silent no-op.
    pub fn play(&mut self, path: &str) -> Result<(), String> {
        let handle = self.handle.as_ref().ok_or_else(|| {
            self.device_error
                .clone()
                .unwrap_or_else(|| "no audio device".to_string())
        })?;
        let file = std::fs::File::open(path).map_err(|e| format!("open {path}: {e}"))?;
        if let Some(old) = self.sink.take() {
            old.stop();
        }
        // rodio 0.20: `play_once` decodes the reader itself (symphonia).
        let sink = handle
            .play_once(std::io::BufReader::new(file))
            .map_err(|e| format!("play {path}: {e}"))?;
        self.sink = Some(sink);
        self.current_path = Some(path.to_string());
        self.playing = true;
        Ok(())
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

    pub fn stop(&mut self) {
        if let Some(s) = self.sink.take() {
            s.stop();
        }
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

    pub fn play(&mut self, path: &str) -> Result<(), String> {
        Err(self
            .device_error
            .clone()
            .unwrap_or_else(|| format!("no audio device for {path}")))
    }

    pub fn pause(&mut self) {}
    pub fn resume(&mut self) {}
    pub fn finished(&self) -> bool {
        false
    }
    pub fn stop(&mut self) {}
}

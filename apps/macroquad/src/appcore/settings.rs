//! App-level settings + favourites persistence (Phase 9 §9).
//!
//! These are *application* settings, deliberately kept OUT of the engine's
//! SQLite schema (which carries engine data only). They persist as a small
//! JSON file in the user-data directory so they survive restart. The four
//! menu toggles mirror the production `Settings` (Options.tsx); `music_dir`
//! and `favourites` are the standalone app's library bindings.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Menu-editable settings + library bindings, persisted as `settings.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedSettings {
    pub show_clock: bool,
    pub show_captions: bool,
    pub dynamic_normalizer: bool,
    pub all_day_channels: bool,
    /// Close-to-tray (View Settings): closing the window hides it instead of
    /// quitting — playback continues, and the tray icon's right-click menu
    /// ("Open Moodwave" / "Close Moodwave") brings the window back or quits
    /// the app for real. Desktop surfaces only (Windows tray / Linux SNI);
    /// on other platforms the toggle persists but stays inert.
    pub close_to_tray: bool,
    /// Absolute path of the user-selected music library (empty = unset).
    pub music_dir: String,
    /// Track ids flagged as favourites (Now-Playing `F`). App-level, not the
    /// engine DB.
    pub favourites: Vec<u64>,
    /// Per-entry saved pseudo-random play order (`Entry::key()` → ordered
    /// track ids). Generated ONCE per channel (`appcore::order`), then
    /// persisted: re-entering a channel replays the same order instead of
    /// re-shuffling. Deleted ids are pruned as the library changes; new ids
    /// are inserted at deterministic positions — the order itself never
    /// re-shuffles in place.
    pub channel_orders: HashMap<String, Vec<u64>>,
}

impl Default for PersistedSettings {
    fn default() -> Self {
        PersistedSettings {
            show_clock: true,
            show_captions: true,
            dynamic_normalizer: true,
            all_day_channels: false,
            close_to_tray: false,
            music_dir: String::new(),
            favourites: Vec::new(),
            channel_orders: HashMap::new(),
        }
    }
}

impl PersistedSettings {
    pub fn is_favourite(&self, id: u64) -> bool {
        self.favourites.contains(&id)
    }

    pub fn toggle_favourite(&mut self, id: u64) -> bool {
        if let Some(pos) = self.favourites.iter().position(|&x| x == id) {
            self.favourites.remove(pos);
            false
        } else {
            self.favourites.push(id);
            true
        }
    }

    pub fn clear_favourites(&mut self) {
        self.favourites.clear();
    }
}

/// Load settings from `dir/settings.json`; missing/corrupt file → defaults.
pub fn load(dir: &Path) -> PersistedSettings {
    let path = dir.join("settings.json");
    match fs::read_to_string(&path) {
        Ok(s) => serde_json::from_str(&s).unwrap_or_default(),
        Err(_) => PersistedSettings::default(),
    }
}

/// Write settings to `dir/settings.json`. Returns the io error to the caller so
/// it can be surfaced, never panics.
pub fn save(dir: &Path, s: &PersistedSettings) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let path = dir.join("settings.json");
    let json = serde_json::to_string_pretty(s)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    fs::write(path, json)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("mw-poc-settings-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn roundtrip_persists_all_fields() {
        let dir = scratch("rt");
        let mut orders = HashMap::new();
        orders.insert("energetic".to_string(), vec![3, 1, 2]);
        let s = PersistedSettings {
            show_clock: false,
            all_day_channels: true,
            close_to_tray: true,
            music_dir: "/music".into(),
            favourites: vec![3, 7],
            channel_orders: orders,
            ..Default::default()
        };
        save(&dir, &s).unwrap();
        let back = load(&dir);
        assert!(!back.show_clock);
        assert!(back.all_day_channels);
        assert!(back.close_to_tray);
        assert_eq!(back.music_dir, "/music");
        assert_eq!(back.favourites, vec![3, 7]);
        assert_eq!(
            back.channel_orders.get("energetic"),
            Some(&vec![3, 1, 2]),
            "saved channel orders survive the roundtrip"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_is_defaults() {
        let dir = scratch("missing");
        let s = load(&dir);
        assert!(s.show_clock && s.show_captions && s.dynamic_normalizer);
        assert!(!s.all_day_channels);
        assert!(
            !s.close_to_tray,
            "close-to-tray defaults to OFF (X quits, like the web shell)"
        );
        assert!(s.favourites.is_empty());
        assert!(s.channel_orders.is_empty());
    }

    /// A settings.json written BEFORE `channel_orders` existed (no key in
    /// the JSON) must still load — the field defaults to empty so the first
    /// channel visit generates its saved order.
    #[test]
    fn legacy_settings_json_without_channel_orders_loads() {
        let dir = scratch("legacy");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("settings.json"),
            r#"{"show_clock":false,"music_dir":"/m","favourites":[1]}"#,
        )
        .unwrap();
        let s = load(&dir);
        assert!(!s.show_clock);
        assert_eq!(s.music_dir, "/m");
        assert_eq!(s.favourites, vec![1]);
        assert!(s.channel_orders.is_empty());
        // The same legacy path covers settings written before `close_to_tray`
        // existed: the key is absent, the field defaults to OFF.
        assert!(!s.close_to_tray);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn favourites_toggle_and_clear() {
        let mut s = PersistedSettings::default();
        assert!(s.toggle_favourite(5));
        assert!(s.is_favourite(5));
        assert!(!s.toggle_favourite(5));
        assert!(!s.is_favourite(5));
        s.toggle_favourite(9);
        s.clear_favourites();
        assert!(s.favourites.is_empty());
    }
}

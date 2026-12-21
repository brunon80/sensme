//! Native OS folder picker — the desktop twin of the web shell's import
//! action.
//!
//! The web shell opens `showDirectoryPicker` when an import starts
//! (apps/web/src/engine/importer.ts `pickAudioFiles`); this module is the
//! native equivalent: `rfd`'s folder dialog, executed on a dedicated thread
//! so the render loop never waits on it, with the result delivered over a
//! channel the UI polls once per frame — the same worker/event pattern as
//! the engine (`engine.rs`).
//!
//! Why the thread hosts a tokio runtime: on Linux `rfd`'s portal backend is
//! built on zbus's tokio executor (ashpd's default), so the dialog future
//! needs a tokio reactor even when the portal is absent and the call fails
//! over to zenity — rfd's *sync* API panics outside a runtime (verified on
//! a portal-less WSLg host). A small dedicated runtime inside the picker
//! thread satisfies that and costs the UI nothing: the thread exists for
//! the dialog alone. Windows/macOS run their native dialogs (IFileDialog /
//! NSOpenPanel) behind the same API.
//!
//! Honesty contract: `rfd` collapses "user cancelled" and "no dialog
//! backend" into `None` (a failed portal + missing zenity is logged to
//! stderr by rfd itself). The UI treats `None` as "closed without a
//! selection"; it never fabricates a folder.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::thread;

/// Spawn the native folder dialog on its own thread. `initial` suggests a
/// starting folder (the previously imported library, when known and still
/// present). Returns the receiver the UI polls each frame; exactly one
/// value is sent (`Some(path)` = selected, `None` = cancelled), then the
/// sender drops and further polls report `Disconnected`.
pub fn spawn_pick_folder(initial: Option<&Path>) -> Receiver<Option<PathBuf>> {
    let (tx, rx) = mpsc::channel();
    // Own the starting folder before the thread boundary (the thread must
    // be `'static`); a stale/removed folder simply isn't suggested.
    let initial = initial.filter(|d| d.is_dir()).map(Path::to_path_buf);
    let _ = thread::Builder::new()
        .name("folder-picker".into())
        .spawn(move || {
            // The dialog future needs a tokio reactor (zbus) even when it
            // only fails over to zenity. If the runtime itself cannot be
            // built, report the honest `None` (no selection) — never a
            // fabricated folder.
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    eprintln!("import: dialog runtime unavailable: {e}");
                    let _ = tx.send(None);
                    return;
                }
            };
            let mut dlg = rfd::AsyncFileDialog::new().set_title("Import Music");
            if let Some(dir) = initial {
                dlg = dlg.set_directory(dir);
            }
            // Blocking here is safe: this thread exists only for the dialog,
            // and the UI keeps rendering while it is up.
            let result = rt
                .block_on(dlg.pick_folder())
                .map(|handle| handle.path().to_path_buf());
            let _ = tx.send(result);
        });
    // If the spawn itself failed, the sender never fires: the receiver
    // reports `Disconnected` and the UI surfaces that honestly.
    rx
}

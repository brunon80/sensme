# SensMe Integration — Cross-Platform Architecture (Phase 15)

Design only. The application's platform strategy (web first, Tauri desktop and
React Native mobile in Phase 5) is taken as given; this doc maps the frozen
engine integration onto it.

---

## 1. Platform targets and current state

| Platform | Status today | Planned |
|---|---|---|
| Web (Chromium, Firefox; PWA installable) | **shipping** — WASM worker + IndexedDB + PWA | primary |
| Web (Safari/iOS) | not gated; known risk areas below | Phase 5 hardening |
| Desktop (Windows/Linux/macOS) | none implemented | Tauri shell reusing the React UI (Phase 5) |
| Mobile (Android/iOS) | landscape-locked web app today | React Native + UniFFI (Phase 5) |

## 2. Shared core, platform adapters

The integration keeps **one Rust core** (AGENTS.md §2):

```
sensme-orig (frozen, vendored) ─┐
moodwave-psp-orig (adapter)     ├─ identical engine + PCM contract everywhere
moodwave-audio (symphonia PCM) ─┘
        │
   ┌────┴──────┬───────────────┬──────────────┐
wasm-bindgen  Tauri commands  UniFFI         CLI
(web)         (desktop)       (RN mobile)    (dev/CI)
```

Adapters are needed **only** where platform constraints are real:

| Concern | Web | Tauri desktop | RN mobile |
|---|---|---|---|
| File access | FSA API / `<input webkitdirectory>`; bytes copied to worker | native folder dialog + FS read (Tauri command) | SAF (Android), security-scoped URLs (iOS) |
| Decode | symphonia in WASM | same crate, native compile | same crate via UniFFI |
| Engine | WASM (wrapper crate) | **native crate — no WASM** | native crate via UniFFI |
| Persistence | IndexedDB | SQLite (`moodwave-core`) | SQLite via UniFFI |
| Playback | HTMLAudioElement + Blob | rodio/cpal (planned) | ExoPlayer/AVPlayer (planned) |
| Concurrency | Web Worker (module) | Tauri background task | background analysis queue (planned) |
| WASM support | universal in target browsers | n/a | n/a |

Because the adapter crate is pure Rust with no wasm dependencies, desktop and
mobile consume the identical engine natively — the WASM boundary is a web-only
transport, not an architectural layer. This prevents the common failure of a
"web-only" engine design leaking into native shells.

## 3. Platform-specific constraints for the frozen engine

### Web
- WASM: `wasm32-unknown-unknown` verified (frozen repo, rc 0). Wrapper crate
  emits `cdylib` via wasm-pack — standard, no threads/atomics required
  (engine has none).
- Memory: whole-track PCM buffering (§5 DECODING doc) inside one worker;
  browser per-tab WASM memory limits (≈2–4 GB on 64-bit browsers) are far
  above the ≈50–115 MB peak estimate — acceptable; long-track cap policy still
  recommended.
- Safari: WASM + module workers supported in current Safari; `showDirectoryPicker`
  unsupported → existing `webkitdirectory` fallback covers it. Not gated by
  the app's Playwright scripts today (Chromium/Firefox only) — flagged.
- SharedArrayBuffer: **not required and not used** (no threads; single worker
  owns the Session). Avoids the cross-origin-isolation deployment burden.

### Tauri desktop (Phase 5)
- No WASM; direct crate dependency. File permissions = user permissions.
- rusqlite bundled (C) already accepted outside the analysis path (AGENTS.md).
- Background analysis: OS threads; `Session` is per-track owned data, no
  shared mutable state (API contract §9) → trivially parallel-safe per track.

### RN mobile (Phase 5)
- UniFFI bindings over the adapter (pattern already spiked in `spike/rn-spike`).
- Background processing constraints (Doze/iOS background limits) → resumable
  queue at **track granularity** (PIPELINE §8) fits naturally.
- Memory ceilings are lower (per-app limits on iOS): the analysis-window
  policy (PIPELINE §9) and a max-track-duration cap matter most here.

## 4. Distribution notes

- Web: existing GitHub Pages + PWA pipeline; the new wrapper crate joins the
  `pnpm wasm` build; no new runtime requirements (no COOP/COEP, no
  cross-origin isolation).
- Desktop installers (Phase 5): engine statically linked; no extra assets —
  tables are compiled into the binary (const arrays).
- Mobile: engine inside the UniFFI cdylib/staticlib; no assets.
- Licensing: frozen crate is original reconstruction code (project's own
  legal posture per README); symphonia MPL-3.0 already shipped; no new
  dependencies introduced by the engine itself (libm declared-but-unused can
  be left as-is in the vendored copy — changing it would violate the freeze).

## 5. Explicit non-assumptions

- Browser parity is not assumed: codec availability differences are already
  neutralized by decoding in Rust for analysis; playback codec gaps remain a
  playback-only concern.
- Host decoder PCM ≠ PSP hardware decoder PCM on **every** platform equally —
  the provenance caveat is platform-independent and must appear in any
  "PSP-faithful" claim (COMPATIBILITY §5).

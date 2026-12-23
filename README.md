# Memory Log

**English** · [Русский](README.ru.md)

Local activity tracker and desktop utilities for Windows. Data stays on your PC by default; optional Google Drive sync is available for your own devices.

## Features

- **Day summary & timeline**: active time, categories (work, communication, social media, games…), breaks, app switches, daily goals, and a week overview. Counting pauses when idle (default 5 min, configurable), on Windows lock, or when paused manually.
- **History & search**: grouped window visits, editable category rules, sanitized browser URLs with clickable links, full-text search across days, and a calendar heatmap.
- **Bookmarks ("Remember this")**: save the current moment with an optional note.
- **Week comparison**: time by category and app, goal progress, and a weekday working-hours filter.
- **Clipboard history**: deduplicated text and images (`PrintScreen`, `Win+Shift+S`, copied images) with source app. Browse anywhere with **Ctrl+Alt+↑ / ↓**; press `Ctrl+V` to paste. Password managers and password-like text are skipped.
- **Floating archiver widget (`Ctrl+Alt+Space`)**: drag-and-drop queue, file picker, ZIP and Ultra (`.tar.zst` with lossless JPEG XL for PNG/JPEG) creation, extraction of ZIP / 7z / RAR / `.tar` / `.tar.gz` / `.gz` / `.tar.zst`, optional delete-after-archive, cancellation, free-space check, and Explorer lock watching.
- **Desktop pet**: optional animated cat with multi-monitor walking, gravity, drag-and-drop, skins, scale, window perching, break reminders, and fullscreen auto-hide.
- **Layout & spelling autocorrection**: fixes obvious layout mistakes (`ghbdtn` → `привет`) and typos locally after a short pause, or manually with **Ctrl+Alt+R**. Uses offline embedded models (`ru_model.mlm`, `ru_morph.zst`, `ru_pairs.json`, `ru_context.json`/`.zst`) in Edit, RichEdit, and compatible UI Automation fields. Password fields and excluded apps are skipped.
- **Privacy & settings**: per-feature toggles, excluded apps, retention limit, date-range deletion, light/dark/system themes, CSV day export, "forget the last 10 minutes", and Windows autostart.
- **Tray & updates**: closing the window keeps recording in a single lightweight process. Release builds support signed in-app updates via `updater`.
- **Languages**: English and Russian, auto-detected and switchable in the app. Add a language with one file — see [ui/i18n/README.md](ui/i18n/README.md).

## Shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+Alt+↑` / `Ctrl+Alt+↓` | Browse clipboard history popup |
| `Ctrl+Alt+Space` | Show / hide floating archiver widget |
| `Ctrl+Alt+R` | Fix layout / spelling for selection or last word |

## Download

Download the latest Windows x64 installer (`MemoryLog_X.Y.Z_x64-setup.exe`) from the [Releases](../../releases) page. If Windows shows a SmartScreen warning (unsigned installer), choose **More info → Run anyway**. WebView2 runtime is required (built into Windows 11 and most Windows 10 systems).

## Privacy

- Local SQLite database in `%APPDATA%\app.memorylog.desktop`.
- Banks, password managers, and private/incognito windows are filtered before storage.
- Always-visible tray icon and one-click pause; no hidden mode.
- Records window titles (not window contents) and does not log keystrokes.
- Spelling models run offline and do not train on user input.

Details: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) (Russian).

## Google Drive sync

Sync is **off by default**. Linked PCs under the same Google account share window history, bookmarks, and category rules. **Clipboard sync is off by default** and can be enabled separately in settings. Data is transferred over HTTPS without extra app-level encryption.

To build with Google sign-in and signed updates, set `MEMORY_LOG_GOOGLE_CLIENT_SECRET` (and optionally `MEMORY_LOG_GOOGLE_CLIENT_ID` for your own Google Cloud Desktop OAuth client):

```powershell
cargo build --release --manifest-path app/Cargo.toml --features google-sync-release
```

Full release and OAuth setup: [docs/PUBLISHING.ru.md](docs/PUBLISHING.ru.md) (Russian).

## Build from source (Windows)

Prerequisites: [Rust](https://rustup.rs) (stable), Visual Studio Build Tools (C++ desktop workload), WebView2.

```powershell
cargo test --workspace
cargo build --release --manifest-path app/Cargo.toml --features tauri/custom-protocol
```

- Installer / dev mode (with `tauri-cli`): `cd app; cargo tauri dev` or `cargo tauri build`.
- Optional JPEG XL tools for Ultra (`.tar.zst`) compression: run `./tools/prepare-jpeg-xl.ps1` and keep the generated `codecs/` folder next to `memory-log.exe`.
- Optional legacy INT8 RuBERT context model: add `--features rubert`.
- **Versioning**: change `version` only in root `Cargo.toml` (`[workspace.package]`). Tauri reads it from there, and CI syncs `Cargo.lock` automatically.

### Spelling model tools

- `./tools/train_typing.ps1` — calibration and hidden Windows Edit test.
- `python tools/train_pairs.py --compare` — offline evaluation on pinned SAGE / Spell Correction RU benchmarks (Python 3.10+, NumPy).
- `uv run tools/build_morph_index.py` — rebuild OpenCorpora morphology index (`ru_morph.zst`).

## Project layout

```text
app/                 Tauri shell: window, tray, hotkeys, widget, pet, updater, commands
app/keyboard-model/  embedded Russian spelling, morphology, reranker, and context models
ui/                  plain HTML/CSS/JS interface, widget, pet, and i18n JSON files
crates/ml-core       pure logic: sessions, summary, categories, privacy, URL sanitizing
crates/ml-storage    SQLite database, migrations, compaction, and sync layer
crates/ml-collector  Windows collectors: active window, URLs, clipboard, power, system load
crates/ml-neural     optional pure-Rust INT8 RuBERT inference
config/              default category rules
docs/                architecture, publishing guide, privacy/terms pages
tools/               offline model scripts and JPEG XL helper
```

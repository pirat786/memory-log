# Memory Log

**English** · [Русский](README.ru.md)

A local "memory of your computer" for Windows: it quietly records what you worked on during the day
and shows a clear summary. Data stays on your PC by default. You can opt in to Google Drive sync
for your personal devices.

## Features

- **Day summary**: active time, what you spent it on (work, communication, social media, games…),
  main activities, rhythm of the day (breaks, program switches), daily goals, a week overview.
- **Day timeline**: click a color-coded activity segment to see its windows, or a marker to jump to a bookmark.
  Activity counting stops after 5 minutes of idle time by default, on Windows lock, or on recording pause.
  Change the idle threshold in Settings.
- **History**: repeated visits to a window expand into a list. Change a visit's category or save a rule
  for its title or app. Browser visits capture the active page URL (with sensitive query parameters
  stripped) and link directly to it. Search results jump to the matching session, and the date opens
  a calendar that marks days with records.
- **Clipboard history**: text and images (`PrintScreen`, `Win+Shift+S`, copied images) you copied,
  with the program they came from. Identical entries are stored once.
  Browse it with **Ctrl+Alt+↑ / ↓** from anywhere: a small popup appears at the bottom right and the
  selected item is put into the clipboard, so you just press Ctrl+V. Copies from password managers and
  password-like text are never recorded; any entry can be deleted, or the whole history cleared.
- **Floating widget (Ctrl+Alt+Space)**: quick side-edge archiver supporting drag-and-drop queue,
  file picker, creation of ZIP and Ultra (`.tar.zst`) archives, extraction of ZIP, 7z, RAR, `.tar`,
  `.tar.gz`, `.gz`, and `.tar.zst`, optional delete-after-archive, cancellation, free-space check,
  and Explorer lock watching.
- **Desktop pet**: optional animated cat sprite with gravity physics, drag-and-drop, petting,
  toys, and context reactions.
- **"Remember this"**: bookmark the current moment with an optional note.
- **Week comparison**: time by category and app, goal progress, and a weekday working-hours filter.
- **Recording settings**: turn off clipboard capture, exclude apps, set a retention limit,
  and delete records for a date range. Light, dark, and Windows themes are available.
- **Tray app & updates**: closing the window keeps recording; with the window closed only one small
  process runs. Release builds with the `updater` feature support signed in-app updates.
- **Languages**: English and Russian, chosen automatically from Windows and switchable in the app.
  Adding a language takes one file, see [ui/i18n/README.md](ui/i18n/README.md).
- Export a day to CSV, "forget the last 10 minutes", start with Windows.

## Layout and spelling

Use the single auto-correction toggle in General settings. Changes apply immediately.
After a short typing pause, obvious layout errors and typos are corrected locally.
Ctrl+Alt+R acts on a selection or the last word. Requires Edit, RichEdit or a compatible
Windows UI Automation text field. Password fields and excluded apps are skipped.

Spelling correction combines a unified Russian model (`app/keyboard-model/ru_model.mlm`, built
from [wordfreq](https://github.com/rspeer/wordfreq) and [OpenCorpora](https://opencorpora.org/)),
an OpenCorpora morphology index (`ru_morph.zst`), a 36-feature reranker (`ru_pairs.json`), and a
compact contextual model (`ru_context.json` and `ru_context.zst`) using neighboring words and
endings. The previous INT8 RuBERT model is optional via `--features rubert`. A separate list
protects English words from accidental layout conversion. Windows language packs provide additional
suggestions. After a pause, the app checks a sentence-bounded window of up to 256 characters.
The selected models run offline in the executable. The app does not train on user input.

### Testing Russian autocorrection

Run `./tools/train_typing.ps1` in PowerShell to run synthetic error calibration and isolated
Windows Edit input tests. Failed checks restore the previous model. Rebuild the desktop app to
embed updated weights.

To evaluate contextual reranking offline (requires Python 3.10+, NumPy, and fetched Cargo deps):

```powershell
python tools/train_pairs.py --compare
```

The script downloads pinned versions of
[SAGE](https://huggingface.co/datasets/ai-forever/spellcheck_benchmark) and
[Spell Correction RU](https://huggingface.co/datasets/melsmm/spell-correction-ru), verifies
SHA-256 checksums, and compares dictionary decisions with the reranker and compact context model
across MultidomainGold, RUSpellRU, GitHubTypoCorpusRu, and held-out Russian GEC
documents. Results are saved to `tools/checkpoints/spell-pairs/comparison.json`. Running without
`--compare` trains a candidate model without modifying embedded weights.

With the local `tools/checkpoints/ru_modern_corpus.txt` and training environment,
`python tools/train_compact_context.py --export 1.0` rebuilds both context files.
Run `python tools/bench_typing_context.py` for the extended benchmark.
Append `--rubert` to measure the previous model on the same inputs.

To rebuild the OpenCorpora morphology index:

```powershell
uv run tools/build_morph_index.py
```

## Download

Get `memory-log.exe` from the [Releases](../../releases) page and run it. Windows may show a SmartScreen
warning because the file is not code-signed: choose "More info → Run anyway". It needs the WebView2 runtime
(already present on Windows 11 and most Windows 10 installations).

## Privacy

- The database is a local SQLite file in `%APPDATA%\app.memorylog.desktop`.
- Windows of banks, password managers and private/incognito browsing are hidden before they reach the database.
- A visible tray icon and a one-click pause. There is no hidden mode.
- Window titles are recorded, not the content of windows. Keystrokes are not recorded.

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for how it works (in Russian).

## Google Drive sync

Sync is off by default. PCs linked to the same account can read each other's synced window history,
bookmarks, and category rules. Clipboard history stays on the source PC. Files
are transferred over HTTPS without additional file encryption by Memory Log.

On each PC, click **Connect Google** and sign in to the same Google account. The device name
is prefilled. Uploading history recorded before connection is optional.

### Build with Google sign-in

See the [release setup guide (Russian)](docs/PUBLISHING.ru.md) for GitHub Releases, signed in-app updates, and Google OAuth publishing.

The maintainer enables the Google Drive API and creates a **Desktop app** OAuth client with
the `drive.appdata` scope in the app's Google Cloud project. For distribution to other people,
configure an **External** audience and publish the OAuth app. External apps in Testing mode
receive seven-day refresh tokens.

Set `MEMORY_LOG_GOOGLE_CLIENT_SECRET` in the build environment to the `installed.client_secret`
value from the matching Desktop app OAuth configuration. Keep the downloaded JSON out of Git.
The following command embeds Memory Log's Desktop OAuth credentials:

```powershell
cargo build --release --manifest-path app/Cargo.toml --features google-sync-release
```

For a custom Google Cloud project, override `MEMORY_LOG_GOOGLE_CLIENT_ID` in the build environment.
The ordinary local build works without OAuth configuration.

History removed on its source PC disappears on the other devices after synchronization.
Disconnecting one PC preserves the files on Drive.

## Build from source (Windows)

1. [Rust](https://rustup.rs) (stable)
2. Visual Studio Build Tools with the "Desktop development with C++" workload
3. WebView2 (built into Windows 11)

```bash
cargo test --workspace                                   # logic and database tests
cargo build --release --manifest-path app/Cargo.toml --features tauri/custom-protocol
                                                         # target/release/memory-log.exe
```

For an installer or dev mode install the Tauri CLI (`cargo install tauri-cli --version "^2"`), then use
`cd app && cargo tauri dev` or `cd app && cargo tauri build`. Icons: `cd app && cargo tauri icon path/to/image.png`.

The widget's Ultra (`.tar.zst`) compression level transparently encodes PNG and JPEG files with lossless JPEG XL when it saves space, and restores the original PNG/JPEG files on extraction. Windows release installers include the JPEG XL tools. For a local release build, run `./tools/prepare-jpeg-xl.ps1` from the repository root and keep the resulting `codecs` folder beside `memory-log.exe`.

## Project layout

```
app/                 Tauri shell: window, tray, hotkeys, widget, pet, commands
app/keyboard-model/  embedded Russian spelling, morphology, reranker, and neural weights
ui/                  interface (plain HTML/CSS/JS), widget, pet, and translations in ui/i18n/
crates/ml-core       pure logic: sessions, summary, categories, privacy, URL sanitizing
crates/ml-storage    SQLite, migrations, and sync layer
crates/ml-collector  Windows data sources: active window, URLs, clipboard, system load
crates/ml-neural     optional pure-Rust INT8 RuBERT inference
config/              category rules
docs/                architecture, publishing guide, privacy/terms pages
tools/               offline model training, export, benchmarks, and JPEG XL helper scripts
```

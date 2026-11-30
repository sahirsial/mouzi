# Mouzi on Intel Mac + Ollama AI renaming

Branch: `intel-macos-ollama` on `sahirsial/mouzi` (fork of `hsr88/mouzi` v0.2.1).
Status: **code written via the GitHub API only — no macOS build has been run yet.**
The build must be run on an Intel Mac; see [Build on an Intel Mac](#build-on-an-intel-mac).

## Why this branch exists

Upstream Mouzi is Windows/Linux only, and its macOS port has no date. Jamshaid's
Mac is an **Intel MacBook Pro 16,1 (2019), macOS 26.7.3, 32 GB RAM** — Apple
Silicon-only builds (Neatly, Moniker, the unofficial Mouzi test build) will not
run on it, and Homebrew 7 refuses new installs on Intel Macs.

Inspection of the v0.2.1 code showed the port is mostly already there: the only
Windows-only dependency (`tauri-winrt-notification`) is gated
`cfg(target_os = "windows")`, `tauri.conf.json` already lists `icon.icns` and a
macOS `Info.plist`, `tray.rs` already has a macOS template tray icon, `lib.rs`
already sets `ActivationPolicy::Accessory` on macOS and autostart via
`MacosLauncher::LaunchAgent`, the watcher uses the cross-platform `notify`
crate, and `db.rs` already handles macOS `.dmg`/`.pkg` installers and ignores
dotfiles (including `.DS_Store`). This branch therefore adds the missing pieces
rather than rewriting anything: an Intel build target note, the Ollama AI
renaming Jamshaid asked for (Neatly-style, content-based renaming), and a fix
for the updater endpoint.

## Ollama AI renaming — design

Neatly-style renaming, but local and free: Mouzi asks the user's own Ollama
(`http://localhost:11434`, localhost only) for a name based on the file's
content, instead of Mouzi's pattern templates.

- **Modes** (`AiSettings.mode`, default `prompt`):
  - `prompt` — the AI name is only *suggested* in the Review Queue preview.
    The user approves it (check + Apply) or leaves the file alone. Nothing
    moves without approval.
  - `auto` — rename immediately in **silent** folders only, and only when
    Ollama returns a confident, safe name. Every rename is logged to History
    and can be undone.
  - `off` — AI renaming disabled; Mouzi behaves exactly as before.
- **Folder mapping:** silent folders use the global mode; manual / suggest
  folders are always Prompt (junk-named files are held for the Review Queue
  instead of being auto-organized); paused folders are never AI-renamed.
- **Only junk names are ever renamed:** `IMG_…`, `DSC_…`, `Screenshot …`,
  `scan_…`, `document (3)`, `download (1)`, `untitled`, long hex / numeric
  stems (e.g. `2304.02643v1`). Word-boundary checks keep real names safe:
  `Documentary - Birds.mp4` and `Download Manager Guide.pdf` are **not**
  treated as junk. Names the user chose are never touched.
- **Models** (configurable; defaults are the ones installed on Jamshaid's Mac):
  - Vision (images, screenshots, OCR): `qwen3-vl:8b`, fallback `moondream:latest`
  - Text (PDFs, text files): `qwen2.5:3b` (fallback is the same model — the
    vision model is only used for images)
  - `qwen3-vl:8b` was chosen over `qwen2.5vl:7b` because it is one model for
    text and vision and beats it on OCR/screenshots (MathVista 85.8 vs 68.2).
    A 32B model would fit in 32 GB RAM but would be painfully slow on Intel
    CPU. Ollama on an Intel Mac runs on CPU; the 8 GB AMD graphics do not
    speed it up.
- **Fallbacks:** on any failure — Ollama down, timeout (default 60 s,
  configurable 5–300 s), empty answer, the model replying `UNKNOWN`, or a
  name that fails sanitisation — the caller falls back to Mouzi's normal
  rules and does **not** rename.
- **Sanitisation** (`sanitize_ai_name`): strips `/ \ : * ? " < > |`, control
  characters, trailing dots/spaces, surrounding quotes and a repeated
  extension; rejects empty names, names over 100 chars (200 with extension),
  Windows reserved names (`CON`, `PRN`, …), and `UNKNOWN`. The extension is
  always preserved. Collisions use Mouzi's existing ` (1)`, ` (2)` suffix.
- **Content extraction (v1, no new crates):** images are sent base64 to the
  vision model (2 MB cap); text files contribute their first 2000 chars;
  PDFs contribute `/Title` metadata plus a printable-string scan of the first
  128 KiB (best effort — see [Limitations](#limitations)); anything else is
  named from filename/metadata only.
- **Preview cap:** at most 10 AI suggestions per preview — Ollama on an
  Intel CPU is slow, and the rest fall back to the normal rules in that
  preview.
- **No new Rust dependencies:** Ollama is called by shelling out to `curl`
  (shipped with macOS), so `Cargo.lock` does not need regenerating. Images
  are base64-encoded by a small in-code encoder. The payload goes through a
  temp file (deleted afterwards), not argv.
- **Settings storage:** `AiSettings` lives in its own `ai_settings` table
  (created on first read), so `AppSettings` and its explicit-column SQL in
  `db.rs` are untouched.

## Files changed on this branch

| File | Change |
| --- | --- |
| `src-tauri/src/ai.rs` (new) | Ollama client, `AiSettings` + `ai_settings` table, junk-name detection, sanitisation, PDF/text/image extraction, `ai_status`, Tauri commands `get_ai_settings_cmd` / `update_ai_settings_cmd` / `ai_status_cmd` / `ai_suggest_cmd`, unit tests for junk names + sanitisation. |
| `src-tauri/src/lib.rs` | `pub mod ai;`, `use ai::*;`, register the four AI commands. |
| `src-tauri/src/operations.rs` | `PreviewEntry` gains `ai_suggested_name` / `ai_model`; new `ai_destination_for()` (same folder as the rule, AI name) and `execute_rule_with_ai_name()` (Auto path); `preview()` computes up to 10 AI suggestions and shows the AI destination in the Review Queue; `apply()` is unchanged — the destination already carries the AI name. |
| `src-tauri/src/rules.rs` | `process_file_in_run()`: after rule matching, before moving — Auto mode + silent folder → AI rename; Prompt mode or manual/suggest/paused folder → return `Ok(None)` so the file is held for the Review Queue; any AI failure → normal rule. New `is_silent_folder()` helper. |
| `src-tauri/Cargo.toml` | Description now says Windows, Linux and macOS (Intel). No dependency changes. |
| `src-tauri/tauri.conf.json` | Updater endpoint now points at **this fork** (`sahirsial/mouzi`) instead of upstream. See warning below. |
| `src/components/AiSettings.tsx` (new) | Mode (Prompt/Auto/Off), Ollama URL, vision/text models, timeout, Save, Ollama status check. Mounted in the Review Queue. |
| `src/store/useAppStore.ts` | `AiSettings` / `AiStatus` types, `defaultAiSettings`, `aiSettings` state, `loadAiSettings` / `saveAiSettings` / `getAiStatus`. |
| `src/components/ReviewQueue.tsx` | `Entry` gains the AI fields, each entry shows its AI suggestion + model, mounts `<AiSettings />`. |
| `docs/INTEL-MAC-OLLAMA.md` (this file) | Design, build, test, limitations. |

## Updater warning — read before releasing

`tauri.conf.json` now points the updater at
`https://github.com/sahirsial/mouzi/releases/latest/download/latest.json`.
**Keep auto-update OFF on Intel fork builds until an Intel macOS release
actually exists there.** If the fork has no releases yet, the updater will
fail to find `latest.json` (harmless, but noisy); worse, if upstream ever
publishes under the old URL it must never be re-pointed at upstream, or an
Intel build would try to install a Windows/Linux artifact. The app setting
`auto_update_enabled` should stay off for fork builds. Upstream PRs should
not include the fork URL change — it is fork-only.

## Build on an Intel Mac

Prerequisites on the Mac (do **not** use Homebrew — Homebrew 7 refuses Intel):

```bash
xcode-select --install
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
rustup target add x86_64-apple-darwin
rustc --version; node --version   # Node 22+
ollama list   # expect qwen3-vl:8b, qwen2.5:3b, moondream:latest
ollama serve  # if Ollama is not already running
```

Build and run this branch:

```bash
git clone https://github.com/sahirsial/mouzi.git
cd mouzi
git checkout intel-macos-ollama
npm install
npm run tauri dev
# production Intel build:
npm run tauri build -- --target x86_64-apple-darwin
# output in src-tauri/target/x86_64-apple-darwin/release/bundle/
```

Also useful before the first real run:

```bash
cargo test -p mouzi_lib ai   # unit tests for junk names + sanitisation
```

## Test plan (on the Mac, in a copy of Downloads first — not the real one)

1. `npm run tauri dev`, add a **copy** of Downloads as a watched folder
   (manual mode first).
2. Drop in a test PDF named `document (3).pdf`, a screenshot named
   `Screenshot 2026-11-30 at 10.00.00.png`, and a photo named `IMG_4821.jpg`.
3. Open the Review Queue: each entry should show an `AI: <suggested name>
   (<model>)` line and the destination should use the AI name.
4. Approve one (check + Apply), leave one unchecked — the unchecked file
   must not move. Check History → Undo restores the approved file.
5. In AI settings, switch to Auto, set the folder to silent, drop another
   junk-named file — it should rename immediately and appear in History.
6. Stop Ollama (`ollama serve` off) and repeat: files must fall back to the
   normal rules with no crash and no rename to a junk name.
7. Switch AI mode to Off: behaviour must be identical to upstream v0.2.1.

## Limitations (v1, untested — no macOS build has been run)

- **No build has been run.** The Rust and TypeScript in this branch have not
  been compiled anywhere. Expect the first `npm run tauri dev` / `cargo
  check` on the Mac to surface small issues (e.g. an import or a type
  mismatch); fix them on the Mac and push the fixes to this branch.
- PDF text extraction is best-effort string scanning, not a real PDF parser
  — scanned-image PDFs and PDFs with subsetted/encoded fonts will give poor
  or empty excerpts, and the model will then answer from the filename or say
  UNKNOWN. A real PDF crate (`lopdf` / `pdf-extract`) is the follow-up if
  this proves too weak.
- Images over 2 MB are not sent to Ollama (no downscaling in v1) — large
  photos fall back to the normal rules.
- Ollama on Intel CPU is slow: expect several seconds per suggestion; the
  10-per-preview cap and the 60 s timeout are the guards.
- The Review Queue supports Approve (check + Apply) and Keep original
  (uncheck). Editing the suggested name inline before applying is **not**
  in v1 — `apply()` uses the cached plan destination. That needs a backend
  command to update a planned entry's destination.
- The AI settings panel uses plain English labels, not the app's i18n keys
  — translating it is a follow-up.
- Rename-only rules keep their template; AI does not override templates.
- `curl` is used to talk to Ollama; if a future macOS removes it, swap
  `ollama_chat` / `ai_status` to a tiny HTTP client crate.

## Upstream PR notes (for later, not done here)

- Do **not** open a PR to `hsr88/mouzi` from this branch as-is: it contains
  fork-only changes (updater endpoint → fork, Intel-specific docs).
- A clean upstream PR would be: `src-tauri/src/ai.rs` + the `operations.rs` /
  `rules.rs` wiring + frontend, with the updater change left out and the
  macOS notes generalised. The AI feature itself is platform-independent
  (curl exists on Linux too; Windows would need `curl.exe`, which ships with
  Windows 10+).
- Upstream issue #46 (macOS test build, help wanted) is the natural place to
  mention an Intel build once one is verified on real hardware.

# Sagar — EPUB Translation Studio
An offline-first desktop app for manually translating DRM-free EPUB books,
side by side, without losing the original formatting. Read the original
chapter on the left, write the translation on the right, review chapters, and export a separate translated EPUB.

![](./icon.png)

Built with Tauri 2, React, TypeScript and Rust; SQLite stores project data
locally. No account is required. Optional sharing runs only when you explicitly
start the content server.

## Content server

From the library, open **Settings → Content server**. Set a port (8080 by default,
0 for an available port), optionally enter both a username and password, then
click **Start server**. Sagar shows local-network addresses for a client to use;
click **Stop server** to stop sharing or change settings. Closing Settings keeps
the server running; quitting Sagar stops it. Credentials are not saved.

The server shares original EPUBs, book covers, and saved chapter translations.
Empty credentials allow access without a login; use a trusted local network.
See the [REST API guide](docs/reset.md) for requests, responses and sync rules.
The Sagarwar client will be implemented separately.

## Development (Bun + Rust)

```bash
git submodule update --init --depth 1   # on-device translation engine
bun install
bun tauri dev        # run the desktop app in development mode
bun run check        # Biome lint + TypeScript + frontend build
cd src-tauri
cargo fmt --check && cargo test
cargo clippy --all-targets -- -D warnings
```

Requires the **Tauri** **2** **prerequisites** for your OS (see
[https://v2.tauri.app/start/prerequisites/](https://v2.tauri.app/start/prerequisites/) ).
Building also needs **CMake** 3.14+ and a C/C++17 compiler: the on-device
translation engine ([voxnexus-mt.cpp](https://github.com/VoxNexusAI/voxnexus-mt.cpp),
MIT, in `src-tauri/vendor`) is compiled into the app. Build without it with
`cargo build --no-default-features` (the on-device model then reports that the
engine is not included).

## Release (version tags)

The version lives in 4 files that must always agree: `package.json`,
`src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml`, and
`src-tauri/Cargo.lock` (the `sagar` entry). Never edit them by hand —
one command bumps all four, commits, and tags:

```bash
bun run release:tag -- 0.1.4 -m "version 0.1.4"  # bumps all 4 files, commits, tags v0.1.4
git push origin <branch> v0.1.4                   # pre-push re-validates before it leaves
```

Pushing a `v*` tag triggers the release workflow, which builds for
macOS (separate Apple Silicon `aarch64` and Intel `x64` downloads), Windows,
and Linux. Helpers:

```bash
bun run version:check          # verify the 4 files agree
bun run version:set -- 0.1.4   # bump files without committing/tagging
bun run hooks:install          # reinstall the pre-push guard (auto-runs on bun install)
```

There is no git hook for tag creation, so the `pre-push` hook validates
the tagged commit itself and blocks mismatched tags before they reach CI.

## How it works

1. **No EPUB?** Choose Library → New book → **To Translate Book**, add your own
   chapters, and paste or import (.txt, .html) the original text of each one on
   the left. Translation, AI, export and SagarNet then work as for an import.
1. **Import** — open a DRM-free, reflowable EPUB 3 file. The app validates the
archive safely, reads metadata/manifest/spine/navigation, copies an
immutable snapshot into app-owned storage, and detects translatable blocks
(headings, paragraphs, list items, captions).
1. **Translate** — chapters are listed in reading order. Each chapter shows
the original (read-only) next to an editable translation. Chapter documents autosave
with revision protection; you can mark chapters **reviewed** or choose
**keep** **original**. Text structures the editor cannot translate safely
(tables, preformatted text, MathML…) are preserved unchanged and listed as
import notes.
1. **Export** — a review dialog shows exactly what is translated. A
completed export requires every chapter reviewed or intentionally
kept original; a draft export keeps untranslated chapters in the original
language after explicit acknowledgement. The exported book is a new file:
translated fragments are spliced into a copy of the original XHTML, so
images, links, footnotes and structure are preserved, and the output is
re-validated before the app reports success.

## Where your data lives

- Database and immutable book snapshots: `~/Library/Application Support/app.myanmars.sagar`
(macOS; equivalent app-data directories on Windows/Linux).
- Delete that folder to reset the library (this also deletes translations).
- The original EPUB file you open is never modified.
- Presentation preferences (theme, text size, pane widths) live in the
WebView's local storage, separate from translations.

## Translate using AI

The AI dialog supports two workflows:

- **Whole**** ****chapter** keeps the original Generate/Retry workflow for short chapters.
- **Selected**** ****paragraphs** lets you choose passages, whole tables, and standalone
images. Text is translated in small sequential requests; long paragraphs and
tables are reconstructed locally. Preview completed results and choose
**Append**** ****selected**** ****results** to add them to the end of your current draft.

Images are included in previews, the draft, and EPUB export without sending
their bytes to the translation provider. Figures keep their captions; captions
are translated as text. Unsupported or missing resources are shown explicitly.

Selected-mode proposals and completed parts are saved locally until accepted.
Translating the same source paragraph again replaces its previous saved proposal
only after the new result succeeds and validates, even with a different model.
Failed or cancelled attempts keep the previous proposal; there is no version picker.
After a successful append, their saved output and older ready versions of the
same source items are removed; the chapter draft and small insertion receipts
remain. Unadded proposals stay available across batches and restarts. If you
later remove accepted text from the draft, select its source to translate again.
A failed batch
pauses the queue: Retry the failed batch, Retry with smaller batches, or Skip and
continue. Resume uses the saved run's original model, language direction and
instructions. Changing these settings starts a new run. Closing cancels active
work, and restarting never resumes a provider request automatically.

Appending preserves existing writing, saves a chapter draft, and does not mark
it reviewed. Insertion history covers selected mode only; it does not infer
what you subsequently edit or delete. Unselected source content is not copied
into the authored chapter, so review completeness and links before exporting.

Use your own subscription instead of using Token.
Sagar is supporting 
- Codex
- Claude Code
- Open Code
- Antigravity (agy)
- Qoder CLI

For Qoder, install `qodercli` and sign in with `qodercli login`, then select
Qoder in Settings → AI → Translation model. Sagar loads the model IDs and
supported reasoning efforts from your CLI. Available efforts vary by model;
Default keeps Qoder's setting. Translation uses your Qoder account and sends
the approved text to Qoder's model service. Sagar disables tools and MCP servers
for these runs.

![](./assets/screen1.png)

![](./assets/screen2.png)
![](./assets/screen3.png)
It allow to copy and paste in your MS Word , too.
![](./assets/screen4.png)

### Names

Each book has its own name list. Open it in the workspace from the right
sidebar (**Names**, beside Resources and Chat), or from the library in **Book
Settings → Names**. It holds the original name, its type (person, city, place
and so on), a label such as "male" or "big city", and its translation. Before
an AI translation Sagar finds the listed names in the chapter and sends only
those, so the list can hold thousands of names. The model reports names that
are not listed yet in the same answer, and Sagar adds them for the next
chapters. A run never changes an entry that is already there. Turn off **Add
new names automatically during AI translation** to manage the list yourself.

### On-device model (VoxNexus-MT)

Sagar can also translate on this computer with
[VoxNexus-MT 0.6B](https://huggingface.co/voxnexusai/VoxNexus-MT-0.6B-GGUF)
(33 languages, including Burmese). The engine is part of Sagar; the 346 MB
model is not bundled. In Settings → Providers → On-device models:

1. Choose **Download** (no account or token needed; the file comes from
   Sagar's GitHub release), or download the `.gguf` yourself and choose
   **Import file**. Both are checked against the published SHA-256.
2. Select **On-device model (VoxNexus-MT)** in Settings → Model.

This model takes no instructions. Sagar sends each paragraph on its own as a
Markdown line (emphasis, bold and links marked; images and note references kept
aside), then writes the translated Markdown back into the chapter's original
XHTML. Book Settings instructions, names, glossary and skills are not used, and only
whole-chapter translation is supported. Nothing leaves the computer while it
translates. VoxNexus-MT has its own license (VoxNexus MT Community License and
Gemma Terms of Use); read it on the model page before non-personal use.

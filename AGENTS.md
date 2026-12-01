# Project notes

freecode reads this file before every change. Add anything it should always remember about this project.

## What this is

Taste Curator: a non-designer marks up references and exports a machine-actionable PDF for a
zero-context agent. One workspace, two Rust crates.

- `native/` — **the app**. Rust + Rune, the native desktop curator. Package
  `taste-curator-native`, binary `TasteCurator.exe` in a release. Ships to Windows through
  `.github/workflows/windows.yml` (zip with the exe + `seed/`).
- `src/` — the engine the app calls. Telemetry, artifact import, plate layout, PDF export, gates.
  Binaries: `engine` (`manifest` / `export`) and `demo` (regenerates sample images, PDF, plates).
- `seed/` — the sample project shipped inside the Windows zip, and what the app loads when there is
  no saved work. Paths inside it are relative to its own root (`seed/artifacts/...`). It includes
  `landing.html` + `landing.css`, an HTML artifact, so the page feature is visible on first launch.

There is **no JavaScript or TypeScript in this repo**, on purpose: the deliverable is a native
Rust + Rune app. A superseded React prototype (`app/`) and its static plate preview (`web/`) were
deleted; `cargo run --bin demo` regenerates the sample under `seed/`. Do not reintroduce a web UI
or a JS toolchain.

The native app is the deliverable. Rune cannot render in the preview panel, so it is verified by
`--snap`, `--tree` and `--script`, never by the panel.

## Build and test

```sh
source ~/.cargo/env && export CARGO_TARGET_DIR=/tmp/tc-target && cargo test --lib
cargo test -p taste-curator-native
cargo run --bin demo              # regenerate seed/
```

- **Always** set `CARGO_TARGET_DIR=/tmp/tc-target`; the disk is small (16 GB) and `target/` in the
  workspace fills it. `cargo` is not on PATH until `~/.cargo/env` is sourced.
- A full debug build of Rune + the app needs ~5 GB of target dir. If a link fails with
  `ld terminated with signal 7 [Bus error]` or `No space left on device`, delete
  `$CARGO_TARGET_DIR/debug/build/*/out` and retry; that is a full disk, not a code error.
  `rm -rf /tmp/tc-target` frees it all (rebuild takes ~15 min).
- Native verification:
  `$CARGO_TARGET_DIR/debug/taste-curator-native --snap out.png --scene project`,
  `--tree out.json`, `--script native/scripts/draw.json --at mark:end`. Scenes: `empty`,
  `project`, `marking`, `drawn`.
- Native tests: `cargo test -p taste-curator-native` (draft commit, tiny-click rejection, freehand
  points, undo, metadata, pixel-aspect geometry, real PDF export + reparse, camera round-trip, and
  in `store.rs`: atomic write, backup recovery, and a missing reference that is kept, not dropped).

## Commit messages

- **No AI or tooling attribution.** No `Co-Authored-By` trailers, no "Generated with ..." footers,
  no emoji tags, no vendor name in the message. The repo owner asked for this: the commit author is
  the person who made the change and the log should read as theirs. It is not only cosmetic — a
  `Co-Authored-By` line makes GitHub list that account as a contributor to this repository, which
  is how `codebuff-team` ended up on the contributor list and had to be force-pushed out.
- `.gitmessage` is the template: `git config commit.template .gitmessage` once per clone (the copy
  in this working tree already has it). Imperative subject, blank line, a body that says why the
  change was made rather than what it does. The existing log is the style guide.

## Decisions worth remembering

- `rune` is a git dependency pinned to rev `631e8a67cb3c40225efa3f6c4f57b80e7b18f190`.
  `parley_engine` is vendored under `vendor/parley_engine` via `[patch.crates-io]`; plain
  crates.io Rune fails to build with the `line-dictionaries` feature. Do not re-add
  `tiny-skia-path`.
- Rune patches `winit` and `wgpu-hal` in its own repo, and a dependency's `[patch]` does not reach
  a workspace that depends on it, so apps must vendor them too: `vendor/winit` (Windows taskbar and
  first-frame placement, `warm_keyboard_layout`) and `vendor/wgpu-hal` (`set_present_rects`, DX12
  adapter pick). Both are patched in the root `[patch.crates-io]`.
- The whole wgpu family must stay on **30.0.1** (`wgpu`, `wgpu-core`, `wgpu-hal`, `wgpu-types`,
  `wgpu-naga-bridge`, `wgpu-core-deps-*`). A `cargo update` that bumps `wgpu-core` to 30.0.2 pulls
  `wgpu-hal` 30.0.2 from crates.io, silently bypasses the vendored patch, and the Windows build
  fails with `E0599: no method named set_present_rects`. Check `Cargo.lock` has no `source`/
  `checksum` on `wgpu-hal` after any dependency change.
- The app binary sets `windows_subsystem = "windows"` (no console window). Anything scripted on
  Windows must use `Start-Process -Wait` to wait for it.
- HTML is rendered to pixels by `src/html.rs` (Blitz + Servo's style engine + `vello_cpu`), entirely
  offscreen: no `blitz-shell`, no `blitz-net` (that pulls OpenSSL — do not add it). Pages fetch only
  `file:` URLs through a small `NetProvider`, so linked CSS/images beside the page resolve and
  nothing touches the network. JavaScript never runs, by design — say so rather than "fixing" it.
- An HTML artifact is an ordinary bitmap page (`ArtifactSource::Html { path, width, height }`), which
  is why the canvas, telemetry and PDF export needed no HTML-specific code. Do not special-case it.
- `taffy`'s `flexbox_balance` feature (which Blitz needs) adds `FlexWrap` variants that
  `rune-taffy` matches exhaustively, so `vendor/rune-taffy` is patched via
  `[patch."https://github.com/anomalyco/rune"]` to fold `Balance`/`BalanceReverse` into plain wraps.
  The packed wrap field is 2 bits; do not try to give them new codes.
- The dev profile drops most debug info (`debug = "line-tables-only"`, `debug = false` for deps):
  with a CSS engine in the build, a full debug build no longer fits this VM's disk.
- No direct `taffy` dependency of our own; parley handles PDF text flow. Blitz brings taffy in
  transitively (see the `rune-taffy` patch above).
- `krilla` page coordinates are top-left origin: never flip y with `PAGE_H - y`.
- Rune layout gotchas hit while building `native/`: `el()` is a **row**, so any vertical stack
  must be `col()`. There is no `El::row()` / `.p()` builder method — use `row()` and `.padding()`.
  Only width-constrained text truncates, so a label in a row needs `.max_w()` or `.w_full()`.
- The native app persists to `AppDirs::new("dev.tastecurator.app").data()/project.json` through
  `native/src/store.rs`, writing only when the JSON changed (`last_saved`).
- `native/scripts/*.json` are Rune script fixtures: `draw.json` (three markings), `note.json`
  (draw + type a note + add a label), `export.json` (draw twice, then export through the scripted
  file dialog to `/tmp/from-app.pdf`).
- PDF page numbering: synthesis is page 1, then overviews, then details. `render_pdf_page` takes
  1-based numbers.
- Fonts are registered as `Taste Inter` / `Taste Mono` with `FontInfoOverride { family_name }`, so
  only the bundled Inter + IBM Plex Mono get embedded. Both are SIL OFL; licences sit beside them.
## The label model (no taxonomies)

The curator's words are the only structure. Do not reintroduce `Scope`, `Medium`, adjective
`Spectrum` dials, or any fixed chip list: the user explicitly rejected all four as forced,
inconsistent vocabulary that only worked for web UI.

- `Annotation` has `labels: Vec<Label>` (a `Label` is just `String`) and the free-form `Note`.
  Labels are the curator's own short words, deduped case-insensitively; `add_label` /
  `remove_label` / `toggle_label` / `has_label` live on `Annotation`.
- `Annotation::vocabulary(&[Artifact])` is the **only** source of suggested words in the
  inspector: labels actually typed somewhere in the project, most-used first. Never ship a
  built-in word list.
- A `Conflict` is a shared label on a `Like` and a `Dislike` (`manifest::find_conflicts`).
  Different labels never conflict; nothing is inferred.
- Measurements are facts, not grades: the inspector shows plain words ("Size: about 20% of the
  frame") and keeps the numbers behind the `exact values` toggle (`App::exact`, `show_values`).
- The model must stay medium-agnostic (design, digital art, photography, print, code).

## Active Counterfactual Calibration & UI design system

- `src/calibrate.rs` implements six pure-Rust single-axis perturbations (`Warmth`, `Contrast`,
  `Chroma`, `Lightness`, `Crispness`, `Breathing`), adaptive probing, and `build_envelope`, which
  compiles `thresholds`, `hard_invariants`, `verified_tolerances`, `boundary_counterexamples`, and
  `contrastive_pairs` into `Manifest` v3 (`src/manifest.rs`) and page 1 of the PDF
  (`src/pdf/mod.rs`).

### The five rules the instrument is built on

1. **A strength is a unit of the reference, never of the pixel grid.** Warmth/contrast/chroma/
   lightness are OKLab or ratio changes; breathing is a fraction of the frame; crispness blur is
   `RELATIVE_BLUR` of the long side. If you add an axis, express it the same way. The gate is
   `calibrate::the_same_verdict_reproduces_at_two_resolutions`: the same picture at two pixel
   densities must produce the same envelope. An absolute radius anywhere in `perturb` fails it.
2. **`preview_bitmap` is display-only.** Judgments run on `judge_bitmap` (native, or a bounded
   copy that is only sound *because* of rule 1). Perturbing the display copy is what made the
   crispness axis a measurement of resampling; never reintroduce it.
3. **A trial is appended, never replaced.** `Project::record_probe` pushes; `threshold()` folds
   the trials for one (artifact, axis, direction) into a bracket (`held_at` / `broke_at`). One
   press is one observation: `confirmed` is false unless both sides of a boundary were reached or
   the ladder was searched to its end. `DontCare` still ends an axis outright.
4. **One function measures an axis for everyone.** `calibrate::axis_stat` is what the envelope
   reports *and* what `src/verify.rs` holds a candidate against. Re-measuring an axis with a
   second formula is how a boundary and its check drift apart.
5. **The verifier refuses to pass vacuously.** No checks is `Verdict::NothingToCheck`, and an axis
   whose own perturbation moves its statistic by less than `verify::NOISE_FLOOR` is reported
   `unenforceable`, never counted as satisfied.

- Manifest fields are measured or absent. `ContrastReading` carries the WCAG *ratio between two
  measured colours* and deliberately no conformance level; `SurroundReading::ring_share` is the
  ring's share of the padded window, not the pad width; an image artifact's `size` comes from the
  decoded pixels, and says "stored, pixels unreadable" when they cannot be read.
- `native/src/theme.rs` defines the Linear/Raycast-inspired 4-tier Obsidian/Alabaster Rune token
  system (`bg_canvas`, `bg_rail`, `bg_surface`, `bg_elevated`, 1px `border_hair`, Linear indigo
  `#5E6AD2` primary CTA, semantic `keep`/`flinch`/`contrast`, and `kbd` keycap badges) used across
  `main.rs`, `shelf.rs`, `calibrate_view.rs`, `inspector.rs`, and `files.rs`.

## Saving (`native/src/store.rs`)

- A save is temp file → `sync_all` → rename, and the previous good file becomes
  `project.json.bak`. The load tries `project.json` then the backup, so a crash between the two
  renames is recoverable. `write_text`/`read` are the testable core; `save`/`load` are the same
  thing bound to `AppDirs`.
- `load` records the exact text it read into `last_saved`. Without that the first `poll` rewrites
  the file whether anything changed or not — which is how a pruned artifact became a deleted one.
- A reference whose file is not on disk is **kept and reported**, never dropped. Dropping it at
  load and saving afterwards turns "a drive is not mounted" into "the reference is gone".

## Data contract

`src/model.rs` is the only definition of a project. It is serialised as-is to `project.json` (in
`seed/`, and in the app data dir between launches), and the same structs build the manifest and
the PDF. There is no second implementation to keep in sync — change the model and every caller
follows.

## Canvas input (`src/gestures.rs`, `native/src/canvas.rs`)

- Wheel meaning is decided by pure `gestures::wheel_command`: plain wheel zooms about the pointer
  (up = in), `Ctrl`/`⌘` fines the step, `Alt` pans, a sideways wheel pans sideways. Keep new
  modifier rules there with a unit test, not inline in the Rune handler.
- Selection is press-to-arm, release-to-pick (`Mode::Select` with `CLICK_SLOP`): a press that
  travels past the slop becomes a pan and takes up its own travel, so it never jumps. Middle-drag
  pans from any tool. Don't move the pick back to `Phase::Down`.
- The picture and every marking are placed from one `Camera::rect` (`canvas::frame`), with
  `motion(Spring::NONE)` and `pixel_snap(false)` on them. Splitting those into two positioning
  paths is what made markings drift during a wheel zoom. Keep the invariant test
  `markings_stay_locked_to_the_picture_through_a_zoom`.
- Headless scripted runs are slow in software rendering; pass `--fps 4` when using `--script`
  with `--snap`/`--tree`/`--out`, or they hit the shell timeout.

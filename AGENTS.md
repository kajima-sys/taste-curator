# Project notes

Read this before changing anything in this repo.

## What this is

Taste Curator: a non-designer marks up references and exports a machine-actionable PDF for a
zero-context agent. One workspace, two Rust crates.

- `native/` — the app. Rust + Rune, the native desktop curator. Package `taste-curator-native`,
  binary `TasteCurator.exe` in a release. Ships to Windows through `.github/workflows/windows.yml`
  (zip with the exe + `seed/`).
- `src/` — the engine the app calls. Telemetry, artifact import, plate layout, PDF export, gates.
  Binaries: `engine` (`manifest` / `export`) and `demo` (regenerates sample images, PDF, plates).
- `seed/` — the sample project shipped in the Windows zip and loaded when there is no saved work.
  Paths inside it are relative to its own root (`seed/artifacts/...`). It includes `landing.html` +
  `landing.css`, an HTML artifact, so the page feature is visible on first launch.

No JavaScript or TypeScript in this repo. Do not add a web UI or a JS toolchain.
`cargo run --bin demo` regenerates the sample under `seed/`. Verify the native app with `--snap`,
`--tree` and `--script`, never with the preview panel: Rune cannot render there.

## Build and test

```sh
export CARGO_TARGET_DIR=/tmp/tc-target
cargo test --lib
cargo test -p taste-curator-native
cargo run --bin demo              # regenerate seed/
```

- Always set `CARGO_TARGET_DIR=/tmp/tc-target`. A `target/` dir in the workspace fills the disk.
  Do not source `~/.cargo/env`; `cargo` must already be on PATH.
- A full debug build of Rune + the app needs ~5 GB of target dir. On
  `ld terminated with signal 7 [Bus error]` or `No space left on device`, delete
  `$CARGO_TARGET_DIR/debug/build/*/out` and retry. `rm -rf /tmp/tc-target` frees it all; the
  rebuild takes ~15 min.
- Native verification:
  `$CARGO_TARGET_DIR/debug/taste-curator-native --snap out.png --scene project`,
  `--tree out.json`, `--script native/scripts/draw.json --at mark:end`. Scenes: `empty`,
  `project`, `marking`, `drawn`. Pass `--fps 4` with `--script`, or software rendering hits the
  shell timeout.
- Native tests: `cargo test -p taste-curator-native` (draft commit, tiny-click rejection, freehand
  points, undo, metadata, pixel-aspect geometry, real PDF export + reparse, camera round-trip, and
  in `store.rs`: atomic write, backup recovery, and a missing reference that is kept, not dropped).

## Commit messages

- No AI or tooling attribution: no `Co-Authored-By` trailers, no "Generated with ..." footers, no
  emoji tags, no vendor or model name. The author is the person who made the change.
- Imperative subject, blank line, then a body that gives the reason for the change. Match the
  existing log.
- `.gitmessage` is the template. Run `git config commit.template .gitmessage` once per clone.

## Constraints

- `rune` is a git dependency pinned to rev `631e8a67cb3c40225efa3f6c4f57b80e7b18f190`.
  `parley_engine` is vendored at `vendor/parley_engine` via `[patch.crates-io]`; crates.io Rune
  lacks the `line-dictionaries` feature support. Do not re-add `tiny-skia-path`.
- Vendor `winit` (`vendor/winit`) and `wgpu-hal` (`vendor/wgpu-hal`) and patch both in the root
  `[patch.crates-io]`. A dependency's `[patch]` does not reach this workspace.
- Keep `wgpu`, `wgpu-core`, `wgpu-hal`, `wgpu-types`, `wgpu-naga-bridge` and `wgpu-core-deps-*`
  all on **30.0.1**. After any dependency change, check `Cargo.lock` has no `source`/`checksum` on
  `wgpu-hal`.
- The app binary sets `windows_subsystem = "windows"`. Anything scripted on Windows must use
  `Start-Process -Wait`.
- HTML renders to pixels offscreen in `src/html.rs` (Blitz + Servo's style engine + `vello_cpu`).
  Do not add `blitz-shell` or `blitz-net` (pulls OpenSSL). Pages fetch only `file:` URLs.
  JavaScript never runs; say so rather than "fixing" it.
- An HTML artifact is an ordinary bitmap page (`ArtifactSource::Html { path, width, height }`).
  Do not special-case it in the canvas, telemetry or PDF export.
- `vendor/rune-taffy` is patched via `[patch."https://github.com/anomalyco/rune"]` to fold
  `Balance`/`BalanceReverse` into plain wraps, because taffy's `flexbox_balance` adds them and
  `rune-taffy` matches `FlexWrap` exhaustively. The packed wrap field is 2 bits; do not give them
  new codes.
- The dev profile drops most debug info (`debug = "line-tables-only"`, `debug = false` for deps).
- No direct `taffy` dependency; parley handles PDF text flow.
- `krilla` page coordinates are top-left origin: never flip y with `PAGE_H - y`.
- Rune layout: `el()` is a row, so use `col()` for any vertical stack. There is no `El::row()` or
  `.p()` builder method — use `row()` and `.padding()`. Only width-constrained text truncates, so
  give a label in a row `.max_w()` or `.w_full()`.
- The app persists to `AppDirs::new("dev.tastecurator.app").data()/project.json` through
  `native/src/store.rs`, writing only when the JSON changed (`last_saved`).
- `native/scripts/*.json` are Rune script fixtures: `draw.json` (three markings), `note.json`
  (draw + type a note + add a label), `export.json` (draw twice, then export through the scripted
  file dialog to `/tmp/from-app.pdf`).
- PDF page numbering: synthesis is page 1, then overviews, then details. `render_pdf_page` takes
  1-based numbers.
- Fonts register as `Taste Inter` / `Taste Mono` with `FontInfoOverride { family_name }`, so only
  the bundled Inter + IBM Plex Mono get embedded. Both are SIL OFL; keep the licences beside them.

## The label model (no taxonomies)

The curator's words are the only structure. Do not add `Scope`, `Medium`, adjective `Spectrum`
dials, or any fixed chip list.

- `Annotation` has `labels: Vec<Label>` (a `Label` is just `String`) and the free-form `Note`.
  Labels are the curator's own short words, deduped case-insensitively; `add_label` /
  `remove_label` / `toggle_label` / `has_label` live on `Annotation`.
- `Annotation::vocabulary(&[Artifact])` is the only source of suggested words in the inspector:
  labels actually typed somewhere in the project, most-used first. Never ship a built-in word list.
- A `Conflict` is a shared label on a `Like` and a `Dislike` (`manifest::find_conflicts`).
  Different labels never conflict; infer nothing.
- Measurements are facts, not grades: the inspector shows plain words ("Size: about 20% of the
  frame") and keeps the numbers behind the `exact values` toggle (`App::exact`, `show_values`).
- Keep the model medium-agnostic (design, digital art, photography, print, code).

## Active Counterfactual Calibration & UI design system

- `src/calibrate.rs` implements six pure-Rust single-axis perturbations (`Warmth`, `Contrast`,
  `Chroma`, `Lightness`, `Crispness`, `Breathing`), adaptive probing, and `build_envelope`, which
  compiles `thresholds`, `hard_invariants`, `verified_tolerances`, `boundary_counterexamples`, and
  `contrastive_pairs` into `Manifest` v3 (`src/manifest.rs`) and page 1 of the PDF
  (`src/pdf/mod.rs`).

### The five rules

1. **Express a strength as a unit of the reference, never of the pixel grid.** Warmth/contrast/
   chroma/lightness are OKLab or ratio changes; breathing is a fraction of the frame; crispness
   blur is `RELATIVE_BLUR` of the long side. A new axis follows the same rule. Absolute radii
   anywhere in `perturb` fail `calibrate::the_same_verdict_reproduces_at_two_resolutions`.
2. **`preview_bitmap` is display-only.** Judge on `judge_bitmap` (native, or a bounded copy that
   is sound because of rule 1). Never judge the display copy; that made the crispness axis a
   measurement of resampling.
3. **Append trials, never replace them.** `Project::record_probe` pushes; `threshold()` folds the
   trials for one (artifact, axis, direction) into a bracket (`held_at` / `broke_at`). One press is
   one observation: `confirmed` stays false unless both sides of a boundary were reached or the
   ladder was searched to its end. `DontCare` ends an axis outright.
4. **Measure an axis with one function for everyone.** `calibrate::axis_stat` is what the envelope
   reports and what `src/verify.rs` holds a candidate against. Do not add a second formula.
5. **`src/verify.rs` must not pass vacuously.** No checks is `Verdict::NothingToCheck`, and an axis
   whose own perturbation moves its statistic by less than `verify::NOISE_FLOOR` is reported
   `unenforceable`, never counted as satisfied.

- Manifest fields are measured or absent. `ContrastReading` carries the WCAG ratio between two
  measured colours and no conformance level; `SurroundReading::ring_share` is the ring's share of
  the padded window, not the pad width; an image artifact's `size` comes from the decoded pixels,
  and says "stored, pixels unreadable" when they cannot be read.
- `native/src/theme.rs` defines the 4-tier Obsidian/Alabaster Rune token system (`bg_canvas`,
  `bg_rail`, `bg_surface`, `bg_elevated`, 1px `border_hair`, Linear indigo `#5E6AD2` primary CTA,
  semantic `keep`/`flinch`/`contrast`, `kbd` keycap badges). Use its tokens across `main.rs`,
  `shelf.rs`, `calibrate_view.rs`, `inspector.rs` and `files.rs`.

## Saving (`native/src/store.rs`)

- A save is temp file → `sync_all` → rename, and the previous good file becomes
  `project.json.bak`. Load tries `project.json` then the backup. `write_text`/`read` are the
  testable core; `save`/`load` bind the same thing to `AppDirs`.
- `load` records the exact text it read into `last_saved`; keep that so `poll` does not rewrite an
  unchanged file.
- A reference whose file is not on disk is kept and reported, never dropped.

## Data contract

`src/model.rs` is the only definition of a project. It is serialised as-is to `project.json` (in
`seed/`, and in the app data dir between launches), and the same structs build the manifest and
the PDF. Keep it that way: no second implementation.

## Canvas input (`src/gestures.rs`, `native/src/canvas.rs`)

- Wheel meaning belongs in pure `gestures::wheel_command` with a unit test: plain wheel zooms about
  the pointer (up = in), `Ctrl`/`⌘` fines the step, `Alt` pans, a sideways wheel pans sideways.
  Do not put new modifier rules inline in the Rune handler.
- Selection is press-to-arm, release-to-pick (`Mode::Select` with `CLICK_SLOP`): a press that
  travels past the slop becomes a pan and takes up its own travel. Middle-drag pans from any tool.
  Do not move the pick back to `Phase::Down`.
- Place the picture and every marking from one `Camera::rect` (`canvas::frame`), with
  `motion(Spring::NONE)` and `pixel_snap(false)` on them. Keep the invariant test
  `markings_stay_locked_to_the_picture_through_a_zoom`.

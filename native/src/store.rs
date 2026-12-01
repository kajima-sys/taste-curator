//! Where the project lives between launches: one JSON file in the app's data folder, written
//! atomically after each change and read at startup, so closing the window is never a surprise.
//!
//! Three properties, each with a test below:
//!
//! 1. **A write is atomic.** The new project goes to a temp file, is flushed to disk, and is then
//!    renamed into place. A crash mid-write leaves either the previous file or the new one, never
//!    a truncated one.
//! 2. **There is one rolling backup.** The previous good file becomes `project.json.bak`, and a
//!    load falls back to it when the main file is missing or unreadable.
//! 3. **A missing reference is not the curator's edit.** An artifact whose file is not on disk
//!    right now stays in the project and is reported. It used to be dropped at load and then
//!    written back on the first save, which turned "a drive is not mounted" into "the reference is
//!    gone" — and the load never recorded the text it had read, so the very first `poll` rewrote
//!    the file whether anything had changed or not.

use std::io::Write;
use std::path::{Path, PathBuf};

use taste_curator::model::Project;

use crate::app::App;

const APP_ID: &str = "dev.tastecurator.app";
const FILE: &str = "project.json";
const BACKUP: &str = "project.json.bak";
const TEMP: &str = "project.json.tmp";

fn dir() -> Option<PathBuf> {
    rune::dirs::AppDirs::new(APP_ID).map(|d| d.data().to_path_buf())
}

/// A project read back from disk.
pub struct Loaded {
    pub project: Project,
    /// The exact text on disk, so an untouched project is never rewritten and a pruning bug can
    /// never round-trip into the file.
    pub text: String,
    /// Artifacts whose source is not on disk right now, by name. They are kept, not dropped.
    pub missing: Vec<String>,
    /// True when the main file was unusable and the backup was used instead.
    pub recovered: bool,
}

fn read_text(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok().filter(|t| !t.trim().is_empty())
}

/// Read a project folder: the main file, else the backup, else nothing.
pub fn read(dir: &Path) -> Option<Loaded> {
    for (path, recovered) in [(dir.join(FILE), false), (dir.join(BACKUP), true)] {
        let Some(text) = read_text(&path) else { continue };
        let Ok(project) = serde_json::from_str::<Project>(&text) else { continue };
        let missing = project
            .artifacts
            .iter()
            .filter(|a| !Path::new(a.source.path()).exists())
            .map(|a| a.name.clone())
            .collect();
        return Some(Loaded { project, text, missing, recovered });
    }
    None
}

/// Write `text` atomically, keeping the previous file as the rolling backup.
pub fn write_text(dir: &Path, text: &str) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let main = dir.join(FILE);
    let temp = dir.join(TEMP);
    let backup = dir.join(BACKUP);
    {
        let mut file =
            std::fs::File::create(&temp).map_err(|e| format!("{}: {e}", temp.display()))?;
        file.write_all(text.as_bytes()).map_err(|e| format!("{}: {e}", temp.display()))?;
        // The rename is only as good as the bytes behind it.
        file.sync_all().map_err(|e| format!("{}: {e}", temp.display()))?;
    }
    if main.is_file() {
        // The previous good file steps aside before the new one takes its place. A crash between
        // these two renames leaves no main file at all, which is why `read` falls back.
        let _ = std::fs::remove_file(&backup);
        std::fs::rename(&main, &backup).map_err(|e| format!("{}: {e}", backup.display()))?;
    }
    std::fs::rename(&temp, &main).map_err(|e| format!("{}: {e}", main.display()))?;
    Ok(main)
}

pub fn load(s: &mut App) {
    let Some(dir) = dir() else { return };
    load_from(s, &dir);
}

pub fn load_from(s: &mut App, dir: &Path) {
    let Some(loaded) = read(dir) else { return };
    let missing = loaded.missing.len();
    s.project = loaded.project;
    // What is on disk is what "unchanged" means.
    s.last_saved = loaded.text;
    s.target_draft = rune::TextEdit::new(&s.project.target);
    if let Some(id) = s.project.artifacts.first().map(|a| a.id) {
        s.open_artifact(id);
    }
    // Set after `open_artifact`, which clears the message.
    s.message = if loaded.recovered {
        "Recovered the last good copy of your project.".into()
    } else if missing > 0 {
        format!(
            "{missing} reference{} not found on disk — kept in the project, not removed.",
            if missing == 1 { "" } else { "s" }
        )
    } else {
        String::new()
    };
}

/// Write the project out. Called from `poll`, so it only writes when the JSON changed.
pub fn save(s: &mut App) {
    let Some(dir) = dir() else { return };
    save_to(s, &dir);
}

pub fn save_to(s: &mut App, dir: &Path) {
    let Ok(text) = serde_json::to_string_pretty(&s.project) else { return };
    if text == s.last_saved {
        return;
    }
    match write_text(dir, &text) {
        Ok(path) => {
            s.last_saved = text;
            s.saved_to = Some(path);
        }
        Err(e) => s.message = format!("Could not save your work: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use taste_curator::model::ArtifactSource;

    fn scratch(name: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("taste-store-{}-{n}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn project_named(name: &str) -> Project {
        Project { name: name.into(), ..Project::default() }
    }

    fn write_project(dir: &Path, name: &str) -> String {
        let text = serde_json::to_string_pretty(&project_named(name)).unwrap();
        write_text(dir, &text).unwrap();
        text
    }

    /// The crash the atomic write exists for: the new temp file is on disk, the previous main file
    /// has already been moved aside, and the process dies before the rename into place.
    #[test]
    fn a_crash_between_the_two_renames_still_opens_the_last_good_project() {
        let dir = scratch("crash");
        write_project(&dir, "first");
        write_project(&dir, "second");

        std::fs::write(dir.join(TEMP), "{\"name\": \"third").unwrap();
        // On Windows `rename` refuses an existing destination, and `write_text` removes the backup
        // for that reason; the simulation has to do the same or it tests the platform, not the fix.
        let _ = std::fs::remove_file(dir.join(BACKUP));
        std::fs::rename(dir.join(FILE), dir.join(BACKUP)).unwrap();
        assert!(!dir.join(FILE).exists(), "the simulated crash left no main file");

        let loaded = read(&dir).expect("the backup is still openable");
        assert_eq!(
            loaded.project.name, "second",
            "the last complete version, not the half-written one"
        );
        assert!(loaded.recovered);
    }

    #[test]
    fn a_half_written_project_json_falls_back_to_the_backup() {
        let dir = scratch("truncated");
        write_project(&dir, "first");
        write_project(&dir, "second");
        let main = dir.join(FILE);
        let text = std::fs::read_to_string(&main).unwrap();
        std::fs::write(&main, &text[..text.len() / 2]).unwrap();

        let loaded = read(&dir).expect("the backup opens");
        assert_eq!(loaded.project.name, "first");
        assert!(loaded.recovered);
    }

    #[test]
    fn a_partial_temp_file_is_never_read_as_the_project() {
        let dir = scratch("temp");
        write_project(&dir, "kept");
        std::fs::write(dir.join(TEMP), "{\"name\": \"trunc").unwrap();
        let loaded = read(&dir).unwrap();
        assert_eq!(loaded.project.name, "kept");
        assert!(!loaded.recovered);
    }

    #[test]
    fn saving_replaces_the_file_and_keeps_exactly_one_backup() {
        let dir = scratch("backup");
        write_project(&dir, "first");
        write_project(&dir, "second");
        let main = std::fs::read_to_string(dir.join(FILE)).unwrap();
        let backup = std::fs::read_to_string(dir.join(BACKUP)).unwrap();
        assert!(main.contains("\"second\""));
        assert!(backup.contains("\"first\""));
        assert!(!dir.join(TEMP).exists(), "the temp file is renamed away, not left behind");
    }

    /// The reported failure mode: a reference on a drive that is not mounted this morning used to
    /// be dropped at load and then written back on the first save.
    #[test]
    fn a_missing_reference_is_kept_and_the_file_is_not_rewritten() {
        let dir = scratch("missing");
        let image = dir.join("plate.png");
        std::fs::write(&image, [0x89, b'P', b'N', b'G', 0, 0, 0, 0]).unwrap();
        let mut project = project_named("with a reference");
        project.add_artifact(
            "plate.png".into(),
            ArtifactSource::Image { path: image.display().to_string(), width: 8, height: 8 },
        );
        let text = serde_json::to_string_pretty(&project).unwrap();
        write_text(&dir, &text).unwrap();

        std::fs::remove_file(&image).unwrap();

        let mut app = App::default();
        load_from(&mut app, &dir);
        assert_eq!(app.project.artifacts.len(), 1, "the reference is kept, not dropped");
        assert!(
            app.message.contains("not found on disk"),
            "and it is reported rather than silently absorbed: {}",
            app.message
        );

        // A save pass with no edits must leave the file exactly as it was.
        save_to(&mut app, &dir);
        assert_eq!(
            std::fs::read_to_string(dir.join(FILE)).unwrap(),
            text,
            "the loss was not persisted"
        );
    }

    #[test]
    fn an_edit_is_written_and_reloading_finds_it() {
        let dir = scratch("edit");
        let mut app = App::default();
        app.project = project_named("draft");
        save_to(&mut app, &dir);
        assert!(dir.join(FILE).is_file());
        assert_eq!(read(&dir).unwrap().project.name, "draft");

        // A second pass with nothing changed writes nothing, so an idle window is not disk churn.
        let before = std::fs::read_to_string(dir.join(FILE)).unwrap();
        save_to(&mut app, &dir);
        assert_eq!(std::fs::read_to_string(dir.join(FILE)).unwrap(), before);
    }
}

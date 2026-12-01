//! The engine the UI talks to. Reads a project JSON, writes the PDF, prints the telemetry
//! manifest on stdout, and holds a candidate rendering against the envelope its judgments imply.
//!
//!   taste-engine export   <project.json> <out.pdf>
//!   taste-engine manifest <project.json>
//!   taste-engine verify   <project.json> <candidate.png|jpg>
//!
//! It never mutates the project: paths in the JSON are read, nothing is written back.

use std::path::Path;

use taste_curator::manifest;
use taste_curator::model::{ArtifactSource, Project};
use taste_curator::pdf::{self, ExportInput};
use taste_curator::telemetry::Bitmap;
use taste_curator::verify::{self, Verdict};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("manifest") => manifest_cmd(args.get(1)),
        Some("export") => export_cmd(args.get(1), args.get(2)),
        Some("verify") => check_cmd(args.get(1), args.get(2)),
        _ => Err("usage: taste-engine manifest <project.json> | export <project.json> <out.pdf> | verify <project.json> <candidate image>".into()),
    };
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn read_project(path: Option<&String>) -> Result<Project, String> {
    let path = path.ok_or("missing project path")?;
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))
}

/// Every artifact's bitmap, loaded once from its file on disk.
fn load_bitmaps(project: &Project) -> impl Fn(u32, Option<u32>) -> Option<Bitmap> + '_ {
    move |id, page| {
        let artifact = project.artifact(id)?;
        let source = match &artifact.source {
            ArtifactSource::Image { path, .. } => {
                ArtifactSource::Image { path: path.clone(), width: 0, height: 0 }
            }
            other => other.clone(),
        };
        if !Path::new(source.path()).exists() { return None; }
        let substrate = taste_curator::artifact::load(&source).ok()?;
        substrate.page_bitmap(page.unwrap_or(1)).cloned()
    }
}

fn manifest_cmd(path: Option<&String>) -> Result<(), String> {
    let project = read_project(path)?;
    let bitmaps = load_bitmaps(&project);
    let m = manifest::build(&project, &bitmaps);
    println!("{}", serde_json::to_string(&m).map_err(|e| e.to_string())?);
    Ok(())
}

fn export_cmd(path: Option<&String>, out: Option<&String>) -> Result<(), String> {
    let project = read_project(path)?;
    let out = out.ok_or("missing output path")?;
    let bitmaps = load_bitmaps(&project);
    let m = manifest::build(&project, &bitmaps);
    let result = pdf::export(&ExportInput { manifest: &m, bitmaps: &bitmaps })?;
    std::fs::write(out, &result.bytes).map_err(|e| format!("{out}: {e}"))?;
    let stats = serde_json::json!({
        "bytes": result.bytes.len(),
        "plates": result.crops.len() + result.overlays.len() + 1,
        "readings": m.readings.len(),
        "conflicts": m.conflicts.len(),
        "summary": m.summary,
    });
    println!("{stats}");
    Ok(())
}

/// Hold a candidate rendering against the envelope this project's judgments imply.
///
/// Exits non-zero on a failure *and* on nothing-to-check, so a build step cannot mistake "there was
/// nothing to test" for "it passed".
fn check_cmd(project_path: Option<&String>, candidate: Option<&String>) -> Result<(), String> {
    let project = read_project(project_path)?;
    let candidate = candidate.ok_or("missing candidate image path")?;
    let bitmaps = load_bitmaps(&project);
    let m = manifest::build(&project, &bitmaps);
    let bytes = std::fs::read(candidate).map_err(|e| format!("{candidate}: {e}"))?;
    let rendering =
        Bitmap::decode(&bytes).map_err(|e| format!("{candidate}: {e}"))?;

    let report = verify::verify(&m, &bitmaps, &rendering);
    for check in &report.checks {
        println!(
            "{} {} — {}",
            if check.passed { "PASS" } else { "FAIL" },
            check.label,
            check.detail
        );
    }
    for why in &report.unenforceable {
        println!("SKIP {why}");
    }
    println!("{}", report.score());
    match report.verdict() {
        Verdict::Pass => Ok(()),
        Verdict::Fail => Err(format!("{} hard invariant(s) broken", report.failed())),
        Verdict::NothingToCheck => {
            Err("nothing to check: this project records no hard invariant".into())
        }
    }
}

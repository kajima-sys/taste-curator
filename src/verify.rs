//! The verifier: `taste-manifest.json` plus a candidate rendering in, pass/fail per hard invariant
//! out.
//!
//! This is what makes the envelope falsifiable. On its own an envelope is a claim, and a claim
//! nobody can test is decoration. Every number here comes from the same functions that built the
//! envelope — `calibrate::axis_stat` measures, `calibrate::perturb` produces the accepted and
//! rejected states — so a boundary and the test of that boundary cannot drift apart.
//!
//! What a check means: the curator accepted a move of size *X* on some axis and rejected a move of
//! size *Y* (`Y > X`). A candidate passes that invariant when it moves the same axis, in the same
//! direction, by no more than *X*. The gate deliberately anchors on the tolerated step rather than
//! the rejected one, so it errs towards the curator. The rejected size is reported alongside, so a
//! reader can see how much margin the verdict had.
//!
//! Three things this refuses to do, because doing them would be worse than failing:
//!
//! - **Refuse to pass vacuously.** No checks and no invariants is [`Verdict::NothingToCheck`], not
//!   a pass.
//! - **Refuse to score an axis the reference cannot show.** If perturbing an axis does not move its
//!   own statistic by more than [`NOISE_FLOOR`], the invariant is unenforceable here and is
//!   reported as such, never counted as satisfied.
//! - **Refuse to fail on a non-monotone bracket.** If the tolerated step does not sit inside the
//!   rejected one in the perturbed direction, the reading cannot hold a candidate against a
//!   boundary and says so.

use crate::calibrate::{axis_stat, perturb};
use crate::manifest::Manifest;
use crate::model::ProbeAxis;
use crate::telemetry::Bitmap;

/// Below this, a change is indistinguishable from the measurement's own rounding: an axis whose own
/// perturbation does not move its statistic by at least this much on this reference cannot be
/// checked at all. Declared rather than learned, and stated here so a reader can argue with it.
pub const NOISE_FLOOR: f32 = 1e-3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckKind {
    /// A move past what the curator's own trials tolerated.
    HardInvariant,
    /// Closer to the foil than to the anchor on an axis the pair was defined by.
    ContrastivePair,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub kind: CheckKind,
    /// One line a person can read: what was checked, and on what.
    pub label: String,
    pub axis: ProbeAxis,
    pub passed: bool,
    /// What was measured, in the axis's own units.
    pub detail: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Fail,
    /// There was nothing to test. Not a pass.
    NothingToCheck,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub checks: Vec<Check>,
    /// Invariants that could not be tested, and why. Never counted as a pass.
    pub unenforceable: Vec<String>,
}

impl Report {
    pub fn passed(&self) -> usize {
        self.checks.iter().filter(|c| c.passed).count()
    }

    pub fn failed(&self) -> usize {
        self.checks.iter().filter(|c| !c.passed).count()
    }

    pub fn failures(&self) -> impl Iterator<Item = &Check> {
        self.checks.iter().filter(|c| !c.passed)
    }

    pub fn verdict(&self) -> Verdict {
        if self.checks.is_empty() {
            Verdict::NothingToCheck
        } else if self.failed() == 0 {
            Verdict::Pass
        } else {
            Verdict::Fail
        }
    }

    /// `passed/total checks, n unenforceable`, for a report line or a test message.
    pub fn score(&self) -> String {
        format!(
            "{}/{} checks passed, {} unenforceable",
            self.passed(),
            self.checks.len(),
            self.unenforceable.len()
        )
    }
}

/// Check `candidate` against every hard invariant and contrastive pair in `manifest`.
///
/// `anchors` supplies the pixels each invariant was measured on — the same loader the manifest was
/// built with, so a page number and an artifact id mean the same thing here.
pub fn verify(
    manifest: &Manifest,
    anchors: &dyn Fn(u32, Option<u32>) -> Option<Bitmap>,
    candidate: &Bitmap,
) -> Report {
    let mut report = Report::default();

    for invariant in &manifest.envelope.hard_invariants {
        let axis = invariant.axis;
        let Some(anchor) = anchors(invariant.artifact, invariant.page) else {
            report.unenforceable.push(format!(
                "{} on {}: the reference's pixels are not on disk, so nothing could be measured",
                axis.label(),
                invariant.artifact_name
            ));
            continue;
        };
        if invariant.boundaries.is_empty() {
            report.unenforceable.push(format!(
                "{} on {}: a flinch was recorded but no boundary was stored with it",
                axis.label(),
                invariant.artifact_name
            ));
            continue;
        }

        for boundary in &invariant.boundaries {
            let sign = boundary.direction.sign();
            let base = axis_stat(&anchor, axis);
            let rejected =
                axis_stat(&perturb(&anchor, axis, boundary.direction, boundary.broke_at), axis);
            let tolerated =
                axis_stat(&perturb(&anchor, axis, boundary.direction, boundary.allowed), axis);

            let d_rejected = (rejected - base) * sign;
            let d_tolerated = (tolerated - base) * sign;
            let d_candidate = (axis_stat(candidate, axis) - base) * sign;
            let change = axis.change_label(boundary.direction);

            if d_rejected.abs() < NOISE_FLOOR {
                report.unenforceable.push(format!(
                    "{} on {} · {change}: moving this axis changes the reference's reading by {d_rejected:+.5}, less than the measurement resolves",
                    axis.label(),
                    invariant.artifact_name
                ));
                continue;
            }
            if d_tolerated < 0.0 || d_rejected <= d_tolerated {
                report.unenforceable.push(format!(
                    "{} on {} · {change}: the tolerated step ({d_tolerated:+.4}) does not sit inside the rejected one ({d_rejected:+.4}), so there is no boundary to hold a candidate against",
                    axis.label(),
                    invariant.artifact_name
                ));
                continue;
            }

            report.checks.push(Check {
                kind: CheckKind::HardInvariant,
                label: format!("{} on {} · {change}", axis.label(), invariant.artifact_name),
                axis,
                passed: d_candidate <= d_tolerated,
                detail: format!(
                    "candidate moved {d_candidate:+.4}; the curator accepted {d_tolerated:+.4} (strength {:.2}) and rejected {d_rejected:+.4} (strength {:.2}){}",
                    boundary.allowed,
                    boundary.broke_at,
                    if boundary.confirmed {
                        ""
                    } else {
                        " — a single trial, so the accepted step is the rung below the flinch rather than one they graded"
                    }
                ),
            });
        }
    }

    for pair in &manifest.envelope.contrastive_pairs {
        if pair.axes.is_empty() {
            report.unenforceable.push(format!(
                "pair {} over {}: the two references differ by no measured amount",
                pair.anchor_name, pair.foil_name
            ));
            continue;
        }
        let (Some(anchor), Some(foil)) = (anchors(pair.anchor, None), anchors(pair.foil, None))
        else {
            report.unenforceable.push(format!(
                "pair {} over {}: a reference's pixels are not on disk",
                pair.anchor_name, pair.foil_name
            ));
            continue;
        };
        for axis in &pair.axes {
            let a = axis_stat(&anchor, *axis);
            let f = axis_stat(&foil, *axis);
            let c = axis_stat(candidate, *axis);
            if (a - f).abs() < NOISE_FLOOR {
                report.unenforceable.push(format!(
                    "pair {} over {} · {}: the two references read the same on this axis ({a:+.5})",
                    pair.anchor_name,
                    pair.foil_name,
                    axis.label()
                ));
                continue;
            }
            let to_anchor = (c - a).abs();
            let to_foil = (c - f).abs();
            report.checks.push(Check {
                kind: CheckKind::ContrastivePair,
                label: format!("{} over {} · {}", pair.anchor_name, pair.foil_name, axis.label()),
                axis: *axis,
                passed: to_anchor <= to_foil,
                detail: format!(
                    "candidate {c:+.4}; anchor {a:+.4} ({to_anchor:.4} away), foil {f:+.4} ({to_foil:.4} away)"
                ),
            });
        }
    }

    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calibrate;
    use crate::manifest;
    use crate::model::{
        ArtifactSource, FlinchVerdict, ProbeDirection, ProbeJudgment, Project,
    };
    use std::path::{Path, PathBuf};

    /// A reference with something on every axis: a uniform ground, warm and cool blocks, a dark
    /// band, a light block, and a saturated green. The ground fills the border, which is what gives
    /// the breathing reading something to move.
    fn plate(side: u32) -> Bitmap {
        let (w, h) = (side, side * 3 / 4);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for p in rgba.chunks_exact_mut(4) {
            p.copy_from_slice(&[240, 238, 232, 255]);
        }
        // Release the closure's borrow before moving the buffer out.
        let plate = {
            let mut fill = |x0: f32, y0: f32, x1: f32, y1: f32, c: [u8; 4]| {
                let (px0, py0) = ((x0 * w as f32) as u32, (y0 * h as f32) as u32);
                let (px1, py1) = ((x1 * w as f32) as u32, (y1 * h as f32) as u32);
                for y in py0..py1.min(h) {
                    for x in px0..px1.min(w) {
                        let i = ((y * w + x) * 4) as usize;
                        rgba[i..i + 4].copy_from_slice(&c);
                    }
                }
            };
            fill(0.06, 0.08, 0.44, 0.34, [30, 62, 88, 255]);
            fill(0.52, 0.08, 0.94, 0.34, [176, 92, 44, 255]);
            fill(0.06, 0.40, 0.94, 0.60, [22, 22, 26, 255]);
            fill(0.06, 0.66, 0.44, 0.92, [236, 232, 220, 255]);
            fill(0.52, 0.66, 0.94, 0.92, [104, 148, 112, 255]);
            Bitmap::from_rgba8(w, h, rgba)
        };
        plate
    }

    /// One artifact with a confirmed bracket on `axis`: accepted at 0.35, rejected at 0.65.
    fn judged(axis: ProbeAxis) -> Project {
        let mut p = Project { name: "verifier fixture".into(), ..Project::default() };
        let id = p.add_artifact(
            "plate.png".into(),
            ArtifactSource::Image { path: "plate.png".into(), width: 400, height: 300 },
        );
        for (strength, verdict) in
            [(0.35f32, FlinchVerdict::StillHasIt), (0.65, FlinchVerdict::LostIt)]
        {
            p.record_probe(ProbeJudgment {
                artifact: id,
                page: None,
                axis,
                direction: ProbeDirection::Negative,
                strength,
                verdict,
                note: String::new(),
                at_ms: 0,
            });
        }
        p
    }

    fn manifest_for(project: &Project, bitmap: &Bitmap) -> Manifest {
        manifest::build(project, &|_, _| Some(bitmap.clone()))
    }

    fn boundary_of(m: &Manifest) -> crate::calibrate::InvariantBoundary {
        m.envelope.hard_invariants[0].boundaries[0].clone()
    }

    #[test]
    fn the_reference_itself_passes_every_check_it_produced() {
        let bitmap = plate(400);
        let mut enforceable = 0usize;
        for axis in ProbeAxis::ALL {
            let m = manifest_for(&judged(axis), &bitmap);
            assert_eq!(m.envelope.hard_invariants.len(), 1, "{axis:?} produced an invariant");
            let report = verify(&m, &|_, _| Some(bitmap.clone()), &bitmap);

            // The reference the curator accepted must pass whatever check could be built from it.
            assert_eq!(report.failed(), 0, "{axis:?} failed its own reference: {}", report.score());

            if report.checks.is_empty() {
                // Some axes cannot move on every picture — a grey image has no chroma to lose.
                // That must be reported, never quietly scored as a pass.
                assert_eq!(report.unenforceable.len(), 1, "{axis:?}: {}", report.score());
                assert_eq!(report.verdict(), Verdict::NothingToCheck, "{axis:?}");
            } else {
                enforceable += 1;
                assert_eq!(report.verdict(), Verdict::Pass, "{axis:?}: {}", report.score());
            }
        }
        assert!(
            enforceable >= 4,
            "the fixture has to be a reference on most axes or it proves nothing: {enforceable}/6"
        );
    }

    #[test]
    fn the_state_the_curator_rejected_fails_its_own_check() {
        let bitmap = plate(400);
        let mut checked = 0usize;
        for axis in ProbeAxis::ALL {
            let m = manifest_for(&judged(axis), &bitmap);
            let boundary = boundary_of(&m);
            let rejected = calibrate::perturb(&bitmap, axis, boundary.direction, boundary.broke_at);
            let report = verify(&m, &|_, _| Some(bitmap.clone()), &rejected);
            if report.checks.is_empty() {
                continue;
            }
            checked += 1;
            assert_eq!(report.failed(), 1, "{axis:?}: {}", report.score());
            assert_eq!(report.verdict(), Verdict::Fail, "{axis:?}");
            assert_eq!(report.checks[0].axis, axis);
            assert_eq!(report.checks[0].kind, CheckKind::HardInvariant);
        }
        assert!(
            checked >= 4,
            "the rejected state of most axes has to fail, or the gate is vacuous: {checked}/6"
        );
    }

    #[test]
    fn a_candidate_inside_the_tolerated_step_passes() {
        let bitmap = plate(400);
        let axis = ProbeAxis::Warmth;
        let m = manifest_for(&judged(axis), &bitmap);
        let boundary = boundary_of(&m);
        let tolerated = calibrate::perturb(&bitmap, axis, boundary.direction, boundary.allowed);
        let report = verify(&m, &|_, _| Some(bitmap.clone()), &tolerated);
        assert_eq!(report.verdict(), Verdict::Pass, "{}", report.score());
        // And the boundary really is between the two: the rejected step was not tolerated.
        assert!(boundary.allowed < boundary.broke_at);
    }

    #[test]
    fn breaking_one_axis_does_not_fail_the_others() {
        // Warmth shifts OKLab a and b; lightness shifts L. A candidate that moves only L is
        // outside the lightness boundary and inside the warmth one.
        let bitmap = plate(400);
        let mut p = Project::default();
        let id = p.add_artifact(
            "plate.png".into(),
            ArtifactSource::Image { path: "plate.png".into(), width: 400, height: 300 },
        );
        for axis in [ProbeAxis::Warmth, ProbeAxis::Lightness] {
            for (strength, verdict) in
                [(0.35f32, FlinchVerdict::StillHasIt), (0.65, FlinchVerdict::LostIt)]
            {
                p.record_probe(ProbeJudgment {
                    artifact: id,
                    page: None,
                    axis,
                    direction: ProbeDirection::Negative,
                    strength,
                    verdict,
                    note: String::new(),
                    at_ms: 0,
                });
            }
        }
        let m = manifest_for(&p, &bitmap);
        assert_eq!(m.envelope.hard_invariants.len(), 2);

        let moved = calibrate::perturb(&bitmap, ProbeAxis::Lightness, ProbeDirection::Negative, 0.65);
        let report = verify(&m, &|_, _| Some(bitmap.clone()), &moved);

        let lightness =
            report.checks.iter().find(|c| c.axis == ProbeAxis::Lightness).expect("lightness");
        assert!(!lightness.passed, "the axis that moved must fail: {}", lightness.detail);

        // Warmth's own reading is untouched by a lightness shift, so it must not be dragged along.
        if let Some(warmth) = report.checks.iter().find(|c| c.axis == ProbeAxis::Warmth) {
            assert!(
                warmth.passed,
                "an axis the candidate did not move must not fail with it: {}",
                warmth.detail
            );
        }
        assert_eq!(report.failed(), 1, "{}", report.score());
    }

    #[test]
    fn the_report_is_deterministic() {
        let bitmap = plate(400);
        let m = manifest_for(&judged(ProbeAxis::Warmth), &bitmap);
        let candidate =
            calibrate::perturb(&bitmap, ProbeAxis::Warmth, ProbeDirection::Negative, 0.5);
        let a = verify(&m, &|_, _| Some(bitmap.clone()), &candidate);
        let b = verify(&m, &|_, _| Some(bitmap.clone()), &candidate);
        assert_eq!(a, b, "same inputs, same report");
    }

    #[test]
    fn a_manifest_with_nothing_to_check_says_so_rather_than_passing() {
        let bitmap = plate(200);
        let empty = Project::default();
        let m = manifest_for(&empty, &bitmap);
        let report = verify(&m, &|_, _| Some(bitmap.clone()), &bitmap);
        assert_eq!(report.checks.len(), 0);
        assert_eq!(report.verdict(), Verdict::NothingToCheck, "an empty envelope tests nothing");
    }

    #[test]
    fn an_axis_the_reference_cannot_show_is_reported_not_passed() {
        // A perfectly neutral reference has no chroma to move: perturbing chroma changes its own
        // reading by nothing, so a chroma invariant on it cannot be tested at all.
        let grey = Bitmap::from_rgba8(
            200,
            150,
            [128u8, 128, 128, 255].iter().copied().cycle().take(200 * 150 * 4).collect(),
        );
        let m = manifest_for(&judged(ProbeAxis::Chroma), &grey);
        assert_eq!(m.envelope.hard_invariants.len(), 1, "the flinch is still recorded");
        let report = verify(&m, &|_, _| Some(grey.clone()), &grey);
        assert_eq!(report.checks.len(), 0, "nothing was scored");
        assert_eq!(report.unenforceable.len(), 1, "{:?}", report.unenforceable);
        assert_eq!(report.verdict(), Verdict::NothingToCheck);
    }

    #[test]
    fn a_reference_that_is_not_on_disk_is_unenforceable_not_a_pass() {
        let bitmap = plate(200);
        let m = manifest_for(&judged(ProbeAxis::Warmth), &bitmap);
        let report = verify(&m, &|_, _| None, &bitmap);
        assert_eq!(report.checks.len(), 0);
        assert_eq!(report.unenforceable.len(), 1);
        assert_eq!(report.verdict(), Verdict::NothingToCheck);
    }

    // ---- the golden test on the shipped sample -------------------------------------------------

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
    }

    fn seed_project() -> Project {
        let text = std::fs::read_to_string(root().join("seed/project.json"))
            .expect("seed/project.json is committed");
        serde_json::from_str(&text).expect("seed/project.json parses")
    }

    /// The sample's own pixels, from the paths the sample names. Pages are not modelled here: the
    /// seed's calibrated artifact is a single image.
    fn seed_bitmaps(project: &Project) -> impl Fn(u32, Option<u32>) -> Option<Bitmap> + '_ {
        move |id, _page| {
            let artifact = project.artifact(id)?;
            match &artifact.source {
                ArtifactSource::Image { path, .. } => {
                    Bitmap::decode(&std::fs::read(root().join(path)).ok()?).ok()
                }
                _ => None,
            }
        }
    }

    #[test]
    fn the_seed_project_passes_against_its_own_anchor() {
        let project = seed_project();
        let load = seed_bitmaps(&project);
        let m = manifest::build(&project, &load);
        let calibrated: Vec<ProbeAxis> =
            m.envelope.hard_invariants.iter().map(|h| h.axis).collect();
        assert!(
            m.envelope.hard_invariants.len() >= 2,
            "the sample flinched on two axes: {calibrated:?}"
        );

        let anchor = load(1, None).expect("seed/artifacts/dashboard.png decodes");
        let report = verify(&m, &load, &anchor);
        let failures: Vec<String> =
            report.failures().map(|c| format!("{}: {}", c.label, c.detail)).collect();
        assert!(!report.checks.is_empty(), "and there were checks to pass: {}", report.score());
        assert_eq!(report.verdict(), Verdict::Pass, "{failures:?}");
    }

    #[test]
    fn the_state_the_seed_curator_rejected_fails_verification() {
        let project = seed_project();
        let load = seed_bitmaps(&project);
        let m = manifest::build(&project, &load);
        let anchor = load(1, None).expect("seed/artifacts/dashboard.png decodes");

        let warmth = m
            .envelope
            .hard_invariants
            .iter()
            .find(|h| h.axis == ProbeAxis::Warmth)
            .expect("the sample flinched on temperature");
        let boundary = warmth.boundaries.first().expect("with a stored boundary");
        let rejected =
            calibrate::perturb(&anchor, ProbeAxis::Warmth, boundary.direction, boundary.broke_at);

        let report = verify(&m, &load, &rejected);
        assert_eq!(report.verdict(), Verdict::Fail, "{}", report.score());
        assert!(
            report.failures().any(|c| c.axis == ProbeAxis::Warmth),
            "the state the curator flinched at is what fails: {}",
            report.score()
        );
    }

    #[test]
    fn the_seed_manifest_still_reads_a_file_written_before_trial_history() {
        let project = seed_project();
        assert_eq!(project.probes.len(), 4, "the sample carries four judgments");
        assert!(
            project.probes.iter().all(|p| p.at_ms == 0 && p.page.is_none()),
            "an older file has neither a timestamp nor a page, and that is not an error"
        );
    }
}

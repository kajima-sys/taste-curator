//! Active Counterfactual Calibration ("Perturb Until They Flinch") and the Empirical Acceptance
//! Envelope.
//!
//! Instead of asking a non-designer to name design concepts or trusting raw pixel dumps of a
//! bounding box, we hold a reference steady, perturb one perceptual axis at a time, and record
//! whether the curator flinches (`LostIt`), accepts (`StillHasIt`), or skips (`DontCare`).
//!
//! From those trials we derive an `Envelope`:
//! - `thresholds`: per axis and direction, the bracket between the loudest step the curator
//!   accepted and the gentlest step they rejected.
//! - `hard_invariants`: axes with a flinch, carrying the boundary as numbers rather than as a
//!   direction word, plus only the anchor measurement relevant to that axis.
//! - `verified_tolerances`: axes searched without a flinch — explicitly free variables, and marked
//!   unconfirmed when the search never reached the top of the ladder.
//! - `boundary_counterexamples`: concrete rejected perturbation states.
//! - `contrastive_pairs`: "This, not that" pairs, with the axes the references differ on.
//!
//! Three properties hold this together, and each has a gate:
//!
//! 1. **A strength is the same disturbance at any resolution.** Every perturbation is expressed in
//!    units of the reference — OKLab deltas, ratios, fractions of the frame, a blur radius as a
//!    fraction of the long side — so the same picture judged at two pixel densities gets the same
//!    verdict (`the_same_verdict_reproduces_at_two_resolutions`).
//! 2. **A threshold is a bracket over trials, not one press.** Trials accumulate with the strength
//!    they were made at, and a boundary is only *confirmed* when both sides were actually reached
//!    (`a_confirmed_bracket_needs_both_sides_reached`, `a_single_press_cannot_call_an_axis_verified`).
//! 3. **The boundary and the test of the boundary are one function.** `axis_stat` is what the
//!    envelope reports and what `crate::verify` re-measures a candidate against, so they cannot
//!    drift apart.

use serde::{Deserialize, Serialize};

use crate::model::{FlinchVerdict, NormRect, ProbeAxis, ProbeDirection, ProbeJudgment, Project};
use crate::telemetry::{
    self, oklab_from_srgb, oklch_from_oklab, srgb_from_oklab, srgb_from_oklch, Bitmap, Oklab,
    Oklch,
};

/// The rungs a probe climbs, gentlest first. Three is enough to bracket a boundary from either side
/// while keeping a full six-axis calibration to a few dozen presses.
pub const STRENGTH_RUNGS: [f32; 3] = [0.35, 0.65, 1.0];

/// The first rung every axis is tested at, in both directions. It is the middle of the ladder, so
/// one answer is always refinable in either direction.
pub const DEFAULT_STRENGTH: f32 = 0.65;

/// How wide the crispness blur is, as a fraction of the reference's long side.
///
/// Relative, not in pixels: an absolute radius made "soften the edges" a different disturbance on
/// every image, and made the crispness reading incomparable with the boundary derived from it.
pub const RELATIVE_BLUR: f32 = 0.01;

/// The longest side a judgment is made at. Perturbations are scale-invariant, so a very large
/// reference can be judged at a bounded size and measured identically; above this, holding the
/// reference and its perturbed twin both natively stops being free.
pub const JUDGE_MAX_SIDE: u32 = 1400;

/// The side the side-by-side cards are drawn at. Display only: nothing is judged here.
pub const PREVIEW_SIDE: u32 = 440;

/// Summary state of one axis on one artifact during calibration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AxisStatus {
    Untested,
    Partial,
    HardInvariant,
    Tolerance,
}

/// The numeric boundary on one direction of one axis: what the curator accepted and what they
/// rejected, as strengths on the same ladder the probes used.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InvariantBoundary {
    pub direction: ProbeDirection,
    /// The loudest strength actually tested and accepted on this direction, when one was.
    pub held_at: Option<f32>,
    /// The gentlest strength actually tested and rejected.
    pub broke_at: f32,
    /// The strength a candidate is held to: the accepted step when it was graded, else the rung
    /// just under the flinch. Stored so the PDF, the manifest and the verifier print one number.
    pub allowed: f32,
    /// Both ends of the bracket were reached, so `allowed` is something the curator answered rather
    /// than something the app inferred.
    pub confirmed: bool,
}

/// An axis where perturbing the reference caused the curator to flinch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HardInvariant {
    pub axis: ProbeAxis,
    pub artifact: u32,
    /// The page the judgments were made on; `None` is the first page.
    #[serde(default)]
    pub page: Option<u32>,
    pub artifact_name: String,
    /// Human-readable description of what broke, with the strength it broke at.
    pub flinch_boundaries: Vec<String>,
    /// What held when pushed the other way, if tested and accepted.
    pub passing_directions: Vec<String>,
    /// Measurement taken from the anchor ONLY for this axis (never unrelated pixel dumps).
    pub measured_anchor: String,
    /// The same boundaries as numbers, for a machine to hold a candidate against.
    #[serde(default)]
    pub boundaries: Vec<InvariantBoundary>,
}

/// An axis the curator tested and did not flinch on: explicitly free to adapt.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VerifiedTolerance {
    pub axis: ProbeAxis,
    pub artifact: u32,
    pub artifact_name: String,
    pub reason: String,
    /// The loudest strength that actually held, when the search reached it.
    #[serde(default)]
    pub searched_to: Option<f32>,
    /// The search reached the top of the ladder, so "free to adapt" rests on a bracketed search
    /// rather than on the single step that happened to be tried.
    #[serde(default)]
    pub confirmed: bool,
}

/// A concrete rejected counterfactual state sitting just outside the curator's taste.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoundaryCounterexample {
    pub artifact: u32,
    pub artifact_name: String,
    pub axis: ProbeAxis,
    pub direction: ProbeDirection,
    pub strength: f32,
    pub change: String,
    #[serde(default)]
    pub note: String,
}

/// A "This, not that" boundary rule between an anchor artifact and a foil artifact.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContrastiveRule {
    pub id: u32,
    pub anchor: u32,
    pub anchor_name: String,
    pub foil: u32,
    pub foil_name: String,
    pub note: String,
    /// Automatic plain-language visual delta between the two references.
    pub measured_delta: String,
    /// The axes that delta is made of, so a candidate can be checked against them instead of
    /// against a sentence.
    #[serde(default)]
    pub axes: Vec<ProbeAxis>,
}

/// What the curator's trials prove about one axis, in one direction, on one reference.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AxisThreshold {
    pub artifact: u32,
    pub artifact_name: String,
    pub axis: ProbeAxis,
    pub direction: ProbeDirection,
    /// The loudest strength that was tested and accepted, if any was.
    pub held_at: Option<f32>,
    /// The gentlest strength that was tested and rejected, if any was.
    pub broke_at: Option<f32>,
    /// The curator declined the axis outright.
    pub dont_care: bool,
    /// Trials behind this reading.
    pub trials: usize,
    /// Trials at one strength gave opposite answers, or the bracket runs backwards. The axis is not
    /// stable for this person on this reference, and nothing may present it as settled.
    pub contested: bool,
    /// Both ends of the bracket were reached, or the ladder was searched to one of its ends.
    pub confirmed: bool,
}

/// The Empirical Acceptance Envelope: what a cold builder agent actually needs to transfer taste
/// without forced guesses or incidental over-copying.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    pub target: String,
    /// Every bracket the trials produced, including unconfirmed ones, so a reader can see what was
    /// actually searched rather than only what came out settled.
    #[serde(default)]
    pub thresholds: Vec<AxisThreshold>,
    pub hard_invariants: Vec<HardInvariant>,
    pub verified_tolerances: Vec<VerifiedTolerance>,
    pub boundary_counterexamples: Vec<BoundaryCounterexample>,
    pub contrastive_pairs: Vec<ContrastiveRule>,
}

impl Envelope {
    pub fn is_empty(&self) -> bool {
        self.hard_invariants.is_empty()
            && self.verified_tolerances.is_empty()
            && self.boundary_counterexamples.is_empty()
            && self.contrastive_pairs.is_empty()
    }
}

// ---- scale ------------------------------------------------------------------------------------

/// Box-average downscale to fit within `max_side`. Averaging, not decimation: a decimated copy of a
/// soft reference aliases back into looking crisp, which is the opposite of the judgement the
/// side-by-side cards are asking for.
pub fn downscale_average(source: &Bitmap, max_side: u32) -> Bitmap {
    let max_side = max_side.max(16);
    if source.width <= max_side && source.height <= max_side {
        return source.clone();
    }
    let scale = (max_side as f32 / source.width.max(source.height) as f32).min(1.0);
    let w = ((source.width as f32 * scale).round() as u32).max(1);
    let h = ((source.height as f32 * scale).round() as u32).max(1);
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        let sy0 = (y as f32 * source.height as f32 / h as f32).floor() as u32;
        let sy1 = (((y + 1) as f32 * source.height as f32 / h as f32).ceil() as u32)
            .clamp(sy0 + 1, source.height);
        for x in 0..w {
            let sx0 = (x as f32 * source.width as f32 / w as f32).floor() as u32;
            let sx1 = (((x + 1) as f32 * source.width as f32 / w as f32).ceil() as u32)
                .clamp(sx0 + 1, source.width);
            let mut acc = [0u32; 4];
            let mut n = 0u32;
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    let i = ((sy * source.width + sx) * 4) as usize;
                    for c in 0..4 {
                        acc[c] += source.rgba[i + c] as u32;
                    }
                    n += 1;
                }
            }
            let n = n.max(1);
            let di = ((y * w + x) * 4) as usize;
            for c in 0..4 {
                out[di + c] = (acc[c] / n) as u8;
            }
        }
    }
    Bitmap::from_rgba8(w, h, out)
}

/// The pixels the two side-by-side cards are drawn from. **Display only** — a judgment is never
/// read off this, because a resample is a perturbation of its own and would contaminate whichever
/// axis it happened to move.
pub fn preview_bitmap(source: &Bitmap, max_side: u32) -> Bitmap {
    downscale_average(source, max_side)
}

/// The pixels a judgment is made on: the reference at its own resolution, or — because every
/// perturbation is scale-invariant — at a bounded size for a very large one.
pub fn judge_bitmap(source: &Bitmap) -> Bitmap {
    downscale_average(source, JUDGE_MAX_SIDE)
}

// ---- perturbations ----------------------------------------------------------------------------

/// Apply one controlled single-axis counterfactual perturbation to `source`.
pub fn perturb(
    source: &Bitmap,
    axis: ProbeAxis,
    direction: ProbeDirection,
    strength: f32,
) -> Bitmap {
    let s = strength.clamp(0.05, 1.0) * direction.sign();
    match axis {
        ProbeAxis::Warmth => perturb_warmth(source, s),
        ProbeAxis::Contrast => perturb_contrast(source, s),
        ProbeAxis::Chroma => perturb_chroma(source, s),
        ProbeAxis::Lightness => perturb_lightness(source, s),
        ProbeAxis::Crispness => perturb_crispness(source, s),
        ProbeAxis::Breathing => perturb_breathing(source, s),
    }
}

fn perturb_warmth(source: &Bitmap, signed_s: f32) -> Bitmap {
    // Shift OKLab a/b warmer (+a, +b) or cooler (-a, -b) while preserving lightness L.
    let da = 0.022 * signed_s;
    let db = 0.055 * signed_s;
    map_pixels(source, |rgba| {
        let mut lab = oklab_from_srgb(rgba);
        lab.a += da;
        lab.b += db;
        let out = srgb_from_oklab(lab);
        [out[0], out[1], out[2], rgba[3]]
    })
}

fn perturb_contrast(source: &Bitmap, signed_s: f32) -> Bitmap {
    let mean_l = mean_lightness(source);
    // Negative compresses toward mean_l (0.45x at -1.0); Positive expands (1.55x at +1.0).
    let factor = (1.0 + 0.58 * signed_s).clamp(0.35, 1.85);
    map_pixels(source, |rgba| {
        let mut lab = oklab_from_srgb(rgba);
        lab.l = (mean_l + (lab.l - mean_l) * factor).clamp(0.0, 1.0);
        let out = srgb_from_oklab(lab);
        [out[0], out[1], out[2], rgba[3]]
    })
}

fn perturb_chroma(source: &Bitmap, signed_s: f32) -> Bitmap {
    let scale = (1.0 + 0.90 * signed_s).max(0.05);
    map_pixels(source, |rgba| {
        let lch = oklch_from_oklab(oklab_from_srgb(rgba));
        let out = srgb_from_oklch(Oklch {
            l: lch.l,
            c: (lch.c * scale).min(0.42),
            h: lch.h,
        });
        [out[0], out[1], out[2], rgba[3]]
    })
}

fn perturb_lightness(source: &Bitmap, signed_s: f32) -> Bitmap {
    let dl = 0.16 * signed_s;
    map_pixels(source, |rgba| {
        let mut lab = oklab_from_srgb(rgba);
        lab.l = (lab.l + dl).clamp(0.0, 1.0);
        let out = srgb_from_oklab(lab);
        [out[0], out[1], out[2], rgba[3]]
    })
}

/// The blur radius a given strength applies, in pixels: [`RELATIVE_BLUR`] of the long side, scaled
/// by the strength so a louder step is a wider blur. The statistic that reads crispness uses the
/// same function at strength 1.0, so the perturbation and the measurement share one scale.
pub fn blur_radius(source: &Bitmap, strength: f32) -> i32 {
    let long = source.width.max(source.height) as f32;
    ((long * RELATIVE_BLUR * (0.5 + strength.clamp(0.0, 1.0))).round() as i32).max(1)
}

fn perturb_crispness(source: &Bitmap, signed_s: f32) -> Bitmap {
    let radius = blur_radius(source, signed_s.abs());
    let blurred = box_blur(source, radius);
    if signed_s < 0.0 {
        return blurred;
    }
    // Unsharp mask: original + amount * (original - blurred).
    let amount = 1.6 * signed_s;
    let mut out = source.rgba.clone();
    for i in (0..out.len()).step_by(4) {
        for c in 0..3 {
            let orig = source.rgba[i + c] as f32;
            let blur = blurred.rgba[i + c] as f32;
            let v = (orig + amount * (orig - blur)).round().clamp(0.0, 255.0) as u8;
            out[i + c] = v;
        }
    }
    Bitmap::from_rgba8(source.width, source.height, out)
}

/// More room around the reference, or less. Both directions are fractions of the frame, so the same
/// strength is the same crop at any resolution.
fn perturb_breathing(source: &Bitmap, signed_s: f32) -> Bitmap {
    let (w, h) = (source.width, source.height);
    if w < 8 || h < 8 {
        return source.clone();
    }
    let frac = (0.16 * signed_s.abs()).clamp(0.04, 0.22);
    if signed_s > 0.0 {
        // More outer room: frame the scaled-down reference in its dominant edge colour.
        let bg = edge_fill_color(source);
        let mut out = vec![0u8; (w * h * 4) as usize];
        for p in out.chunks_exact_mut(4) {
            p.copy_from_slice(&bg);
        }
        let pad_x = ((w as f32 * frac).round() as u32).min(w / 3);
        let pad_y = ((h as f32 * frac).round() as u32).min(h / 3);
        let inner_w = (w - pad_x * 2).max(1);
        let inner_h = (h - pad_y * 2).max(1);
        for y in 0..inner_h {
            let sy = ((y as f32 + 0.5) * h as f32 / inner_h as f32)
                .floor()
                .clamp(0.0, (h - 1) as f32) as u32;
            for x in 0..inner_w {
                let sx = ((x as f32 + 0.5) * w as f32 / inner_w as f32)
                    .floor()
                    .clamp(0.0, (w - 1) as f32) as u32;
                let si = ((sy * w + sx) * 4) as usize;
                let di = (((y + pad_y) * w + (x + pad_x)) * 4) as usize;
                out[di..di + 4].copy_from_slice(&source.rgba[si..si + 4]);
            }
        }
        Bitmap::from_rgba8(w, h, out)
    } else {
        // Tighter / cramped: crop inward and scale back up.
        let crop_x = ((w as f32 * frac).round() as u32).min(w / 3);
        let crop_y = ((h as f32 * frac).round() as u32).min(h / 3);
        let inner_w = (w - crop_x * 2).max(1);
        let inner_h = (h - crop_y * 2).max(1);
        let mut out = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            let sy = crop_y
                + ((y as f32 + 0.5) * inner_h as f32 / h as f32)
                    .floor()
                    .clamp(0.0, (inner_h - 1) as f32) as u32;
            for x in 0..w {
                let sx = crop_x
                    + ((x as f32 + 0.5) * inner_w as f32 / w as f32)
                        .floor()
                        .clamp(0.0, (inner_w - 1) as f32) as u32;
                let si = ((sy * w + sx) * 4) as usize;
                let di = ((y * w + x) * 4) as usize;
                out[di..di + 4].copy_from_slice(&source.rgba[si..si + 4]);
            }
        }
        Bitmap::from_rgba8(w, h, out)
    }
}

fn edge_fill_color(b: &Bitmap) -> [u8; 4] {
    let mut sum = [0u64; 3];
    let mut count = 0u64;
    for x in 0..b.width {
        for y in [0, b.height.saturating_sub(1)] {
            let i = ((y * b.width + x) * 4) as usize;
            sum[0] += b.rgba[i] as u64;
            sum[1] += b.rgba[i + 1] as u64;
            sum[2] += b.rgba[i + 2] as u64;
            count += 1;
        }
    }
    if count == 0 {
        return [240, 240, 240, 255];
    }
    [(sum[0] / count) as u8, (sum[1] / count) as u8, (sum[2] / count) as u8, 255]
}

/// A box blur at `radius` pixels, clamped at the edges. The window sum is carried from one output
/// pixel to the next, so the cost does not grow with the radius — which matters now that the radius
/// is relative to the reference and can reach twenty-odd pixels on a large one.
fn box_blur(source: &Bitmap, radius: i32) -> Bitmap {
    let r = radius.max(0) as usize;
    let (w, h) = (source.width as usize, source.height as usize);
    if r == 0 || w == 0 || h == 0 {
        return source.clone();
    }
    let span = r * 2 + 1;
    let span_u = span as u32;

    // Horizontal pass, one row at a time. The padded copy repeats the edge pixel, which is exactly
    // what the clamped window did before, so the result is unchanged.
    let mut tmp = vec![0u8; source.rgba.len()];
    let mut row = vec![[0u32; 4]; w + span];
    for y in 0..h {
        let base = y * w * 4;
        for (i, slot) in row.iter_mut().enumerate() {
            let sx = (i as isize - r as isize).clamp(0, w as isize - 1) as usize;
            for c in 0..4 {
                slot[c] = source.rgba[base + sx * 4 + c] as u32;
            }
        }
        let mut acc = [0u32; 4];
        for item in row.iter().take(span) {
            for c in 0..4 {
                acc[c] += item[c];
            }
        }
        for x in 0..w {
            let di = base + x * 4;
            for c in 0..4 {
                tmp[di + c] = (acc[c] / span_u) as u8;
            }
            for c in 0..4 {
                acc[c] -= row[x][c];
                acc[c] += row[x + span][c];
            }
        }
    }

    // Vertical pass, one column at a time.
    let mut out = vec![0u8; source.rgba.len()];
    let mut col = vec![[0u32; 4]; h + span];
    for x in 0..w {
        for (i, slot) in col.iter_mut().enumerate() {
            let sy = (i as isize - r as isize).clamp(0, h as isize - 1) as usize;
            for c in 0..4 {
                slot[c] = tmp[(sy * w + x) * 4 + c] as u32;
            }
        }
        let mut acc = [0u32; 4];
        for item in col.iter().take(span) {
            for c in 0..4 {
                acc[c] += item[c];
            }
        }
        for y in 0..h {
            let di = (y * w + x) * 4;
            for c in 0..4 {
                out[di + c] = (acc[c] / span_u) as u8;
            }
            for c in 0..4 {
                acc[c] -= col[y][c];
                acc[c] += col[y + span][c];
            }
        }
    }
    Bitmap::from_rgba8(source.width, source.height, out)
}

fn map_pixels(source: &Bitmap, f: impl Fn([f32; 4]) -> [f32; 4]) -> Bitmap {
    let mut out = vec![0u8; source.rgba.len()];
    for i in (0..source.rgba.len()).step_by(4) {
        let p = [
            source.rgba[i] as f32 / 255.0,
            source.rgba[i + 1] as f32 / 255.0,
            source.rgba[i + 2] as f32 / 255.0,
            source.rgba[i + 3] as f32 / 255.0,
        ];
        let q = f(p);
        out[i] = (q[0].clamp(0.0, 1.0) * 255.0).round() as u8;
        out[i + 1] = (q[1].clamp(0.0, 1.0) * 255.0).round() as u8;
        out[i + 2] = (q[2].clamp(0.0, 1.0) * 255.0).round() as u8;
        out[i + 3] = (q[3].clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    Bitmap::from_rgba8(source.width, source.height, out)
}

fn luma(c: [f32; 4]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn mean_lightness(b: &Bitmap) -> f32 {
    let total = (b.width * b.height) as usize;
    if total == 0 {
        return 0.5;
    }
    let step = (total / 4096).max(1);
    let mut sum = 0.0f64;
    let mut n = 0usize;
    for idx in (0..total).step_by(step) {
        let i = idx * 4;
        let lab = oklab_from_srgb([
            b.rgba[i] as f32 / 255.0,
            b.rgba[i + 1] as f32 / 255.0,
            b.rgba[i + 2] as f32 / 255.0,
            1.0,
        ]);
        sum += lab.l as f64;
        n += 1;
    }
    (sum / n.max(1) as f64) as f32
}

fn percentile(values: &[f32], q: f32) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted: Vec<f32> = values.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let idx = ((sorted.len() - 1) as f32 * q.clamp(0.0, 1.0)).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

/// How much detail the reference carries at [`blur_radius`]'s scale: the mean absolute difference
/// between a pixel and the local mean over that window. A box blur at the same scale drives it
/// down, an unsharp mask drives it up, and because the window is a fraction of the reference the
/// number means the same thing at any pixel density.
fn high_pass_energy(b: &Bitmap) -> f32 {
    if b.width == 0 || b.height == 0 {
        return 0.0;
    }
    let r = blur_radius(b, 1.0) as u32;
    // The window has to fit inside the reference, or the "local mean" is not local.
    if b.width <= r * 2 || b.height <= r * 2 {
        return 0.0;
    }
    let usable = ((b.width - r * 2) as u64) * ((b.height - r * 2) as u64);
    // About 512 windows, whatever the reference's size: this runs on every axis reading, and
    // `build_envelope` runs on every frame of the calibration view.
    let step = ((usable / 512).max(1)) as u32;
    let (mut sum, mut n) = (0.0f64, 0usize);
    let mut y = r;
    while y + r < b.height {
        let mut x = r;
        while x + r < b.width {
            let mut acc = 0.0f32;
            for dy in -(r as i32)..=(r as i32) {
                for dx in -(r as i32)..=(r as i32) {
                    acc += luma(b.pixel((x as i32 + dx) as u32, (y as i32 + dy) as u32));
                }
            }
            let count = ((r * 2 + 1) * (r * 2 + 1)) as f32;
            sum += (luma(b.pixel(x, y)) - acc / count).abs() as f64;
            n += 1;
            x += step + r * 2;
        }
        y += step + r * 2;
    }
    (sum / n.max(1) as f64) as f32
}

/// Summary statistics for targeted anchor measurement (only exposed when an axis flinches).
struct AnchorStats {
    mean_l: f32,
    mean_a: f32,
    mean_b: f32,
    mean_c: f32,
    /// p95 − p05 of OKLab lightness: how much light-to-dark range the reference carries. The
    /// contrast perturbation scales exactly this, so a boundary and its check share a scale.
    lightness_spread: f32,
    /// Detail at [`RELATIVE_BLUR`]'s scale.
    high_pass: f32,
    /// Share of pixels matching the outer edge fill colour (the ground a reference sits on).
    border_share: f32,
    contrast_ratio: Option<f32>,
}

/// Everything the axis readings need, without the colour clustering: cheap enough to call per frame
/// and per verification check.
fn anchor_stats(b: &Bitmap) -> AnchorStats {
    let total = (b.width * b.height) as usize;
    let step = (total / 4096).max(1);
    let (mut l, mut a, mut bb, mut c) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let mut ls: Vec<f32> = Vec::new();
    let mut n = 0usize;
    for idx in (0..total).step_by(step) {
        let i = idx * 4;
        let lab: Oklab = oklab_from_srgb([
            b.rgba[i] as f32 / 255.0,
            b.rgba[i + 1] as f32 / 255.0,
            b.rgba[i + 2] as f32 / 255.0,
            1.0,
        ]);
        l += lab.l as f64;
        a += lab.a as f64;
        bb += lab.b as f64;
        c += (lab.a * lab.a + lab.b * lab.b).sqrt() as f64;
        ls.push(lab.l);
        n += 1;
    }
    let nf = n.max(1) as f64;

    // Share of pixels matching the outer edge fill colour (proxy for breathing / ground).
    let edge = edge_fill_color(b);
    let mut bg_hits = 0usize;
    let mut bg_n = 0usize;
    for idx in (0..total).step_by(step) {
        let i = idx * 4;
        let d = (b.rgba[i] as i32 - edge[0] as i32).abs()
            + (b.rgba[i + 1] as i32 - edge[1] as i32).abs()
            + (b.rgba[i + 2] as i32 - edge[2] as i32).abs();
        if d < 36 {
            bg_hits += 1;
        }
        bg_n += 1;
    }

    AnchorStats {
        mean_l: (l / nf) as f32,
        mean_a: (a / nf) as f32,
        mean_b: (bb / nf) as f32,
        mean_c: (c / nf) as f32,
        lightness_spread: (percentile(&ls, 0.95) - percentile(&ls, 0.05)).max(0.0),
        high_pass: high_pass_energy(b),
        border_share: bg_hits as f32 / bg_n.max(1) as f32,
        contrast_ratio: None,
    }
}

fn measure_anchor(b: &Bitmap) -> AnchorStats {
    let mut stats = anchor_stats(b);
    let full = NormRect::new(0.0, 0.0, 1.0, 1.0);
    let clusters = telemetry::dominant_clusters(b, &full, 4);
    stats.contrast_ratio = telemetry::contrast_reading(&clusters).map(|r| r.ratio);
    stats
}

/// The one number per axis that both the envelope and the verifier read.
///
/// Keeping it in one place is the point: the boundary a tolerance is derived from and the test a
/// candidate is held to are the same function of the same pixels, so they cannot drift apart.
pub fn axis_stat(bitmap: &Bitmap, axis: ProbeAxis) -> f32 {
    let s = anchor_stats(bitmap);
    match axis {
        ProbeAxis::Warmth => s.mean_b,
        ProbeAxis::Contrast => s.lightness_spread,
        ProbeAxis::Chroma => s.mean_c,
        ProbeAxis::Lightness => s.mean_l,
        ProbeAxis::Crispness => s.high_pass,
        ProbeAxis::Breathing => s.border_share,
    }
}

fn axis_measurement(axis: ProbeAxis, stats: &AnchorStats) -> String {
    match axis {
        ProbeAxis::Warmth => {
            let lean = if stats.mean_b > 0.012 {
                "warm-leaning"
            } else if stats.mean_b < -0.012 {
                "cool-leaning"
            } else {
                "near-neutral"
            };
            format!("anchor mean OKLab a={:+.3}, b={:+.3} ({lean})", stats.mean_a, stats.mean_b)
        }
        ProbeAxis::Contrast => match stats.contrast_ratio {
            Some(r) => format!(
                "anchor lightness spread {:.2}, primary separation {:.1}:1",
                stats.lightness_spread, r
            ),
            None => format!(
                "anchor lightness spread {:.2} (mean L={:.2})",
                stats.lightness_spread, stats.mean_l
            ),
        },
        ProbeAxis::Chroma => format!("anchor mean OKLCH chroma C={:.3}", stats.mean_c),
        ProbeAxis::Lightness => format!("anchor mean OKLab lightness L={:.2}", stats.mean_l),
        ProbeAxis::Crispness => format!(
            "anchor detail index {:.4} at {:.1}% of the frame",
            stats.high_pass,
            RELATIVE_BLUR * 100.0
        ),
        ProbeAxis::Breathing => {
            format!("anchor open ground share ~{:.0}%", stats.border_share * 100.0)
        }
    }
}

// ---- thresholds -------------------------------------------------------------------------------

/// The loudest rung strictly gentler than `strength`, when there is one.
pub fn rung_below(strength: f32) -> Option<f32> {
    STRENGTH_RUNGS.iter().copied().filter(|r| *r < strength - 1e-4).next_back()
}

/// The gentlest rung strictly louder than `strength`, when there is one.
pub fn rung_above(strength: f32) -> Option<f32> {
    STRENGTH_RUNGS.iter().copied().find(|r| *r > strength + 1e-4)
}

/// What the trials prove about one direction of one axis, as a bracket.
pub fn threshold(
    project: &Project,
    artifact: u32,
    axis: ProbeAxis,
    direction: ProbeDirection,
) -> AxisThreshold {
    let trials: Vec<&ProbeJudgment> = project
        .probes
        .iter()
        .filter(|p| p.artifact == artifact && p.axis == axis && p.direction == direction)
        .collect();
    let artifact_name = project.artifact(artifact).map(|a| a.name.clone()).unwrap_or_default();

    let mut held_at: Option<f32> = None;
    let mut broke_at: Option<f32> = None;
    let mut dont_care = false;
    for t in &trials {
        match t.verdict {
            FlinchVerdict::DontCare => dont_care = true,
            FlinchVerdict::StillHasIt => {
                held_at = Some(held_at.map_or(t.strength, |h| h.max(t.strength)))
            }
            FlinchVerdict::LostIt => {
                broke_at = Some(broke_at.map_or(t.strength, |b| b.min(t.strength)))
            }
        }
    }

    // Two trials that disagree — at one strength, or across a bracket that runs backwards — mean
    // the axis is not settled. Nothing downstream may present it as settled.
    let disagree = trials.iter().any(|p| {
        trials.iter().any(|q| {
            (q.strength - p.strength).abs() < 1e-4
                && q.verdict != p.verdict
                && q.verdict != FlinchVerdict::DontCare
                && p.verdict != FlinchVerdict::DontCare
        })
    });
    let inverted = matches!((held_at, broke_at), (Some(h), Some(b)) if h >= b - 1e-4);
    let contested = disagree || inverted;

    let top = *STRENGTH_RUNGS.last().expect("the ladder is not empty");
    let bottom = STRENGTH_RUNGS[0];
    let bracketed = matches!(broke_at, Some(b) if held_at.is_some() || (b - bottom).abs() < 1e-4);
    let searched_to_top = held_at.is_some_and(|h| (h - top).abs() < 1e-4);
    let confirmed = !contested && (dont_care || bracketed || searched_to_top);

    AxisThreshold {
        artifact,
        artifact_name,
        axis,
        direction,
        held_at,
        broke_at,
        dont_care,
        trials: trials.len(),
        contested,
        confirmed,
    }
}

/// Is this (artifact, axis, direction, strength) already answered?
fn judged_at(
    project: &Project,
    artifact: u32,
    axis: ProbeAxis,
    direction: ProbeDirection,
    strength: f32,
) -> bool {
    project.probes.iter().any(|p| {
        p.artifact == artifact
            && p.axis == axis
            && p.direction == direction
            && (p.strength - strength).abs() < 1e-4
    })
}

/// The next probe that would narrow a bracket, or `None` when every axis has been searched.
///
/// Two passes:
/// 1. **Breadth** — every axis, both directions, at [`DEFAULT_STRENGTH`], so nothing is left
///    untested before any axis is refined. This keeps the old tap count and the old order.
/// 2. **Refine** — one rung towards the gentlest step for a direction that broke, one rung towards
///    the loudest for one that held. That second press is what turns an answer into a bracket, and
///    it is only spent where there is a boundary to find.
///
/// `DontCare` still ends its axis outright: the curator has said the dimension is not theirs.
pub fn next_probe(project: &Project, artifact: u32) -> Option<(ProbeAxis, ProbeDirection, f32)> {
    for axis in ProbeAxis::ALL {
        if project
            .probe_trials(artifact, axis)
            .iter()
            .any(|p| p.verdict == FlinchVerdict::DontCare)
        {
            continue;
        }
        for direction in [ProbeDirection::Negative, ProbeDirection::Positive] {
            if !judged_at(project, artifact, axis, direction, DEFAULT_STRENGTH) {
                return Some((axis, direction, DEFAULT_STRENGTH));
            }
        }
    }

    for axis in ProbeAxis::ALL {
        for direction in [ProbeDirection::Negative, ProbeDirection::Positive] {
            let t = threshold(project, artifact, axis, direction);
            if t.dont_care || t.contested {
                continue;
            }
            let next = match t.broke_at {
                // A flinch: how gentle a step still breaks it?
                Some(broke) => rung_below(broke),
                // No flinch yet: is the loudest step still fine?
                None => t.held_at.and_then(rung_above),
            };
            if let Some(rung) = next {
                if !judged_at(project, artifact, axis, direction, rung) {
                    return Some((axis, direction, rung));
                }
            }
        }
    }
    None
}

/// Status of one axis on one artifact for the UI strip.
pub fn axis_status(project: &Project, artifact: u32, axis: ProbeAxis) -> AxisStatus {
    if project.probe_trials(artifact, axis).is_empty() {
        return AxisStatus::Untested;
    }
    let readings: Vec<AxisThreshold> = [ProbeDirection::Negative, ProbeDirection::Positive]
        .iter()
        .map(|d| threshold(project, artifact, axis, *d))
        .collect();
    if readings.iter().any(|t| t.dont_care) {
        return AxisStatus::Tolerance;
    }
    let broke = readings.iter().any(|t| t.broke_at.is_some());
    let searched_out = readings.iter().any(|t| t.confirmed && t.broke_at.is_none());
    let closed = readings
        .iter()
        .filter(|t| t.trials > 0)
        .all(|t| t.confirmed || t.contested);
    match (broke, closed) {
        (true, true) => AxisStatus::HardInvariant,
        (false, _) if searched_out => AxisStatus::Tolerance,
        _ => AxisStatus::Partial,
    }
}

// ---- envelope ---------------------------------------------------------------------------------

/// Build the Empirical Acceptance Envelope from all recorded trials and contrastive pairs.
pub fn build_envelope(
    project: &Project,
    bitmaps: &dyn Fn(u32, Option<u32>) -> Option<Bitmap>,
) -> Envelope {
    let mut thresholds = Vec::new();
    let mut hard_invariants = Vec::new();
    let mut verified_tolerances = Vec::new();
    let mut boundary_counterexamples = Vec::new();
    let mut contrastive_pairs = Vec::new();

    for artifact in &project.artifacts {
        let art_trials: Vec<&ProbeJudgment> = project
            .probes
            .iter()
            .filter(|p| p.artifact == artifact.id)
            .collect();
        if art_trials.is_empty() {
            continue;
        }
        // A multi-page reference is judged per page: page 3's thresholds are not page 1's pixels.
        let page = art_trials[0].page;
        let stats = bitmaps(artifact.id, page).map(|b| measure_anchor(&b));

        for axis in ProbeAxis::ALL {
            let group: Vec<&ProbeJudgment> = art_trials
                .iter()
                .copied()
                .filter(|p| p.axis == axis)
                .collect();
            if group.is_empty() {
                continue;
            }

            let mut boundaries: Vec<InvariantBoundary> = Vec::new();
            let mut held: Vec<(f32, bool)> = Vec::new();
            let mut any_dont_care = false;

            for direction in [ProbeDirection::Negative, ProbeDirection::Positive] {
                let t = threshold(project, artifact.id, axis, direction);
                if t.trials == 0 {
                    continue;
                }
                let (held_at, broke_at, confirmed, dont_care) =
                    (t.held_at, t.broke_at, t.confirmed, t.dont_care);
                thresholds.push(t);
                if dont_care {
                    any_dont_care = true;
                    continue;
                }
                match broke_at {
                    Some(broke) => {
                        // The boundary a candidate is held to: the loudest step the curator
                        // actually accepted, else the gentlest rung under the flinch.
                        let allowed = held_at.or_else(|| rung_below(broke)).unwrap_or(0.0);
                        boundaries.push(InvariantBoundary {
                            direction,
                            held_at,
                            broke_at: broke,
                            allowed,
                            confirmed,
                        });
                    }
                    None => {
                        if let Some(h) = held_at {
                            held.push((h, confirmed));
                        }
                    }
                }
            }

            if !boundaries.is_empty() {
                for p in group.iter().copied().filter(|p| p.verdict == FlinchVerdict::LostIt) {
                    boundary_counterexamples.push(BoundaryCounterexample {
                        artifact: artifact.id,
                        artifact_name: artifact.name.clone(),
                        axis,
                        direction: p.direction,
                        strength: p.strength,
                        change: axis.change_label(p.direction).into(),
                        note: p.note.clone(),
                    });
                }
                let measured_anchor = stats
                    .as_ref()
                    .map(|s| axis_measurement(axis, s))
                    .unwrap_or_else(|| "no raster substrate".into());
                hard_invariants.push(HardInvariant {
                    axis,
                    artifact: artifact.id,
                    page,
                    artifact_name: artifact.name.clone(),
                    flinch_boundaries: boundaries
                        .iter()
                        .map(|b| {
                            format!("{} (breaks at {:.2})", axis.change_label(b.direction), b.broke_at)
                        })
                        .collect(),
                    passing_directions: group
                        .iter()
                        .filter(|p| p.verdict == FlinchVerdict::StillHasIt)
                        .map(|p| axis.change_label(p.direction).to_string())
                        .collect(),
                    measured_anchor,
                    boundaries,
                });
            } else if any_dont_care || !held.is_empty() {
                let (reason, searched_to, confirmed) = if any_dont_care {
                    ("Curator marked don't care — explicitly free to adapt.".to_string(), None, true)
                } else {
                    match held.iter().copied().max_by(|a, b| a.0.total_cmp(&b.0)) {
                        Some((strength, true)) => (
                            format!(
                                "Held at the loudest step ({strength:.2}) without breaking — safe to adapt."
                            ),
                            Some(strength),
                            true,
                        ),
                        Some((strength, false)) => (
                            format!(
                                "Held at {strength:.2}, which was not the loudest step — adapting is likely safe, but the search stopped before any boundary."
                            ),
                            Some(strength),
                            false,
                        ),
                        None => ("No settled verdict recorded.".to_string(), None, false),
                    }
                };
                verified_tolerances.push(VerifiedTolerance {
                    axis,
                    artifact: artifact.id,
                    artifact_name: artifact.name.clone(),
                    reason,
                    searched_to,
                    confirmed,
                });
            }
        }
    }

    // Contrastive pairs ("This, not that").
    for pair in &project.pairs {
        let Some(anchor) = project.artifact(pair.anchor) else { continue };
        let Some(foil) = project.artifact(pair.foil) else { continue };
        let (measured_delta, axes) = match (bitmaps(anchor.id, None), bitmaps(foil.id, None)) {
            (Some(a), Some(f)) => describe_pair_delta(&anchor_stats(&a), &anchor_stats(&f)),
            _ => ("visual comparison without raster pixels".into(), Vec::new()),
        };
        contrastive_pairs.push(ContrastiveRule {
            id: pair.id,
            anchor: anchor.id,
            anchor_name: anchor.name.clone(),
            foil: foil.id,
            foil_name: foil.name.clone(),
            note: pair.note.clone(),
            measured_delta,
            axes,
        });
    }

    Envelope {
        target: project.target.clone(),
        thresholds,
        hard_invariants,
        verified_tolerances,
        boundary_counterexamples,
        contrastive_pairs,
    }
}

/// The plain-language delta between two references, and the axes it is made of. The thresholds are
/// declared, not learned: each is the size at which that difference becomes worth an agent's
/// attention, and each is stated next to the axis it names.
fn describe_pair_delta(a: &AnchorStats, f: &AnchorStats) -> (String, Vec<ProbeAxis>) {
    let mut diffs = Vec::new();
    let mut axes = Vec::new();

    let dl = a.mean_l - f.mean_l;
    if dl.abs() > 0.06 {
        diffs.push(if dl > 0.0 { "anchor is brighter" } else { "anchor is darker" });
        axes.push(ProbeAxis::Lightness);
    }
    let dc = a.mean_c - f.mean_c;
    if dc.abs() > 0.015 {
        diffs.push(if dc > 0.0 { "anchor has stronger colour" } else { "anchor is more muted" });
        axes.push(ProbeAxis::Chroma);
    }
    let db = a.mean_b - f.mean_b;
    if db.abs() > 0.015 {
        diffs.push(if db > 0.0 { "anchor is warmer" } else { "anchor is cooler" });
        axes.push(ProbeAxis::Warmth);
    }
    let dg = a.border_share - f.border_share;
    if dg.abs() > 0.08 {
        diffs.push(if dg > 0.0 { "anchor has more open ground" } else { "anchor is denser" });
        axes.push(ProbeAxis::Breathing);
    }
    let ds = a.lightness_spread - f.lightness_spread;
    if ds.abs() > 0.05 {
        diffs.push(if ds > 0.0 {
            "anchor has more light-to-dark range"
        } else {
            "anchor is flatter"
        });
        axes.push(ProbeAxis::Contrast);
    }
    // Crispness is a small-magnitude reading, so it is compared relatively.
    let dh = a.high_pass - f.high_pass;
    let scale = a.high_pass.max(f.high_pass).max(1e-4);
    if dh.abs() / scale > 0.15 {
        diffs.push(if dh > 0.0 { "anchor carries finer detail" } else { "anchor is softer" });
        axes.push(ProbeAxis::Crispness);
    }
    if diffs.is_empty() {
        ("similar global tone; difference is structural".into(), axes)
    } else {
        (diffs.join(", "), axes)
    }
}

// ---- cross-validation -------------------------------------------------------------------------

/// Which part of a calibration is withheld when predicting the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldOut {
    /// Withhold one artifact's judgments and predict them from the others.
    Artifact,
    /// Withhold one whole axis and predict it from the other axes.
    Axis,
}

/// How a held-out prediction scored, next to the score of always guessing the commoner answer.
/// Comparing against that baseline is the difference between a number and a claim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CrossValidation {
    pub hold_out: HoldOut,
    pub predicted: usize,
    pub correct: usize,
    pub baseline_correct: usize,
}

impl CrossValidation {
    pub fn accuracy(&self) -> Option<f32> {
        (self.predicted > 0).then(|| self.correct as f32 / self.predicted as f32)
    }

    pub fn baseline(&self) -> Option<f32> {
        (self.predicted > 0).then(|| self.baseline_correct as f32 / self.predicted as f32)
    }
}

/// Predict each trial's verdict from the *other* part of the calibration and count the hits.
///
/// The predictor is deliberately simple and stated: a trial is predicted to break if the peers'
/// gentlest break is at or below the trial's strength, and to hold otherwise. `DontCare` is not a
/// point on an axis, so those trials are skipped rather than guessed at.
pub fn leave_one_out(project: &Project, hold_out: HoldOut) -> CrossValidation {
    let mut predicted = 0usize;
    let mut correct = 0usize;
    let mut lost = 0usize;
    let mut kept = 0usize;

    for trial in &project.probes {
        if trial.verdict == FlinchVerdict::DontCare {
            continue;
        }
        let peers: Vec<&ProbeJudgment> = project
            .probes
            .iter()
            .filter(|p| {
                p.direction == trial.direction
                    && p.verdict != FlinchVerdict::DontCare
                    && match hold_out {
                        HoldOut::Artifact => p.axis == trial.axis && p.artifact != trial.artifact,
                        HoldOut::Axis => p.artifact == trial.artifact && p.axis != trial.axis,
                    }
            })
            .collect();
        if peers.is_empty() {
            continue;
        }
        let peer_break = peers
            .iter()
            .filter(|p| p.verdict == FlinchVerdict::LostIt)
            .map(|p| p.strength)
            .fold(None::<f32>, |acc, s| Some(acc.map_or(s, |a: f32| a.min(s))));
        let guess = match peer_break {
            Some(broke) if broke <= trial.strength + 1e-4 => FlinchVerdict::LostIt,
            _ => FlinchVerdict::StillHasIt,
        };
        predicted += 1;
        if guess == trial.verdict {
            correct += 1;
        }
        match trial.verdict {
            FlinchVerdict::LostIt => lost += 1,
            _ => kept += 1,
        }
    }

    CrossValidation {
        hold_out,
        predicted,
        correct,
        baseline_correct: lost.max(kept),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ArtifactSource;
    use std::collections::HashMap;

    fn sample_plate() -> Bitmap {
        let (w, h) = (32u32, 32u32);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let col = if x >= 8 && x < 24 && y >= 8 && y < 24 {
                    [40, 120, 90, 255]
                } else {
                    [235, 232, 224, 255]
                };
                rgba[i..i + 4].copy_from_slice(&col);
            }
        }
        Bitmap::from_rgba8(w, h, rgba)
    }

    fn artifact(project: &mut Project, name: &str, width: u32, height: u32) -> u32 {
        project.add_artifact(
            name.into(),
            ArtifactSource::Image { path: format!("{name}.png"), width, height },
        )
    }

    fn trial(
        project: &mut Project,
        artifact: u32,
        axis: ProbeAxis,
        direction: ProbeDirection,
        strength: f32,
        verdict: FlinchVerdict,
    ) {
        project.record_probe(ProbeJudgment {
            artifact,
            page: None,
            axis,
            direction,
            strength,
            verdict,
            note: String::new(),
            at_ms: 0,
        });
    }

    /// The same picture at two pixel densities: every feature is a fraction of the canvas, so
    /// `artwork(400)` and `artwork(800)` are one reference at two resolutions, not two references.
    fn artwork(side: u32) -> Bitmap {
        let (w, h) = (side, side * 3 / 4);
        let mut rgba = vec![255u8; (w * h * 4) as usize];
        {
            let mut rect = |x0: f32, y0: f32, x1: f32, y1: f32, c: [u8; 4]| {
                let (px0, py0) = ((x0 * w as f32) as u32, (y0 * h as f32) as u32);
                let (px1, py1) = ((x1 * w as f32) as u32, (y1 * h as f32) as u32);
                for y in py0..py1.min(h) {
                    for x in px0..px1.min(w) {
                        let i = ((y * w + x) * 4) as usize;
                        rgba[i..i + 4].copy_from_slice(&c);
                    }
                }
            };
            rect(0.06, 0.08, 0.30, 0.42, [38, 92, 74, 255]);
            rect(0.36, 0.08, 0.62, 0.42, [214, 196, 158, 255]);
            rect(0.68, 0.08, 0.94, 0.42, [58, 74, 128, 255]);
            rect(0.06, 0.52, 0.94, 0.70, [26, 26, 30, 255]);
        }
        for (cx, cy, c) in [
            (0.22f32, 0.82f32, [196u8, 122, 60, 255]),
            (0.78, 0.82, [80, 176, 140, 255]),
        ] {
            let (px, py, pr) = (cx * w as f32, cy * h as f32, 0.055 * w as f32);
            for y in 0..h {
                for x in 0..w {
                    let d = ((x as f32 - px).powi(2) + (y as f32 - py).powi(2)).sqrt();
                    if d <= pr {
                        let i = ((y * w + x) * 4) as usize;
                        rgba[i..i + 4].copy_from_slice(&c);
                    }
                }
            }
        }
        // Fine rules: stroke width and spacing are both fractions of the reference, so the same
        // picture at a higher density carries the same *relative* detail. An absolute stroke width
        // here would make the fixture two different pictures and the gate would fail for a reason
        // that has nothing to do with the instrument.
        let thin = ((w as f32 * 0.005).round() as u32).max(1);
        let gap = (h as f32 * 0.030).round() as u32;
        for k in 0..5u32 {
            let y0 = (h as f32 * 0.40) as u32 + k * gap;
            for y in y0..(y0 + thin).min(h) {
                for x in (w as f32 * 0.06) as u32..(w as f32 * 0.94) as u32 {
                    let i = ((y * w + x) * 4) as usize;
                    rgba[i..i + 4].copy_from_slice(&[120, 120, 128, 255]);
                }
            }
        }
        Bitmap::from_rgba8(w, h, rgba)
    }

    /// The size of the change a perturbation makes on its own axis, in that axis's units.
    fn response(anchor: &Bitmap, axis: ProbeAxis, direction: ProbeDirection, strength: f32) -> f32 {
        let base = axis_stat(anchor, axis);
        (axis_stat(&perturb(anchor, axis, direction, strength), axis) - base).abs()
    }

    #[test]
    fn every_axis_perturbation_changes_the_pixels_deterministically() {
        let src = sample_plate();
        for axis in ProbeAxis::ALL {
            for dir in [ProbeDirection::Negative, ProbeDirection::Positive] {
                let a = perturb(&src, axis, dir, DEFAULT_STRENGTH);
                let b = perturb(&src, axis, dir, DEFAULT_STRENGTH);
                assert_eq!(a.rgba, b.rgba, "{axis:?} {dir:?} must be deterministic");
                assert_ne!(a.rgba, src.rgba, "{axis:?} {dir:?} must visibly change pixels");
            }
        }
    }

    #[test]
    fn the_sliding_box_blur_matches_the_plain_two_pass_average() {
        // The sliding window replaced a per-pixel loop. The reference implementation is the same
        // two separable passes written out the obvious way — comparing against a single-pass
        // average would only prove that integer rounding differs, which it does in both.
        let src = artwork(48);
        let (w, h) = (src.width as i32, src.height as i32);
        for radius in [1i32, 2, 5] {
            let fast = box_blur(&src, radius);

            // Horizontal pass.
            let mut tmp = vec![0u8; src.rgba.len()];
            let span = (radius * 2 + 1) as u32;
            for y in 0..h {
                for x in 0..w {
                    let mut acc = [0u32; 4];
                    for dx in -radius..=radius {
                        let sx = (x + dx).clamp(0, w - 1);
                        let i = ((y * w + sx) * 4) as usize;
                        for c in 0..4 {
                            acc[c] += src.rgba[i + c] as u32;
                        }
                    }
                    let di = ((y * w + x) * 4) as usize;
                    for c in 0..4 {
                        tmp[di + c] = (acc[c] / span) as u8;
                    }
                }
            }
            // Vertical pass.
            let mut plain = vec![0u8; src.rgba.len()];
            for y in 0..h {
                for x in 0..w {
                    let mut acc = [0u32; 4];
                    for dy in -radius..=radius {
                        let sy = (y + dy).clamp(0, h - 1);
                        let i = ((sy * w + x) * 4) as usize;
                        for c in 0..4 {
                            acc[c] += tmp[i + c] as u32;
                        }
                    }
                    let di = ((y * w + x) * 4) as usize;
                    for c in 0..4 {
                        plain[di + c] = (acc[c] / span) as u8;
                    }
                }
            }
            assert_eq!(fast.rgba, plain, "radius {radius} must be pixel-identical");
        }
    }

    #[test]
    fn dont_care_skips_the_opposite_direction_on_that_axis() {
        let mut p = Project::default();
        let a = artifact(&mut p, "a", 32, 32);
        let first = next_probe(&p, a).unwrap();
        assert_eq!(first.0, ProbeAxis::Warmth);
        trial(&mut p, a, first.0, first.1, first.2, FlinchVerdict::DontCare);
        let second = next_probe(&p, a).unwrap();
        assert_eq!(
            second.0,
            ProbeAxis::Contrast,
            "DontCare must skip the opposite direction and advance to the next axis"
        );
    }

    #[test]
    fn a_probe_brackets_the_boundary_instead_of_stopping_at_one_rung() {
        let mut p = Project::default();
        let a = artifact(&mut p, "a", 32, 32);
        trial(&mut p, a, ProbeAxis::Warmth, ProbeDirection::Negative, DEFAULT_STRENGTH, FlinchVerdict::LostIt);

        // The whole ladder is asked at the default rung before any axis is refined.
        let mut guard = 0;
        while let Some((axis, dir, strength)) = next_probe(&p, a) {
            guard += 1;
            assert!(guard < 100, "probing did not terminate");
            if (strength - DEFAULT_STRENGTH).abs() > 1e-4 {
                break;
            }
            trial(&mut p, a, axis, dir, strength, FlinchVerdict::StillHasIt);
        }

        // Then the flinched direction is re-asked one rung gentler, which is what makes a bracket.
        let refined = next_probe(&p, a).expect("a flinch leaves a boundary to narrow");
        assert_eq!(refined.0, ProbeAxis::Warmth);
        assert_eq!(refined.1, ProbeDirection::Negative);
        assert!(
            (refined.2 - 0.35).abs() < 1e-4,
            "the gentler rung, not the same one again: {}",
            refined.2
        );
    }

    #[test]
    fn a_threshold_keeps_every_trial_and_calls_disagreement_contested() {
        let mut p = Project::default();
        let a = artifact(&mut p, "a", 32, 32);
        trial(&mut p, a, ProbeAxis::Warmth, ProbeDirection::Negative, 0.65, FlinchVerdict::StillHasIt);
        trial(&mut p, a, ProbeAxis::Warmth, ProbeDirection::Negative, 0.65, FlinchVerdict::LostIt);
        let t = threshold(&p, a, ProbeAxis::Warmth, ProbeDirection::Negative);
        assert_eq!(t.trials, 2, "both trials are kept and reported");
        assert!(t.contested, "the same strength answered both ways is a contradiction");
        assert!(!t.confirmed, "and nothing may call it settled");
    }

    #[test]
    fn a_confirmed_bracket_needs_both_sides_reached() {
        let mut p = Project::default();
        let a = artifact(&mut p, "a", 32, 32);
        trial(&mut p, a, ProbeAxis::Warmth, ProbeDirection::Negative, 0.65, FlinchVerdict::LostIt);
        let one_sided = threshold(&p, a, ProbeAxis::Warmth, ProbeDirection::Negative);
        assert_eq!(one_sided.broke_at, Some(0.65));
        assert_eq!(one_sided.held_at, None);
        assert!(!one_sided.confirmed, "a single flinch does not say where the boundary is");

        trial(&mut p, a, ProbeAxis::Warmth, ProbeDirection::Negative, 0.35, FlinchVerdict::StillHasIt);
        let bracketed = threshold(&p, a, ProbeAxis::Warmth, ProbeDirection::Negative);
        assert_eq!((bracketed.held_at, bracketed.broke_at), (Some(0.35), Some(0.65)));
        assert!(bracketed.confirmed, "accepted at 0.35 and rejected at 0.65 is a boundary");
    }

    #[test]
    fn a_single_press_cannot_call_an_axis_verified() {
        let mut p = Project { target: "reading list page".into(), ..Project::default() };
        let a = artifact(&mut p, "a", 32, 32);
        trial(&mut p, a, ProbeAxis::Chroma, ProbeDirection::Negative, 0.65, FlinchVerdict::StillHasIt);
        let plate = sample_plate();
        let env = build_envelope(&p, &|_, _| Some(plate.clone()));
        assert_eq!(env.verified_tolerances.len(), 1);
        assert!(
            !env.verified_tolerances[0].confirmed,
            "one StillHasIt at one strength is one observation, not a verified tolerance: {:?}",
            env.verified_tolerances[0]
        );

        trial(&mut p, a, ProbeAxis::Chroma, ProbeDirection::Negative, 1.0, FlinchVerdict::StillHasIt);
        let env = build_envelope(&p, &|_, _| Some(plate.clone()));
        assert!(
            env.verified_tolerances[0].confirmed,
            "searched to the loudest rung without breaking: {:?}",
            env.verified_tolerances[0]
        );
        assert_eq!(env.verified_tolerances[0].searched_to, Some(1.0));
    }

    #[test]
    fn envelope_separates_hard_invariants_from_verified_tolerances() {
        let mut p = Project { target: "reading list page".into(), ..Project::default() };
        let a = artifact(&mut p, "a", 32, 32);
        let b = artifact(&mut p, "b", 32, 32);
        p.record_probe(ProbeJudgment {
            artifact: a,
            page: None,
            axis: ProbeAxis::Warmth,
            direction: ProbeDirection::Negative,
            strength: 0.65,
            verdict: FlinchVerdict::LostIt,
            note: "too clinical".into(),
            at_ms: 0,
        });
        p.record_probe(ProbeJudgment {
            artifact: a,
            page: None,
            axis: ProbeAxis::Chroma,
            direction: ProbeDirection::Negative,
            strength: 0.65,
            verdict: FlinchVerdict::StillHasIt,
            note: String::new(),
            at_ms: 0,
        });
        p.add_pair(a, b, "keep a's calm, avoid b's clutter".into());

        let plate = sample_plate();
        let env = build_envelope(&p, &|_, _| Some(plate.clone()));
        assert_eq!(env.target, "reading list page");
        assert_eq!(env.hard_invariants.len(), 1);
        assert_eq!(env.hard_invariants[0].axis, ProbeAxis::Warmth);
        assert!(env.hard_invariants[0].measured_anchor.contains("OKLab"));
        assert_eq!(env.hard_invariants[0].boundaries.len(), 1);
        let boundary = &env.hard_invariants[0].boundaries[0];
        assert_eq!(boundary.broke_at, 0.65);
        assert_eq!(
            boundary.allowed, 0.35,
            "with no gentler trial graded, the boundary is the rung under the flinch"
        );
        assert!(!boundary.confirmed);
        assert_eq!(env.verified_tolerances.len(), 1);
        assert_eq!(env.verified_tolerances[0].axis, ProbeAxis::Chroma);
        assert_eq!(env.boundary_counterexamples.len(), 1);
        assert_eq!(env.contrastive_pairs.len(), 1);
        assert!(!env.thresholds.is_empty(), "the brackets are reported, not just their summary");
    }

    #[test]
    fn a_probe_on_a_later_page_is_measured_against_that_page() {
        let mut p = Project::default();
        let a = artifact(&mut p, "deck.pdf", 32, 32);
        p.record_probe(ProbeJudgment {
            artifact: a,
            page: Some(2),
            axis: ProbeAxis::Warmth,
            direction: ProbeDirection::Negative,
            strength: 0.65,
            verdict: FlinchVerdict::LostIt,
            note: String::new(),
            at_ms: 0,
        });
        let asked = std::cell::RefCell::new(Vec::new());
        let plate = sample_plate();
        let _ = build_envelope(&p, &|id, page| {
            asked.borrow_mut().push((id, page));
            Some(plate.clone())
        });
        assert!(
            asked.borrow().iter().any(|(_, page)| *page == Some(2)),
            "the anchor was measured on the page that was judged, not on page 1: {:?}",
            asked.borrow()
        );
    }

    #[test]
    fn the_crispness_blur_is_relative_to_the_reference() {
        let small = artwork(600);
        let large = artwork(1200);
        for strength in STRENGTH_RUNGS {
            let rs = blur_radius(&small, strength) as f32 / 600.0;
            let rl = blur_radius(&large, strength) as f32 / 1200.0;
            assert!(
                (rs - rl).abs() <= 0.10 * rs.max(rl),
                "at {strength}: {rs:.5} of the frame vs {rl:.5}"
            );
        }
    }

    /// The acceptance gate for Phase 1: the same picture, judged at two pixel densities, produces
    /// the same envelope. Everything about scale-invariance is in this one test.
    #[test]
    fn the_same_verdict_reproduces_at_two_resolutions() {
        // 600 and 1200 exactly double, so the relative blur radius doubles with them and the
        // fixture's strokes and gaps double too. Rounding to whole pixels is the only thing that
        // can differ, and at these sizes it is worth well under a percent.
        let small = artwork(600);
        let large = artwork(1200);

        // Gate 1 — a strength is the same disturbance at both densities. The margin is 30% because
        // the blur radius rounds to whole pixels, worth up to half a pixel of relative error at
        // these sizes; nothing else in the ladder quantizes.
        for axis in ProbeAxis::ALL {
            for direction in [ProbeDirection::Negative, ProbeDirection::Positive] {
                let s = response(&small, axis, direction, DEFAULT_STRENGTH);
                let l = response(&large, axis, direction, DEFAULT_STRENGTH);
                let scale = s.max(l).max(1e-4);
                assert!(
                    (s - l).abs() <= 0.30 * scale,
                    "{axis:?} {direction:?} at {DEFAULT_STRENGTH}: {s:.4} at 600px vs {l:.4} at 1200px"
                );
            }
        }

        // Gate 2 — the same person, asked the same questions of the same picture at two densities,
        // reaches the same envelope. The stand-in curator's threshold is fixed on the low-density
        // copy and reused unchanged, so a verdict only reproduces if a strength really does mean
        // the same disturbance at both.
        let mut t: HashMap<(ProbeAxis, ProbeDirection), f32> = HashMap::new();
        for axis in ProbeAxis::ALL {
            for direction in [ProbeDirection::Negative, ProbeDirection::Positive] {
                let gentle = response(&small, axis, direction, STRENGTH_RUNGS[0]);
                let middle = response(&small, axis, direction, DEFAULT_STRENGTH);
                t.insert((axis, direction), (gentle + middle) * 0.5);
            }
        }

        let envelopes: Vec<Envelope> = [&small, &large]
            .into_iter()
            .map(|bitmap| {
                let mut p = Project::default();
                let a = artifact(&mut p, "art.png", bitmap.width, bitmap.height);
                let mut guard = 0;
                while let Some((axis, direction, strength)) = next_probe(&p, a) {
                    guard += 1;
                    assert!(guard < 500, "probing did not terminate");
                    let over = response(bitmap, axis, direction, strength) > t[&(axis, direction)];
                    let verdict =
                        if over { FlinchVerdict::LostIt } else { FlinchVerdict::StillHasIt };
                    trial(&mut p, a, axis, direction, strength, verdict);
                }
                build_envelope(&p, &|_, _| Some((*bitmap).clone()))
            })
            .collect();

        let fingerprint = |e: &Envelope| {
            let mut rows: Vec<String> = e
                .thresholds
                .iter()
                .map(|t| {
                    format!(
                        "{:?}/{:?} held {:?} broke {:?} confirmed {}",
                        t.axis, t.direction, t.held_at, t.broke_at, t.confirmed
                    )
                })
                .collect();
            rows.sort();
            rows
        };
        assert!(!envelopes[0].thresholds.is_empty(), "the simulation judged something");
        assert_eq!(
            fingerprint(&envelopes[0]),
            fingerprint(&envelopes[1]),
            "the same reference at two densities must bracket the same axes at the same strengths"
        );
        assert_eq!(envelopes[0].hard_invariants.len(), envelopes[1].hard_invariants.len());
    }

    #[test]
    fn judging_a_huge_reference_is_bounded_and_native_below_the_cap() {
        assert_eq!(judge_bitmap(&artwork(2100)).width, JUDGE_MAX_SIDE);
        assert_eq!(judge_bitmap(&artwork(1400)).width, 1400, "under the cap, judging is native");
    }

    #[test]
    fn the_preview_is_averaged_so_a_soft_reference_still_looks_soft() {
        // Nearest-neighbour decimation of a blurred reference aliases the blur back away, which is
        // the opposite of what the side-by-side cards are asking about.
        let sharp = artwork(600);
        let soft = perturb(&sharp, ProbeAxis::Crispness, ProbeDirection::Negative, 1.0);
        let sharp_preview = axis_stat(&preview_bitmap(&sharp, 200), ProbeAxis::Crispness);
        let soft_preview = axis_stat(&preview_bitmap(&soft, 200), ProbeAxis::Crispness);
        assert!(
            sharp_preview > soft_preview,
            "the preview keeps the difference the curator is judging: {sharp_preview:.4} vs {soft_preview:.4}"
        );
    }

    #[test]
    fn cross_validation_reports_accuracy_next_to_its_own_baseline() {
        // Three artifacts that agree about warmth: holding any one out should predict it.
        let mut p = Project::default();
        for name in ["a", "b", "c"] {
            let id = artifact(&mut p, name, 16, 16);
            trial(&mut p, id, ProbeAxis::Warmth, ProbeDirection::Negative, 0.35, FlinchVerdict::StillHasIt);
            trial(&mut p, id, ProbeAxis::Warmth, ProbeDirection::Negative, 0.65, FlinchVerdict::LostIt);
            trial(&mut p, id, ProbeAxis::Warmth, ProbeDirection::Negative, 1.0, FlinchVerdict::LostIt);
        }
        let cv = leave_one_out(&p, HoldOut::Artifact);
        assert_eq!(cv.predicted, 9, "every trial has a peer to learn from");
        assert_eq!(cv.accuracy(), Some(1.0), "consistent artifacts predict each other: {cv:?}");
        assert!(cv.baseline().unwrap() > 0.0);
    }

    #[test]
    fn cross_validation_says_so_when_there_is_nothing_to_hold_out() {
        // One calibrated artifact is not a corpus.
        let mut p = Project::default();
        let a = artifact(&mut p, "a", 16, 16);
        trial(&mut p, a, ProbeAxis::Warmth, ProbeDirection::Negative, 0.65, FlinchVerdict::LostIt);
        let cv = leave_one_out(&p, HoldOut::Artifact);
        assert_eq!(cv.predicted, 0, "no peer artifact exists: {cv:?}");
        assert_eq!(cv.accuracy(), None, "and no accuracy is invented");
    }
}

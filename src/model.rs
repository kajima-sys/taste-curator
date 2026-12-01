//! The annotation data model. Everything a curator says about an artifact is stored in
//! artifact-space normalized `[0..1]` coordinates, plus structured, zero-jargon metadata.
//! Raw pixels and raw source text are never mutated or thrown away: geometry is a separate
//! layer, and extraction reads the original bytes on demand.

use serde::{Deserialize, Serialize};

/// A rectangle in normalized artifact space, after rotation to upright. `x0/y0` is the
/// top-left, `x1/y1` the bottom-right; always `0 <= x0 < x1 <= 1`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NormRect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl NormRect {
    pub fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> NormRect {
        let (x0, x1) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
        let (y0, y1) = if y0 <= y1 { (y0, y1) } else { (y1, y0) };
        NormRect { x0: clamp01(x0), y0: clamp01(y0), x1: clamp01(x1), y1: clamp01(y1) }
    }

    pub fn from_points(points: &[[f32; 2]]) -> NormRect {
        let mut r = NormRect { x0: 1.0, y0: 1.0, x1: 0.0, y1: 0.0 };
        for [x, y] in points {
            r.x0 = r.x0.min(clamp01(*x));
            r.y0 = r.y0.min(clamp01(*y));
            r.x1 = r.x1.max(clamp01(*x));
            r.y1 = r.y1.max(clamp01(*y));
        }
        r
    }

    pub fn width(&self) -> f32 { (self.x1 - self.x0).max(0.0) }
    pub fn height(&self) -> f32 { (self.y1 - self.y0).max(0.0) }
    pub fn aspect(&self) -> f32 { if self.height() > 1e-6 { self.width() / self.height() } else { 0.0 } }
    pub fn center(&self) -> [f32; 2] { [(self.x0 + self.x1) * 0.5, (self.y0 + self.y1) * 0.5] }

    /// Grows by `pad` artifact units on every side, clipped to the artifact.
    pub fn padded(&self, pad: f32) -> NormRect {
        NormRect::new(self.x0 - pad, self.y0 - pad, self.x1 + pad, self.y1 + pad)
    }

    /// Intersection-over-union of two rects, `1.0` when both are empty.
    pub fn iou(&self, other: &NormRect) -> f32 {
        let ix = (self.x1.min(other.x1) - self.x0.max(other.x0)).max(0.0);
        let iy = (self.y1.min(other.y1) - self.y0.max(other.y0)).max(0.0);
        let inter = ix * iy;
        let union = self.width() * self.height() + other.width() * other.height() - inter;
        if union <= 0.0 { 1.0 } else { inter / union }
    }
}

fn clamp01(v: f32) -> f32 { if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 } }

/// How the curator feels about a selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Polarity {
    /// Keep this.
    Like,
    /// Never do this.
    Dislike,
    /// The "use X from here, not Y from there" pair. A contrast annotation names both sides.
    Contrast,
}

impl Polarity {
    pub const ALL: [Polarity; 3] = [Polarity::Like, Polarity::Dislike, Polarity::Contrast];

    pub fn label(self) -> &'static str {
        match self {
            Polarity::Like => "Like",
            Polarity::Dislike => "Must avoid",
            Polarity::Contrast => "Contrast",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Polarity::Like => "like",
            Polarity::Dislike => "dislike",
            Polarity::Contrast => "contrast",
        }
    }
}

/// A short label the curator typed themselves, such as `breathing` or `this green`.
///
/// There is deliberately no fixed vocabulary: the app offers back only labels that were
/// actually typed, so the same word means the same thing months later, whatever the medium.
pub type Label = String;

/// A free-form note, plus an optional machine tag for the downstream agent.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub text: String,
}

/// A selected span of text in a code/text artifact or a PDF's text layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Span {
    /// The verbatim characters, never reformatted.
    pub text: String,
    /// Byte offsets into the artifact's raw source text, when it came from a text-like source.
    pub start: usize,
    pub end: usize,
    /// The font size in points and family name for PDF spans; empty for code/text.
    pub font: String,
}

/// What kind of thing the annotation highlights.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Rect,
    Ellipse,
    Freehand,
    /// A range/line selection in code or text: carries `spans`, plus a `loose` bounding box
    /// for the overview plate.
    TextSpan,
    /// A PDF vector or text object picked from the page's own content stream.
    PdfObject,
}

/// One curated observation: what the curator circled, how they feel about it, the words they
/// typed, and where it sits. Nothing about it is graded by the app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Annotation {
    pub id: u32,
    pub polarity: Polarity,
    #[serde(default)]
    pub labels: Vec<Label>,
    pub shape: Shape,
    /// The selection in normalized artifact space. This is the only geometry the PDF overlay
    /// and the telemetry sampler trust.
    pub region: NormRect,
    /// Freehand points in normalized artifact space, or the corners of another shape.
    pub points: Vec<[f32; 2]>,
    pub notes: Vec<Note>,
    /// Contrast partner: the annotation this one is contrasted *with*.
    pub partner: Option<u32>,
    /// Verbatim source text, for text/code/PDF selections.
    pub spans: Vec<Span>,
    /// For PDF selections: 1-based page number.
    pub page: Option<u32>,
}

impl Annotation {
    pub fn new(id: u32, polarity: Polarity, shape: Shape, region: NormRect) -> Annotation {
        Annotation {
            id,
            polarity,
            labels: Vec::new(),
            shape,
            region,
            points: Vec::new(),
            notes: Vec::new(),
            partner: None,
            spans: Vec::new(),
            page: None,
        }
    }

    /// Does this marking carry `label`? Compared case-insensitively, so typing the same word
    /// twice never creates a near-duplicate.
    pub fn has_label(&self, label: &str) -> bool {
        self.labels.iter().any(|l| l.eq_ignore_ascii_case(label.trim()))
    }

    /// Every label used anywhere in the project, most-used first, for offering back as chips.
    pub fn vocabulary(artifacts: &[Artifact]) -> Vec<(String, usize)> {
        let mut seen: Vec<(String, usize)> = Vec::new();
        for a in artifacts.iter().flat_map(|a| &a.annotations) {
            for label in &a.labels {
                match seen.iter_mut().find(|(w, _)| w.eq_ignore_ascii_case(label)) {
                    Some((_, count)) => *count += 1,
                    None => seen.push((label.clone(), 1)),
                }
            }
        }
        seen.sort_by(|(a, ca), (b, cb)| cb.cmp(ca).then(a.to_lowercase().cmp(&b.to_lowercase())));
        seen
    }

    /// Add a label unless it is blank or already there. Returns whether it was added.
    pub fn add_label(&mut self, label: &str) -> bool {
        let label = label.trim();
        if label.is_empty() || self.has_label(label) {
            return false;
        }
        self.labels.push(label.to_string());
        true
    }

    pub fn remove_label(&mut self, label: &str) {
        self.labels.retain(|l| !l.eq_ignore_ascii_case(label.trim()));
    }

    /// Flip a label on or off, which is what one press of a chip does in the inspector.
    pub fn toggle_label(&mut self, label: &str) {
        if self.has_label(label) {
            self.remove_label(label);
        } else {
            self.add_label(label);
        }
    }

    /// The verbatim text of every span joined as it appeared, without adding separators that
    /// were not in the source.
    pub fn verbatim(&self) -> String { self.spans.iter().map(|s| s.text.as_str()).collect() }

    pub fn note_text(&self) -> String {
        self.notes.iter().map(|n| n.text.trim()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · ")
    }
}

/// What an artifact is made of, so the app and the exporter know what to read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum ArtifactSource {
    Image { path: String, width: u32, height: u32 },
    /// Code or plain/markdown text. `language` is a display hint only.
    Text { path: String, language: String },
    Pdf { path: String, pages: u32 },
    /// A web page. `width`/`height` are the rendered pixel size the curator saw; the source
    /// file itself is never modified. `language` is always `html`, so a reader can tell this
    /// apart from a plain-text import of the same file.
    Html { path: String, width: u32, height: u32 },
}

impl ArtifactSource {
    pub fn path(&self) -> &str {
        match self {
            ArtifactSource::Image { path, .. } => path,
            ArtifactSource::Text { path, .. } => path,
            ArtifactSource::Pdf { path, .. } => path,
            ArtifactSource::Html { path, .. } => path,
        }
    }

    /// The short kind name a manifest reader sees.
    pub fn kind(&self) -> &'static str {
        match self {
            ArtifactSource::Image { .. } => "image",
            ArtifactSource::Text { .. } => "text",
            ArtifactSource::Pdf { .. } => "pdf",
            ArtifactSource::Html { .. } => "html",
        }
    }
}

/// One imported file, with every annotation made on it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Artifact {
    pub id: u32,
    /// The file's own name, as imported.
    pub name: String,
    pub source: ArtifactSource,
    pub annotations: Vec<Annotation>,
}

impl Artifact {
    pub fn annotation(&self, id: u32) -> Option<&Annotation> {
        self.annotations.iter().find(|a| a.id == id)
    }

    pub fn annotation_mut(&mut self, id: u32) -> Option<&mut Annotation> {
        self.annotations.iter_mut().find(|a| a.id == id)
    }
}

/// One visual dimension that can be perturbed on any reference (image, page, print, art) to
/// test whether the curator flinches when it moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeAxis {
    Warmth,
    Contrast,
    Chroma,
    Lightness,
    Crispness,
    Breathing,
}

impl ProbeAxis {
    pub const ALL: [ProbeAxis; 6] = [
        ProbeAxis::Warmth,
        ProbeAxis::Contrast,
        ProbeAxis::Chroma,
        ProbeAxis::Lightness,
        ProbeAxis::Crispness,
        ProbeAxis::Breathing,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ProbeAxis::Warmth => "Temperature",
            ProbeAxis::Contrast => "Contrast",
            ProbeAxis::Chroma => "Colour strength",
            ProbeAxis::Lightness => "Brightness",
            ProbeAxis::Crispness => "Edge crispness",
            ProbeAxis::Breathing => "Outer room",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            ProbeAxis::Warmth => "warmth",
            ProbeAxis::Contrast => "contrast",
            ProbeAxis::Chroma => "chroma",
            ProbeAxis::Lightness => "lightness",
            ProbeAxis::Crispness => "crispness",
            ProbeAxis::Breathing => "breathing",
        }
    }

    /// Plain-language description of what a perturbation along `dir` did to the reference.
    pub fn change_label(self, dir: ProbeDirection) -> &'static str {
        match (self, dir) {
            (ProbeAxis::Warmth, ProbeDirection::Negative) => "Pushed cooler",
            (ProbeAxis::Warmth, ProbeDirection::Positive) => "Pushed warmer",
            (ProbeAxis::Contrast, ProbeDirection::Negative) => "Flattened contrast",
            (ProbeAxis::Contrast, ProbeDirection::Positive) => "Pushed harsher contrast",
            (ProbeAxis::Chroma, ProbeDirection::Negative) => "Muted colours",
            (ProbeAxis::Chroma, ProbeDirection::Positive) => "Stronger colours",
            (ProbeAxis::Lightness, ProbeDirection::Negative) => "Darkened overall",
            (ProbeAxis::Lightness, ProbeDirection::Positive) => "Brightened overall",
            (ProbeAxis::Crispness, ProbeDirection::Negative) => "Softened edges",
            (ProbeAxis::Crispness, ProbeDirection::Positive) => "Sharpened edges",
            (ProbeAxis::Breathing, ProbeDirection::Negative) => "Cropped tighter",
            (ProbeAxis::Breathing, ProbeDirection::Positive) => "More room around it",
        }
    }
}

/// Which way a counterfactual probe moved along its axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeDirection {
    Negative,
    Positive,
}

impl ProbeDirection {
    pub fn sign(self) -> f32 {
        match self {
            ProbeDirection::Negative => -1.0,
            ProbeDirection::Positive => 1.0,
        }
    }

    pub fn opposite(self) -> ProbeDirection {
        match self {
            ProbeDirection::Negative => ProbeDirection::Positive,
            ProbeDirection::Positive => ProbeDirection::Negative,
        }
    }
}

/// The curator's reaction to a controlled single-axis perturbation of a reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlinchVerdict {
    /// The perturbation did not break what they like.
    StillHasIt,
    /// They flinched — this change broke what they like.
    LostIt,
    /// This dimension is not what matters to them; skip further probes on it.
    DontCare,
}

impl FlinchVerdict {
    pub fn label(self) -> &'static str {
        match self {
            FlinchVerdict::StillHasIt => "Still has it",
            FlinchVerdict::LostIt => "Lost it",
            FlinchVerdict::DontCare => "Don't care",
        }
    }
}

/// One recorded flinch judgment from counterfactual calibration.
///
/// A judgment is a *trial*, not a vote. Every press is kept with the strength it was made at, so a
/// threshold is a bracket over trials rather than whichever answer happened to come last. Two
/// trials that disagree at the same strength are evidence the axis is unstable for this person on
/// this reference, and they stay visible instead of the second overwriting the first.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProbeJudgment {
    pub artifact: u32,
    /// The page the curator was judging on a multi-page reference. `None` is the first page.
    /// Without it, a probe taken on page 3 was measured against page 1's pixels.
    #[serde(default)]
    pub page: Option<u32>,
    pub axis: ProbeAxis,
    pub direction: ProbeDirection,
    /// Perturbation magnitude in `(0.0..=1.0]`.
    pub strength: f32,
    pub verdict: FlinchVerdict,
    #[serde(default)]
    pub note: String,
    /// Unix milliseconds when the trial was recorded, or `0` for a file older than trial history.
    /// Reading the clock is the caller's job, so the engine and its tests stay deterministic.
    #[serde(default)]
    pub at_ms: u64,
}

/// Wall-clock milliseconds, for stamping a trial.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// A contrastive pair ("This, not that"): an anchor reference paired directly against a foil
/// reference so the difference between them defines the boundary.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContrastivePair {
    pub id: u32,
    pub anchor: u32,
    pub foil: u32,
    #[serde(default)]
    pub note: String,
}

fn default_next_pair() -> u32 { 1 }

/// The whole project: a list of artifacts, calibration judgments, contrastive pairs, and the
/// next ids to hand out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    /// What the curator is building (e.g. "personal reading list page", "book cover").
    #[serde(default)]
    pub target: String,
    pub artifacts: Vec<Artifact>,
    #[serde(default)]
    pub probes: Vec<ProbeJudgment>,
    #[serde(default)]
    pub pairs: Vec<ContrastivePair>,
    pub next_artifact: u32,
    pub next_annotation: u32,
    #[serde(default = "default_next_pair")]
    pub next_pair: u32,
}

impl Default for Project {
    fn default() -> Self {
        Project {
            name: "Untitled taste".into(),
            target: String::new(),
            artifacts: Vec::new(),
            probes: Vec::new(),
            pairs: Vec::new(),
            next_artifact: 1,
            next_annotation: 1,
            next_pair: 1,
        }
    }
}

impl Project {
    pub fn add_artifact(&mut self, name: String, source: ArtifactSource) -> u32 {
        let id = self.next_artifact;
        self.next_artifact += 1;
        self.artifacts.push(Artifact { id, name, source, annotations: Vec::new() });
        id
    }

    pub fn artifact(&self, id: u32) -> Option<&Artifact> { self.artifacts.iter().find(|a| a.id == id) }
    pub fn artifact_mut(&mut self, id: u32) -> Option<&mut Artifact> { self.artifacts.iter_mut().find(|a| a.id == id) }

    /// Record one calibration trial. Trials accumulate: a second press at the same strength is a
    /// replicate that can confirm or contradict the first, never an overwrite of it. That is what
    /// lets "verified" mean something — one press is one observation.
    pub fn record_probe(&mut self, judgment: ProbeJudgment) {
        self.probes.push(judgment);
    }

    /// Every trial recorded for one axis on one artifact, in the order they were pressed.
    pub fn probe_trials(&self, artifact: u32, axis: ProbeAxis) -> Vec<&ProbeJudgment> {
        self.probes.iter().filter(|p| p.artifact == artifact && p.axis == axis).collect()
    }

    /// The artifact and annotation carrying `id`, wherever in the project it sits.
    pub fn annotation_anywhere(&self, id: u32) -> Option<(u32, &Annotation)> {
        self.artifacts.iter().find_map(|a| a.annotation(id).map(|n| (a.id, n)))
    }

    /// Clear all calibration judgments for one artifact so the curator can re-calibrate it.
    pub fn clear_probes_for(&mut self, artifact: u32) {
        self.probes.retain(|p| p.artifact != artifact);
    }

    /// Pair an anchor artifact against a foil artifact ("This, not that").
    pub fn add_pair(&mut self, anchor: u32, foil: u32, note: String) -> Option<u32> {
        if anchor == foil {
            return None;
        }
        if let Some(existing) = self.pairs.iter_mut().find(|p| p.anchor == anchor && p.foil == foil) {
            if !note.trim().is_empty() {
                existing.note = note;
            }
            return Some(existing.id);
        }
        let id = self.next_pair;
        self.next_pair += 1;
        self.pairs.push(ContrastivePair { id, anchor, foil, note });
        Some(id)
    }

    pub fn remove_pair(&mut self, id: u32) {
        self.pairs.retain(|p| p.id != id);
    }

    pub fn add_annotation(&mut self, artifact: u32, polarity: Polarity, shape: Shape, region: NormRect) -> u32 {
        let id = self.next_annotation;
        self.next_annotation += 1;
        if let Some(a) = self.artifact_mut(artifact) {
            a.annotations.push(Annotation::new(id, polarity, shape, region));
        }
        id
    }

    pub fn annotation_mut(&mut self, artifact: u32, id: u32) -> Option<&mut Annotation> {
        self.artifact_mut(artifact)?.annotation_mut(id)
    }

    pub fn annotation(&self, artifact: u32, id: u32) -> Option<&Annotation> {
        self.artifact(artifact)?.annotation(id)
    }

    /// Every annotation in the project, with its artifact id, polarity first then reading
    /// order, which is the order the PDF plates follow.
    pub fn ordered(&self) -> Vec<(u32, &Annotation)> {
        let mut all: Vec<(u32, &Annotation)> = self.artifacts.iter().flat_map(|a| a.annotations.iter().map(move |n| (a.id, n))).collect();
        all.sort_by(|(_, a), (_, b)| {
            let rank = |p| match p { Polarity::Like => 0, Polarity::Contrast => 1, Polarity::Dislike => 2 };
            rank(a.polarity).cmp(&rank(b.polarity))
                .then(a.region.y0.total_cmp(&b.region.y0))
                .then(a.region.x0.total_cmp(&b.region.x0))
                .then(a.id.cmp(&b.id))
        });
        all
    }

    pub fn counts(&self) -> (usize, usize, usize) {
        let mut counts = (0, 0, 0);
        for a in self.artifacts.iter().flat_map(|a| &a.annotations) {
            match a.polarity {
                Polarity::Like => counts.0 += 1,
                Polarity::Dislike => counts.1 += 1,
                Polarity::Contrast => counts.2 += 1,
            }
        }
        counts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rects_normalize_and_measure() {
        let r = NormRect::new(0.8, 0.9, 0.2, 0.1);
        assert_eq!((r.x0, r.y0, r.x1, r.y1), (0.2, 0.1, 0.8, 0.9));
        assert!((r.width() - 0.6).abs() < 1e-6);
        assert!((r.aspect() - 0.75).abs() < 1e-6);
        assert!((r.padded(0.5).x1 - 1.0).abs() < 1e-6);
        assert!((r.iou(&r) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn iou_of_disjoint_rects_is_zero() {
        let a = NormRect::new(0.0, 0.0, 0.2, 0.2);
        let b = NormRect::new(0.5, 0.5, 0.9, 0.9);
        assert_eq!(a.iou(&b), 0.0);
    }

    #[test]
    fn freehand_bounds_cover_every_point() {
        let r = NormRect::from_points(&[[0.1, 0.2], [0.4, 0.05], [0.3, 0.6]]);
        assert!((r.x0 - 0.1).abs() < 1e-6 && (r.y1 - 0.6).abs() < 1e-6);
    }

    #[test]
    fn annotations_keep_normalized_geometry_and_order_by_polarity() {
        let mut p = Project::default();
        let a = p.add_artifact("a.png".into(), ArtifactSource::Image { path: "a.png".into(), width: 10, height: 10 });
        let like = p.add_annotation(a, Polarity::Like, Shape::Rect, NormRect::new(0.1, 0.5, 0.3, 0.6));
        let avoid = p.add_annotation(a, Polarity::Dislike, Shape::Ellipse, NormRect::new(0.1, 0.1, 0.2, 0.2));
        assert_eq!(p.ordered().iter().map(|(_, n)| n.id).collect::<Vec<_>>(), vec![like, avoid]);
        let n = p.annotation_mut(a, like).unwrap();
        assert!(n.add_label("breathing"));
        assert!(!n.add_label("  breathing "), "the same label is never stored twice");
        n.toggle_label("this green");
        assert_eq!(n.labels, vec!["breathing".to_string(), "this green".to_string()]);
        n.toggle_label("breathing");
        assert_eq!(n.labels, vec!["this green".to_string()]);
        assert_eq!(p.counts(), (1, 1, 0));
    }

    #[test]
    fn vocabulary_is_learned_only_from_labels_actually_typed() {
        let mut p = Project::default();
        let a = p.add_artifact("a.png".into(), ArtifactSource::Image { path: "a.png".into(), width: 4, height: 4 });
        let one = p.add_annotation(a, Polarity::Like, Shape::Rect, NormRect::new(0.0, 0.0, 0.2, 0.2));
        let two = p.add_annotation(a, Polarity::Like, Shape::Rect, NormRect::new(0.3, 0.3, 0.5, 0.5));
        p.annotation_mut(a, one).unwrap().add_label("breathing");
        p.annotation_mut(a, two).unwrap().add_label("Breathing");
        p.annotation_mut(a, two).unwrap().add_label("margins");
        let vocab = Annotation::vocabulary(&p.artifacts);
        assert_eq!(vocab[0].1, 2, "the label used twice comes first: {vocab:?}");
        assert_eq!(vocab.len(), 2, "case-insensitive duplicates collapse: {vocab:?}");
    }

    #[test]
    fn verbatim_spans_do_not_gain_separators() {
        let mut n = Annotation::new(1, Polarity::Like, Shape::TextSpan, NormRect::new(0.0, 0.0, 1.0, 1.0));
        n.spans.push(Span { text: "let x".into(), start: 0, end: 5, font: String::new() });
        n.spans.push(Span { text: " = 1;".into(), start: 5, end: 10, font: String::new() });
        assert_eq!(n.verbatim(), "let x = 1;");
    }

    #[test]
    fn trials_accumulate_instead_of_overwriting_each_other() {
        let mut p = Project::default();
        let a = p.add_artifact("a.png".into(), ArtifactSource::Image { path: "a.png".into(), width: 8, height: 8 });
        for (i, verdict) in [FlinchVerdict::StillHasIt, FlinchVerdict::LostIt].into_iter().enumerate() {
            p.record_probe(ProbeJudgment {
                artifact: a,
                page: None,
                axis: ProbeAxis::Warmth,
                direction: ProbeDirection::Negative,
                strength: 0.65,
                verdict,
                note: String::new(),
                at_ms: i as u64 + 1,
            });
        }
        assert_eq!(p.probes.len(), 2, "a second press at the same strength is a replicate, not a replacement");
        assert_eq!(p.probe_trials(a, ProbeAxis::Warmth).len(), 2);
        assert_eq!(p.probe_trials(a, ProbeAxis::Chroma).len(), 0);
    }

    #[test]
    fn a_judgment_from_before_trial_history_still_loads() {
        // The strength/verdict/timestamp triple is new; files written earlier carry neither page
        // nor timestamp and must keep opening.
        let json = r#"{"artifact":1,"axis":"warmth","direction":"negative","strength":0.65,"verdict":"lost_it"}"#;
        let j: ProbeJudgment = serde_json::from_str(json).expect("an old trial parses");
        assert_eq!(j.page, None);
        assert_eq!(j.at_ms, 0);
        assert_eq!(j.verdict, FlinchVerdict::LostIt);
    }

    #[test]
    fn project_round_trips_through_json() {
        let mut p = Project::default();
        let a = p.add_artifact("a.png".into(), ArtifactSource::Image { path: "a.png".into(), width: 4, height: 4 });
        p.add_annotation(a, Polarity::Contrast, Shape::Freehand, NormRect::new(0.0, 0.0, 1.0, 1.0));
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Project>(&json).unwrap(), p);
    }
}

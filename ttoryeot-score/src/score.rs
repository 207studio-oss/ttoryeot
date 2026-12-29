use crate::golden::Kind;
use crate::metric::{
    Overlap, PixelSums, PrintScale, SHIFT_SIDE, compare_pixels, print_scale, shift_hits,
    shift_offset, text_gaps, text_overlap,
};
use crate::scan::Page;
use crate::structure::{self, Comparison, Diff};
use serde::Serialize;
use std::collections::BTreeMap;

pub enum Candidate {
    Rendered(Vec<Page>),
    Failed(String),
}

pub struct DocScore {
    pub kind: Kind,
    pub source: String,
    pub set: String,
    pub reference_pages: usize,
    pub candidate_pages: Result<usize, String>,
    pub pixels: PixelSums,
    pub page_differences: Vec<f64>,
    pub blank_page_differences: Vec<f64>,
    pub text: Overlap,
    pub text_gaps: BTreeMap<&'static str, [usize; 2]>,
    pub page_text_f1: Vec<f64>,
    pub reference_glyphs: usize,
    pub reference_unicode_glyphs: usize,
    pub shift_hits: Vec<u64>,
    pub print_scale: PrintScale,
    pub structure: Diff,
}

pub fn score(
    kind: Kind,
    source: &str,
    set: &str,
    reference: &[Page],
    candidate: &Candidate,
) -> (DocScore, Comparison) {
    let blanks: Vec<Page>;
    let (candidate, candidate_pages) = match candidate {
        Candidate::Rendered(pages) => (pages.as_slice(), Ok(pages.len())),
        Candidate::Failed(kind) => {
            blanks = reference
                .iter()
                .map(|page| Page::blank(page.width, page.height))
                .collect();
            (blanks.as_slice(), Err(kind.clone()))
        }
    };
    let pages = reference.len().max(candidate.len());
    let mut pixels = PixelSums::default();
    let mut page_differences = Vec::with_capacity(pages);
    let mut page_text_f1 = Vec::with_capacity(pages);
    let mut shifts = vec![0u64; SHIFT_SIDE * SHIFT_SIDE];
    for index in 0..pages {
        let (expected, actual) = match (reference.get(index), candidate.get(index)) {
            (Some(expected), Some(actual)) => {
                for (sum, hits) in shifts.iter_mut().zip(shift_hits(expected, actual)) {
                    *sum += hits;
                }
                (expected, actual)
            }
            (Some(expected), None) => (expected, &Page::blank(expected.width, expected.height)),
            (None, Some(actual)) => (&Page::blank(actual.width, actual.height), actual),
            (None, None) => unreachable!("index is below the longer page list"),
        };
        let sums = compare_pixels(expected, actual);
        page_differences.push(sums.mean_difference());
        pixels = pixels.add(sums);
        page_text_f1.push(text_overlap(&expected.text, &actual.text).f1());
    }
    let joined = |pages: &[Page]| {
        pages
            .iter()
            .map(|page| page.text.as_str())
            .collect::<String>()
    };
    let (reference_text, candidate_text) = (joined(reference), joined(candidate));
    let comparison = structure::compare(
        &reference
            .iter()
            .map(|page| &page.structure)
            .collect::<Vec<_>>(),
        &candidate
            .iter()
            .map(|page| &page.structure)
            .collect::<Vec<_>>(),
    );
    let score = DocScore {
        kind,
        source: source.to_string(),
        set: set.to_string(),
        reference_pages: reference.len(),
        candidate_pages,
        pixels,
        page_differences,
        blank_page_differences: reference
            .iter()
            .map(|page| {
                compare_pixels(page, &Page::blank(page.width, page.height)).mean_difference()
            })
            .collect(),
        text: text_overlap(&reference_text, &candidate_text),
        text_gaps: text_gaps(&reference_text, &candidate_text),
        page_text_f1,
        reference_glyphs: reference.iter().map(|page| page.glyphs).sum(),
        reference_unicode_glyphs: reference.iter().map(|page| page.unicode_glyphs).sum(),
        shift_hits: shifts,
        print_scale: match (reference.first(), candidate.first()) {
            (Some(expected), Some(actual)) => print_scale(expected, actual),
            _ => PrintScale {
                percent: 100,
                ink_f1: 0.0,
                shrunk: false,
            },
        },
        structure: comparison.diff(),
    };
    (score, comparison)
}

impl DocScore {
    pub fn pixel_difference_percent(&self) -> f64 {
        100.0 * mean(&self.page_differences)
    }

    pub fn blank_pixel_difference_percent(&self) -> f64 {
        100.0 * mean(&self.blank_page_differences)
    }

    pub fn pixel_score(&self) -> f64 {
        if self.pixels.reference_ink == 0 {
            if self.pixels.difference == 0 {
                1.0
            } else {
                0.0
            }
        } else {
            1.0 - self.pixels.difference as f64 / self.pixels.reference_ink as f64
        }
    }

    pub fn page_text_f1(&self) -> f64 {
        mean(&self.page_text_f1)
    }

    pub fn text_precision(&self) -> f64 {
        match self.candidate_pages {
            Ok(_) => self.text.precision(),
            Err(_) => 0.0,
        }
    }
}

fn mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        0.0
    } else {
        values.iter().sum::<f64>() / values.len() as f64
    }
}

#[derive(Serialize)]
pub struct DocRow {
    pub index: usize,
    pub format: &'static str,
    pub source: String,
    pub set: String,
    pub reference_pages: usize,
    pub candidate_pages: Option<usize>,
    pub failure: Option<String>,
    pub pixel_difference_percent: f64,
    pub blank_pixel_difference_percent: f64,
    pub pixel_score: f64,
    pub ink_f1: f64,
    pub text_f1: f64,
    pub text_recall: f64,
    pub text_precision: f64,
    pub text_gaps: BTreeMap<&'static str, [usize; 2]>,
    pub page_text_f1: f64,
    pub ink_ratio: f64,
    pub best_shift: (i32, i32),
    pub zero_shift_share: f64,
    pub best_shift_share: f64,
    pub print_scale_percent: u32,
    pub print_scale_ink_f1: f64,
    pub reference_scaled: bool,
    pub structure_mismatches: usize,
    pub structure: Diff,
}

impl DocRow {
    pub fn new(index: usize, score: &DocScore) -> Self {
        let center = SHIFT_SIDE * SHIFT_SIDE / 2;
        let (best, best_shift) = (0..score.shift_hits.len())
            .map(|at| (at, shift_offset(at)))
            .max_by_key(|&(at, (dx, dy))| {
                (score.shift_hits[at], std::cmp::Reverse(dx * dx + dy * dy))
            })
            .unwrap_or((center, (0, 0)));
        Self {
            index,
            format: score.kind.label(),
            source: score.source.clone(),
            set: score.set.clone(),
            reference_pages: score.reference_pages,
            candidate_pages: score.candidate_pages.as_ref().ok().copied(),
            failure: score.candidate_pages.as_ref().err().cloned(),
            pixel_difference_percent: round(score.pixel_difference_percent()),
            blank_pixel_difference_percent: round(score.blank_pixel_difference_percent()),
            pixel_score: round(score.pixel_score()),
            ink_f1: round(score.pixels.ink.f1()),
            text_f1: round(score.text.f1()),
            text_recall: round(score.text.recall()),
            text_precision: round(score.text_precision()),
            text_gaps: score.text_gaps.clone(),
            page_text_f1: round(score.page_text_f1()),
            ink_ratio: round(ratio(
                score.pixels.ink.candidate,
                score.pixels.ink.reference,
            )),
            best_shift,
            zero_shift_share: round(ratio(score.shift_hits[center], score.pixels.ink.candidate)),
            best_shift_share: round(ratio(score.shift_hits[best], score.pixels.ink.candidate)),
            print_scale_percent: score.print_scale.percent,
            print_scale_ink_f1: round(score.print_scale.ink_f1),
            reference_scaled: score.print_scale.shrunk,
            structure_mismatches: score.structure.total(),
            structure: score.structure.clone(),
        }
    }
}

#[derive(Serialize, Default)]
pub struct Group {
    pub documents: usize,
    pub reference_pages: usize,
    pub page_count_match: f64,
    pub pixel_difference_percent: f64,
    pub blank_pixel_difference_percent: f64,
    pub beats_blank: f64,
    pub pixel_score: f64,
    pub ink_f1: f64,
    pub text_f1: f64,
    pub text_recall: f64,
    pub text_precision: f64,
    pub page_text_f1: f64,
    pub reference_unicode_coverage: f64,
}

pub fn group(scores: &[&DocScore]) -> Group {
    let n = scores.len();
    if n == 0 {
        return Group::default();
    }
    let average = |value: &dyn Fn(&DocScore) -> f64| {
        round(scores.iter().map(|score| value(score)).sum::<f64>() / n as f64)
    };
    let glyphs: usize = scores.iter().map(|score| score.reference_glyphs).sum();
    let unicode: usize = scores
        .iter()
        .map(|score| score.reference_unicode_glyphs)
        .sum();
    Group {
        documents: n,
        reference_pages: scores.iter().map(|score| score.reference_pages).sum(),
        page_count_match: average(&|score| {
            f64::from(u8::from(
                score.candidate_pages.as_ref() == Ok(&score.reference_pages),
            ))
        }),
        pixel_difference_percent: average(&|score| score.pixel_difference_percent()),
        blank_pixel_difference_percent: average(&|score| score.blank_pixel_difference_percent()),
        beats_blank: average(&|score| {
            f64::from(u8::from(
                score.pixel_difference_percent() < score.blank_pixel_difference_percent(),
            ))
        }),
        pixel_score: average(&|score| score.pixel_score()),
        ink_f1: average(&|score| score.pixels.ink.f1()),
        text_f1: average(&|score| score.text.f1()),
        text_recall: average(&|score| score.text.recall()),
        text_precision: average(&|score| score.text_precision()),
        page_text_f1: average(&|score| score.page_text_f1()),
        reference_unicode_coverage: round(if glyphs == 0 {
            1.0
        } else {
            unicode as f64 / glyphs as f64
        }),
    }
}

pub fn groups(scores: &[DocScore]) -> BTreeMap<String, Group> {
    let mut keys: BTreeMap<String, Vec<&DocScore>> = BTreeMap::new();
    for score in scores {
        keys.entry("all".to_string()).or_default().push(score);
        keys.entry(format!("format:{}", score.kind.label()))
            .or_default()
            .push(score);
        keys.entry(format!("source:{}", score.source))
            .or_default()
            .push(score);
        keys.entry(format!("set:{}", score.set))
            .or_default()
            .push(score);
        keys.entry(format!("set:{}:{}", score.set, score.kind.label()))
            .or_default()
            .push(score);
        if !score.print_scale.shrunk {
            keys.entry("100%:all".to_string()).or_default().push(score);
            keys.entry(format!("100%:format:{}", score.kind.label()))
                .or_default()
                .push(score);
        }
    }
    keys.into_iter()
        .map(|(key, members)| (key, group(&members)))
        .collect()
}

fn round(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

fn ratio(part: u64, whole: u64) -> f64 {
    if whole == 0 {
        0.0
    } else {
        part as f64 / whole as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scored(candidate: Candidate) -> DocScore {
        let reference = [Page::blank(10, 10)];
        score(Kind::Hwp, "source", "set", &reference, &candidate).0
    }

    #[test]
    fn a_tied_shift_goes_to_the_nearest_offset_on_the_page() {
        let inked = |pixels: &[(usize, usize)]| {
            let mut page = Page::blank(32, 32);
            for &(x, y) in pixels {
                page.gray[y * page.width + x] = 0;
            }
            page
        };
        let reference = [inked(&[(15, 16), (20, 15)])];
        let candidate = Candidate::Rendered(vec![inked(&[(15, 15)])]);
        let document = score(Kind::Hwp, "source", "set", &reference, &candidate).0;
        assert_eq!(DocRow::new(0, &document).best_shift, (0, 1));
    }

    #[test]
    fn a_failed_render_is_a_page_count_mismatch_with_no_precision() {
        let rendered = scored(Candidate::Rendered(vec![Page::blank(10, 10)]));
        let failed = scored(Candidate::Failed("render:panic".to_string()));
        let both = group(&[&rendered, &failed]);
        assert_eq!(both.page_count_match, 0.5);
        assert_eq!(both.text_precision, 0.5);
        let row = serde_json::to_value(DocRow::new(0, &failed)).unwrap();
        assert!(row["candidate_pages"].is_null(), "{row}");
        assert_eq!(row["failure"], "render:panic");
        assert_eq!(row["text_precision"], 0.0);
    }
}

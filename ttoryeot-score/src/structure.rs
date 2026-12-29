use crate::metric::normalized;
use serde::Serialize;

#[derive(Clone, Debug)]
pub struct Glyph {
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub size: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rule {
    pub at: f64,
    pub from: f64,
    pub to: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Box2 {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    pub ink: Box2,
    pub origin: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Raw {
    pub glyphs: Vec<Glyph>,
    pub horizontal: Vec<Rule>,
    pub vertical: Vec<Rule>,
    pub dots: [Vec<Rule>; 2],
    pub images: Vec<Box2>,
    pub outline_glyphs: Vec<Outline>,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub text: String,
    pub y: f64,
    pub x: f64,
    pub glyphs: Vec<Glyph>,
}

impl Line {
    fn of(glyphs: Vec<Glyph>) -> Line {
        Line {
            text: glyphs
                .iter()
                .flat_map(|glyph| normalized(&glyph.text))
                .collect(),
            y: glyphs[0].y,
            x: glyphs[0].x,
            glyphs,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Structure {
    pub lines: Vec<Line>,
    pub horizontal: Vec<Rule>,
    pub vertical: Vec<Rule>,
    pub images: Vec<Box2>,
    pub outline_glyphs: Vec<Outline>,
}

impl Structure {
    fn outlines_beside(&self, line: &Line) -> usize {
        let (first, last) = (&line.glyphs[0], &line.glyphs[line.glyphs.len() - 1]);
        let size = first.size.max(last.size);
        let (mut from, mut to) = (first.x, last.x + last.size);
        let mut left: Vec<&Outline> = self
            .outline_glyphs
            .iter()
            .filter(|b| on_baseline(&b.ink, line.y, size))
            .collect();
        let before = left.len();
        loop {
            let (near, far): (Vec<&Outline>, Vec<&Outline>) = left
                .into_iter()
                .partition(|b| b.ink.x1 > from - size && b.ink.x0.min(b.origin) < to + size);
            left = far;
            if near.is_empty() {
                break;
            }
            for b in near {
                from = from.min(b.ink.x0);
                to = to.max(b.ink.x1);
            }
        }
        before - left.len()
    }

    fn outlined(&self, glyph: &Glyph, from: f64, to: f64) -> bool {
        self.outline_glyphs.iter().any(|Outline { ink: b, .. }| {
            let overlap = to.min(b.x1) - from.max(b.x0);
            overlap > OUTLINE_OVERLAP
                && overlap * 2.0 > b.x1 - b.x0
                && on_baseline(b, glyph.y, glyph.size)
        })
    }
}

fn on_baseline(b: &Box2, y: f64, size: f64) -> bool {
    b.y1 > y - 0.8 * size && b.y0 < y + OUTLINE_SLACK
}

const OUTLINE_SLACK: f64 = 3.0;
const OUTLINE_OVERLAP: f64 = 0.3;

const SAME_BASELINE: f64 = 0.1;
const RULE_THICKNESS: f64 = 2.5;
const RULE_LENGTH: f64 = 3.0;
const RULE_JOIN: f64 = 0.6;
const RULE_SAME_PLACE: f64 = 0.54;
const DOT_GAP: f64 = 2.0;

pub const PLACE_TOLERANCE: f64 = 1.0;

impl Raw {
    pub fn structure(self) -> Structure {
        let [dots_h, dots_v] = self.dots;
        Structure {
            lines: lines(self.glyphs),
            horizontal: with_dotted(self.horizontal, dots_h),
            vertical: with_dotted(self.vertical, dots_v),
            images: self.images,
            outline_glyphs: self.outline_glyphs,
        }
    }

    pub fn add_rule(&mut self, bounds: Box2) {
        let (width, height) = (bounds.x1 - bounds.x0, bounds.y1 - bounds.y0);
        let horizontal = Rule {
            at: (bounds.y0 + bounds.y1) / 2.0,
            from: bounds.x0,
            to: bounds.x1,
        };
        let vertical = Rule {
            at: (bounds.x0 + bounds.x1) / 2.0,
            from: bounds.y0,
            to: bounds.y1,
        };
        if height <= RULE_THICKNESS && width >= RULE_LENGTH {
            self.horizontal.push(horizontal);
        } else if width <= RULE_THICKNESS && height >= RULE_LENGTH {
            self.vertical.push(vertical);
        } else if height <= width / 2.0 && width > 0.0 {
            self.dots[0].push(horizontal);
        } else if width <= height / 2.0 && height > 0.0 {
            self.dots[1].push(vertical);
        }
    }
}

fn lines(mut glyphs: Vec<Glyph>) -> Vec<Line> {
    glyphs.retain(|glyph| normalized(&glyph.text).next().is_some());
    glyphs.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
    let mut groups: Vec<Vec<Glyph>> = Vec::new();
    for glyph in glyphs {
        match groups.last_mut() {
            Some(group)
                if (glyph.y - group[0].y).abs()
                    <= SAME_BASELINE * glyph.size.max(group[0].size).max(1.0) =>
            {
                group.push(glyph)
            }
            _ => groups.push(vec![glyph]),
        }
    }
    groups
        .into_iter()
        .map(|mut group| {
            group.sort_by(|a, b| a.x.total_cmp(&b.x));
            let mut kept: Vec<Glyph> = Vec::with_capacity(group.len());
            for glyph in group {
                let copy = kept.iter().rev().any(|other| {
                    other.text == glyph.text
                        && (glyph.x - other.x).abs()
                            <= SAME_BASELINE * glyph.size.max(other.size).max(1.0)
                });
                if !copy {
                    kept.push(glyph);
                }
            }
            Line::of(kept)
        })
        .collect()
}

fn with_dotted(mut rules: Vec<Rule>, dots: Vec<Rule>) -> Vec<Rule> {
    rules.extend(
        joined(dots, DOT_GAP)
            .into_iter()
            .filter(|rule| rule.to - rule.from >= RULE_LENGTH),
    );
    joined(rules, RULE_JOIN)
}

fn joined(mut rules: Vec<Rule>, gap: f64) -> Vec<Rule> {
    rules.sort_by(|a, b| a.at.total_cmp(&b.at).then(a.from.total_cmp(&b.from)));
    let mut out: Vec<Rule> = Vec::new();
    let mut start = 0;
    while start < rules.len() {
        let mut end = start + 1;
        while end < rules.len() && rules[end].at - rules[start].at <= RULE_SAME_PLACE {
            end += 1;
        }
        let mut row = rules[start..end].to_vec();
        row.sort_by(|a, b| a.from.total_cmp(&b.from));
        let at = row.iter().map(|rule| rule.at).sum::<f64>() / row.len() as f64;
        let mut current: Option<Rule> = None;
        for rule in row {
            match &mut current {
                Some(open) if rule.from <= open.to + gap => open.to = open.to.max(rule.to),
                _ => {
                    out.extend(current.take());
                    current = Some(Rule { at, ..rule });
                }
            }
        }
        out.extend(current);
        start = end;
    }
    out
}

#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Diff {
    pub reference_lines: usize,
    pub candidate_lines: usize,
    pub line_break: usize,
    pub page_break: usize,
    pub line_y: usize,
    pub line_x: usize,
    pub rules: usize,
    pub images: usize,
    pub max_line_dy: f64,
    pub max_line_dx: f64,
    pub max_rule_shift: f64,
    pub outlined_lines: usize,
    pub pages: Vec<[usize; 6]>,
}

impl Diff {
    pub fn total(&self) -> usize {
        self.line_break + self.page_break + self.line_y + self.line_x + self.rules + self.images
    }
}

type PageLines = Vec<(usize, Line)>;

fn comparable_lines(
    reference: &[&Structure],
    candidate: &[&Structure],
) -> (PageLines, PageLines, usize) {
    let empty = Structure::default();
    let mut outlined = 0;
    let mut flat = |pages: &[&Structure], other: &[&Structure]| -> PageLines {
        let mut out = Vec::new();
        for (page, structure) in pages.iter().enumerate() {
            let facing = other.get(page).copied().unwrap_or(&empty);
            for line in &structure.lines {
                let glyphs = &line.glyphs;
                let seen: Vec<Glyph> = glyphs
                    .iter()
                    .enumerate()
                    .filter(|(index, glyph)| {
                        let to = glyphs
                            .get(index + 1)
                            .map_or(f64::INFINITY, |next| next.x)
                            .min(glyph.x + glyph.size);
                        !structure.outlined(glyph, glyph.x, glyph.x + glyph.size / 2.0)
                            && !facing.outlined(glyph, glyph.x, to)
                    })
                    .map(|(_, glyph)| glyph.clone())
                    .collect();
                let hidden = glyphs.len() - seen.len() + structure.outlines_beside(line);
                if seen.len() < hidden {
                    outlined += 1;
                } else if seen.len() == line.glyphs.len() {
                    out.push((page, line.clone()));
                } else {
                    out.push((page, Line::of(seen)));
                }
            }
        }
        out
    };
    let expected = flat(reference, candidate);
    let actual = flat(candidate, reference);
    let split_expected = split_like(&expected, &actual);
    let split_actual = split_like(&actual, &expected);
    (split_expected, split_actual, outlined)
}

fn split_like(lines: &PageLines, other: &PageLines) -> PageLines {
    let mut out = Vec::with_capacity(lines.len());
    for (page, line) in lines {
        let facing: Vec<&Line> = other
            .iter()
            .filter(|(other_page, _)| other_page == page)
            .map(|(_, other)| other)
            .collect();
        match pieces(line, &facing) {
            Some(mut pieces) if pieces.len() > 1 => {
                let top = |piece: &Line| {
                    piece
                        .glyphs
                        .iter()
                        .map(|glyph| glyph.y)
                        .fold(f64::INFINITY, f64::min)
                };
                pieces.sort_by(|a, b| top(a).total_cmp(&top(b)).then(a.x.total_cmp(&b.x)));
                out.extend(pieces.into_iter().map(|piece| (*page, piece)))
            }
            _ => out.push((*page, line.clone())),
        }
    }
    out
}

fn pieces(line: &Line, facing: &[&Line]) -> Option<Vec<Line>> {
    let glyphs = &line.glyphs;
    let mut out = Vec::new();
    let mut start = 0;
    while start < glyphs.len() {
        let first = &glyphs[start];
        let end = facing.iter().find_map(|other| {
            if (other.x - first.x).abs() > PLACE_TOLERANCE
                || (other.y - first.y).abs() > PLACE_TOLERANCE
            {
                return None;
            }
            let mut text = String::new();
            for (index, glyph) in glyphs.iter().enumerate().skip(start) {
                text.extend(normalized(&glyph.text));
                if text.len() >= other.text.len() {
                    return (text == other.text).then_some(index + 1);
                }
            }
            None
        })?;
        out.push(Line::of(glyphs[start..end].to_vec()));
        start = end;
    }
    Some(out)
}

pub struct Comparison {
    expected: PageLines,
    actual: PageLines,
    pairs: Vec<(usize, usize)>,
    outlined_lines: usize,
    pages: Vec<Shapes>,
}

struct Shapes {
    horizontal: Unmatched<Rule>,
    vertical: Unmatched<Rule>,
    images: Unmatched<Box2>,
}

struct Unmatched<T> {
    reference: Vec<T>,
    candidate: Vec<T>,
    largest_shift: f64,
}

impl<T> Unmatched<T> {
    fn count(&self) -> usize {
        self.reference.len() + self.candidate.len()
    }
}

pub fn compare(reference: &[&Structure], candidate: &[&Structure]) -> Comparison {
    let (expected, actual, outlined_lines) = comparable_lines(reference, candidate);
    let pairs = lcs(&expected, &actual);
    let empty = Structure::default();
    let pages = (0..reference.len().max(candidate.len()))
        .map(|page| {
            let left = reference.get(page).copied().unwrap_or(&empty);
            let right = candidate.get(page).copied().unwrap_or(&empty);
            Shapes {
                horizontal: unmatched(&left.horizontal, &right.horizontal, rule_close, rule_shift),
                vertical: unmatched(&left.vertical, &right.vertical, rule_close, rule_shift),
                images: unmatched(&left.images, &right.images, box_close, |_, _| 0.0),
            }
        })
        .collect();
    Comparison {
        expected,
        actual,
        pairs,
        outlined_lines,
        pages,
    }
}

impl Comparison {
    fn unpaired(&self) -> [(&'static str, Vec<&(usize, Line)>); 2] {
        let mut seen_left = vec![false; self.expected.len()];
        let mut seen_right = vec![false; self.actual.len()];
        for &(left, right) in &self.pairs {
            seen_left[left] = true;
            seen_right[right] = true;
        }
        [
            ("R", &self.expected, seen_left),
            ("C", &self.actual, seen_right),
        ]
        .map(|(side, lines, seen)| {
            let lines = lines
                .iter()
                .zip(seen)
                .filter(|(_, seen)| !seen)
                .map(|(line, _)| line)
                .collect();
            (side, lines)
        })
    }

    pub fn diff(&self) -> Diff {
        let mut diff = Diff {
            reference_lines: self.expected.len(),
            candidate_lines: self.actual.len(),
            outlined_lines: self.outlined_lines,
            pages: vec![[0; 6]; self.pages.len()],
            ..Diff::default()
        };
        for &(left, right) in &self.pairs {
            let ((page, line), (other_page, other)) = (&self.expected[left], &self.actual[right]);
            if page == other_page {
                diff.max_line_dy = diff.max_line_dy.max((line.y - other.y).abs());
                diff.max_line_dx = diff.max_line_dx.max((line.x - other.x).abs());
            }
            if page != other_page {
                diff.page_break += 1;
                diff.pages[*page][1] += 1;
            } else if (line.y - other.y).abs() > PLACE_TOLERANCE {
                diff.line_y += 1;
                diff.pages[*page][2] += 1;
            } else if (line.x - other.x).abs() > PLACE_TOLERANCE {
                diff.line_x += 1;
                diff.pages[*page][3] += 1;
            }
        }
        for (_, lines) in self.unpaired() {
            for (page, _) in lines {
                diff.line_break += 1;
                diff.pages[*page][0] += 1;
            }
        }
        for (page, shapes) in self.pages.iter().enumerate() {
            let rules = shapes.horizontal.count() + shapes.vertical.count();
            let images = shapes.images.count();
            diff.max_rule_shift = diff
                .max_rule_shift
                .max(shapes.horizontal.largest_shift)
                .max(shapes.vertical.largest_shift);
            diff.rules += rules;
            diff.images += images;
            diff.pages[page][4] += rules;
            diff.pages[page][5] += images;
        }
        diff
    }

    pub fn report(&self) -> String {
        use std::fmt::Write;
        let mut out = String::new();
        for &(left, right) in &self.pairs {
            let ((page, a), (other_page, b)) = (&self.expected[left], &self.actual[right]);
            if page != other_page
                || (a.y - b.y).abs() > PLACE_TOLERANCE
                || (a.x - b.x).abs() > PLACE_TOLERANCE
            {
                let _ = writeln!(
                    out,
                    "moved p{page}->{other_page} y {:.2}->{:.2} x {:.2}->{:.2} {}",
                    a.y, b.y, a.x, b.x, a.text
                );
            }
        }
        for (side, lines) in self.unpaired() {
            for (page, line) in lines {
                let _ = writeln!(
                    out,
                    "{side} p{page} y {:.2} x {:.2} {}",
                    line.y, line.x, line.text
                );
            }
        }
        for (page, shapes) in self.pages.iter().enumerate() {
            for (kind, rules) in [("h", &shapes.horizontal), ("v", &shapes.vertical)] {
                for (side, items) in [("R", &rules.reference), ("C", &rules.candidate)] {
                    for rule in items {
                        let _ = writeln!(
                            out,
                            "{side} p{page} {kind} at {:.2} {:.2}..{:.2}",
                            rule.at, rule.from, rule.to
                        );
                    }
                }
            }
            for (side, items) in [
                ("R", &shapes.images.reference),
                ("C", &shapes.images.candidate),
            ] {
                for b in items {
                    let _ = writeln!(
                        out,
                        "{side} p{page} img {:.2},{:.2} {:.2},{:.2}",
                        b.x0, b.y0, b.x1, b.y1
                    );
                }
            }
        }
        out
    }
}

fn rule_close(a: &Rule, b: &Rule) -> bool {
    (a.at - b.at).abs() <= PLACE_TOLERANCE
        && (a.from - b.from).abs() <= PLACE_TOLERANCE
        && (a.to - b.to).abs() <= PLACE_TOLERANCE
}

fn rule_shift(a: &Rule, b: &Rule) -> f64 {
    (a.at - b.at).abs()
}

fn box_close(a: &Box2, b: &Box2) -> bool {
    [a.x0 - b.x0, a.y0 - b.y0, a.x1 - b.x1, a.y1 - b.y1]
        .iter()
        .all(|delta| delta.abs() <= PLACE_TOLERANCE)
}

fn unmatched<T: Copy>(
    left: &[T],
    right: &[T],
    close: fn(&T, &T) -> bool,
    shift: fn(&T, &T) -> f64,
) -> Unmatched<T> {
    let mut used = vec![false; right.len()];
    let mut reference = Vec::new();
    let mut largest_shift = 0.0f64;
    for item in left {
        match (0..right.len()).find(|&index| !used[index] && close(item, &right[index])) {
            Some(index) => {
                used[index] = true;
                largest_shift = largest_shift.max(shift(item, &right[index]));
            }
            None => reference.push(*item),
        }
    }
    let candidate = right
        .iter()
        .zip(&used)
        .filter(|(_, used)| !**used)
        .map(|(item, _)| *item)
        .collect();
    Unmatched {
        reference,
        candidate,
        largest_shift,
    }
}

fn lcs(left: &[(usize, Line)], right: &[(usize, Line)]) -> Vec<(usize, usize)> {
    let (n, m) = (left.len(), right.len());
    let same = |i: usize, j: usize| left[i].1.text == right[j].1.text;
    let mut below = vec![0u32; m + 1];
    let mut row = vec![0u32; m + 1];
    let mut skips_left = vec![0u64; (n * m).div_ceil(64)];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            row[j] = if same(i, j) {
                below[j + 1] + 1
            } else if below[j] >= row[j + 1] {
                let cell = i * m + j;
                skips_left[cell / 64] |= 1 << (cell % 64);
                below[j]
            } else {
                row[j + 1]
            };
        }
        std::mem::swap(&mut row, &mut below);
    }
    let (mut i, mut j, mut pairs) = (0, 0, Vec::new());
    while i < n && j < m {
        let cell = i * m + j;
        if same(i, j) {
            pairs.push((i, j));
            i += 1;
            j += 1;
        } else if skips_left[cell / 64] & (1 << (cell % 64)) != 0 {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyphs(text: &str, x: f64, y: f64) -> Vec<Glyph> {
        text.chars()
            .enumerate()
            .map(|(index, character)| Glyph {
                text: character.to_string(),
                x: x + 10.0 * index as f64,
                y,
                size: 10.0,
            })
            .collect()
    }

    fn page(lines: &[(&str, f64)]) -> Structure {
        Raw {
            glyphs: lines
                .iter()
                .flat_map(|(text, y)| glyphs(text, 50.0, *y))
                .collect(),
            ..Raw::default()
        }
        .structure()
    }

    #[test]
    fn glyphs_on_one_baseline_make_one_line_in_x_order() {
        let mut raw = Raw::default();
        raw.glyphs.extend(glyphs("다라", 70.0, 100.0));
        raw.glyphs.extend(glyphs("가나", 50.0, 100.4));
        raw.glyphs.extend(glyphs("마", 50.0, 120.0));
        let lines = raw.structure().lines;
        assert_eq!(
            lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>(),
            ["가나다라", "마"]
        );
    }

    #[test]
    fn identical_pages_have_no_structure_difference() {
        let a = page(&[("가나다", 100.0), ("라마", 120.0)]);
        assert_eq!(compare(&[&a], &[&a]).diff().total(), 0);
    }

    #[test]
    fn moved_break_counts_on_both_sides() {
        let a = page(&[("가나다", 100.0), ("라마", 120.0)]);
        let b = page(&[("가나", 100.0), ("다라마", 120.0)]);
        let diff = compare(&[&a], &[&b]).diff();
        assert_eq!(diff.line_break, 4);
        assert_eq!(diff.pages[0][0], 4);
    }

    #[test]
    fn line_pushed_to_next_page_is_a_page_break_difference() {
        let a = page(&[("가나", 100.0), ("다라", 120.0)]);
        let b1 = page(&[("가나", 100.0)]);
        let b2 = page(&[("다라", 100.0)]);
        let diff = compare(&[&a], &[&b1, &b2]).diff();
        assert_eq!((diff.page_break, diff.line_break), (1, 0));
    }

    #[test]
    fn shifted_line_beyond_tolerance_is_a_vertical_difference() {
        let a = page(&[("가나", 100.0), ("다라", 120.0)]);
        let near = page(&[("가나", 100.8), ("다라", 120.0)]);
        let far = page(&[("가나", 100.0), ("다라", 121.5)]);
        let diff = compare(&[&a], &[&near]).diff();
        assert_eq!(diff.total(), 0);
        assert!((diff.max_line_dy - 0.8).abs() < 1e-9);
        assert_eq!(compare(&[&a], &[&far]).diff().line_y, 1);
    }

    #[test]
    fn per_cell_borders_join_into_one_rule() {
        let mut raw = Raw::default();
        for x in [0.0, 50.0, 100.0] {
            raw.add_rule(Box2 {
                x0: x,
                y0: 99.8,
                x1: x + 50.0,
                y1: 100.2,
            });
        }
        let mut whole = Raw::default();
        whole.add_rule(Box2 {
            x0: 0.0,
            y0: 99.9,
            x1: 150.0,
            y1: 100.1,
        });
        let (a, b) = (raw.structure(), whole.structure());
        assert_eq!(a.horizontal.len(), 1);
        assert_eq!(compare(&[&a], &[&b]).diff().rules, 0);
    }

    #[test]
    fn double_line_strands_stay_apart_whatever_the_float_noise() {
        let strands = |gap: f64| {
            let mut raw = Raw::default();
            for y in [228.12, 228.12 + gap] {
                raw.add_rule(Box2 {
                    x0: 66.0,
                    y0: y - 0.12,
                    x1: 535.0,
                    y1: y + 0.12,
                });
            }
            raw.structure().horizontal.len()
        };
        assert_eq!(strands(0.599_975_6), 2);
        assert_eq!(strands(0.600_006_1), 2);
        assert_eq!(strands(0.48), 1);

        let mut pieces = Raw::default();
        for (y0, y1) in [(193.73, 227.53), (228.12, 301.94)] {
            pieces.add_rule(Box2 {
                x0: 65.57,
                y0,
                x1: 66.19,
                y1,
            });
        }
        assert_eq!(pieces.structure().vertical.len(), 1);
    }

    #[test]
    fn double_lines_at_measured_positions_pair_up() {
        let rules = |ats: &[f64], from: f64, to: f64| -> Vec<Rule> {
            ats.iter().map(|&at| Rule { at, from, to }).collect()
        };
        let pair = |left: Vec<Rule>, right: Vec<Rule>| {
            let reference = Structure {
                horizontal: with_dotted(left, Vec::new()),
                ..Structure::default()
            };
            let candidate = Structure {
                horizontal: with_dotted(right, Vec::new()),
                ..Structure::default()
            };
            compare(&[&reference], &[&candidate]).diff().rules
        };
        assert_eq!(
            pair(
                rules(&[227.28, 227.76, 228.12, 228.72], 66.12, 535.2),
                rules(
                    &[
                        227.2800048828125,
                        227.8799948828125,
                        228.2399948828125,
                        228.8400048828125
                    ],
                    65.57,
                    535.46
                ),
            ),
            0
        );
        assert_eq!(
            pair(
                rules(&[535.3199999999999, 535.92], 193.32, 302.76),
                rules(&[535.32, 535.92], 193.3, 302.71),
            ),
            0
        );
    }

    #[test]
    fn shadow_copies_and_sub_point_offsets_stay_one_line() {
        let mut text = glyphs("AB", 10.0, 50.0);
        text.extend(glyphs("AB", 10.12, 50.12));
        text.extend(glyphs("CD", 40.0, 50.4));
        let lines = lines(text);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "ABCD");
    }

    fn at_ink_left(ink: Box2) -> Outline {
        Outline {
            origin: ink.x0,
            ink,
        }
    }

    #[test]
    fn only_glyphs_under_the_other_sides_outline_are_left_out() {
        let mut reference = page(&[("노인", 100.0)]);
        reference.lines[0] = Line::of(glyphs("노인", 72.0, 100.0));
        reference.outline_glyphs.push(at_ink_left(Box2 {
            x0: 51.0,
            y0: 90.0,
            x1: 61.0,
            y1: 101.0,
        }));
        let mut candidate = Raw::default();
        candidate.glyphs.extend(glyphs("①", 50.0, 100.0));
        candidate.glyphs.extend(glyphs("노인", 72.0, 100.0));
        let candidate = candidate.structure();
        let diff = compare(&[&reference], &[&candidate]).diff();
        assert_eq!((diff.total(), diff.outlined_lines), (0, 0));
        let glyph = &glyphs("노", 61.0, 100.0)[0];
        assert!(!reference.outlined(glyph, 61.0, 71.0));
        assert!(reference.outlined(glyph, 48.5, 58.5));
    }

    #[test]
    fn glyph_before_a_space_keeps_clear_of_an_outlined_comma_after_it() {
        let glyph = |text: &str, x: f64| Glyph {
            text: text.to_string(),
            x,
            y: 100.0,
            size: 10.0,
        };
        let reference = Raw {
            glyphs: vec![glyph("가", 50.0), glyph("나", 80.0)],
            outline_glyphs: vec![at_ink_left(Box2 {
                x0: 65.0,
                y0: 98.0,
                x1: 68.0,
                y1: 102.0,
            })],
            ..Raw::default()
        }
        .structure();
        let candidate = Raw {
            glyphs: vec![glyph("가", 50.0), glyph(",", 64.0), glyph("나", 80.0)],
            ..Raw::default()
        }
        .structure();
        assert_eq!(compare(&[&reference], &[&candidate]).diff().total(), 0);
    }

    #[test]
    fn own_outlined_comma_under_tight_spacing_keeps_the_glyph_before_it() {
        let glyph = |text: &str, x: f64| Glyph {
            text: text.to_string(),
            x,
            y: 100.0,
            size: 10.0,
        };
        let comma = Box2 {
            x0: 58.0,
            y0: 98.0,
            x1: 60.0,
            y1: 102.0,
        };
        let reference = Raw {
            glyphs: vec![glyph("가", 41.0), glyph("나", 50.0), glyph("다", 70.0)],
            outline_glyphs: vec![at_ink_left(comma)],
            ..Raw::default()
        }
        .structure();
        let candidate = Raw {
            glyphs: vec![
                glyph("가", 41.0),
                glyph("나", 50.0),
                glyph(",", 58.0),
                glyph("다", 70.0),
            ],
            ..Raw::default()
        }
        .structure();
        assert_eq!(compare(&[&reference], &[&candidate]).diff().total(), 0);
    }

    #[test]
    fn outline_above_the_baseline_counts_and_a_neighbours_edge_does_not() {
        let glyph = &glyphs("가", 50.0, 100.0)[0];
        let quote = Box2 {
            x0: 51.0,
            y0: 91.0,
            x1: 53.0,
            y1: 94.0,
        };
        let neighbour = Box2 {
            x0: 59.0,
            y0: 92.0,
            x1: 65.0,
            y1: 100.0,
        };
        let page = |b: Box2| Structure {
            outline_glyphs: vec![at_ink_left(b)],
            ..Structure::default()
        };
        assert!(page(quote).outlined(glyph, 50.0, 60.0));
        assert!(!page(neighbour).outlined(glyph, 50.0, 60.0));
    }

    #[test]
    fn bullet_before_a_word_drawn_in_outlines_is_left_out_on_both_sides() {
        let glyph = |text: &str, x: f64| Glyph {
            text: text.to_string(),
            x,
            y: 100.0,
            size: 10.0,
        };
        let outline = |x0: f64| Box2 {
            x0,
            y0: 91.0,
            x1: x0 + 10.0,
            y1: 100.0,
        };
        let reference = Raw {
            glyphs: vec![glyph("□", 50.0)],
            outline_glyphs: vec![at_ink_left(outline(68.0)), at_ink_left(outline(83.0))],
            ..Raw::default()
        }
        .structure();
        let candidate = Raw {
            glyphs: vec![glyph("□", 50.0), glyph("개", 67.0), glyph("요", 82.0)],
            ..Raw::default()
        }
        .structure();
        let diff = compare(&[&reference], &[&candidate]).diff();
        assert_eq!((diff.total(), diff.outlined_lines), (0, 2));
    }

    #[test]
    fn bracket_inked_at_the_right_of_its_cell_still_joins_the_outlined_line() {
        let glyph = |text: &str, x: f64| Glyph {
            text: text.to_string(),
            x,
            y: 100.0,
            size: 10.0,
        };
        let outline = |x0: f64, origin: f64| Outline {
            ink: Box2 {
                x0,
                y0: 91.0,
                x1: x0 + 3.0,
                y1: 100.0,
            },
            origin,
        };
        let reference = Raw {
            glyphs: vec![glyph("○", 50.0)],
            outline_glyphs: vec![outline(71.0, 64.0), outline(75.0, 74.0)],
            ..Raw::default()
        }
        .structure();
        let candidate = Raw {
            glyphs: vec![glyph("○", 50.0), glyph("「", 64.0), glyph("법", 74.0)],
            ..Raw::default()
        }
        .structure();
        let diff = compare(&[&reference], &[&candidate]).diff();
        assert_eq!((diff.total(), diff.outlined_lines), (0, 2));
    }

    #[test]
    fn neighbouring_cells_on_either_side_of_the_baseline_edge_compare_piece_by_piece() {
        let mut reference = glyphs("만풍배", 50.0, 100.0);
        reference.extend(glyphs("과수", 150.0, 98.9));
        let mut candidate = glyphs("만풍배", 50.0, 100.0);
        candidate.extend(glyphs("과수", 150.0, 99.1));
        let reference = Raw {
            glyphs: reference,
            ..Raw::default()
        }
        .structure();
        let candidate = Raw {
            glyphs: candidate,
            ..Raw::default()
        }
        .structure();
        assert_eq!((reference.lines.len(), candidate.lines.len()), (2, 1));
        assert_eq!(compare(&[&reference], &[&candidate]).diff().total(), 0);
        let moved = page(&[("만풍배과", 100.0)]);
        assert!(compare(&[&reference], &[&moved]).diff().line_break > 0);
    }

    #[test]
    fn dotted_line_drawn_dot_by_dot_is_one_rule() {
        let mut dots = Raw::default();
        for step in 0..50 {
            let y = 100.0 + f64::from(step) * 1.2;
            dots.add_rule(Box2 {
                x0: 60.0,
                y0: y,
                x1: 60.0,
                y1: y + 0.48,
            });
        }
        let mut whole = Raw::default();
        whole.add_rule(Box2 {
            x0: 60.0,
            y0: 100.0,
            x1: 60.0,
            y1: 159.28,
        });
        let (a, b) = (dots.structure(), whole.structure());
        assert_eq!(a.vertical.len(), 1);
        assert_eq!(compare(&[&a], &[&b]).diff().rules, 0);
        let mut lone = Raw::default();
        lone.add_rule(Box2 {
            x0: 10.0,
            y0: 10.0,
            x1: 12.0,
            y1: 10.0,
        });
        assert!(lone.structure().horizontal.is_empty());
    }

    #[test]
    fn taller_row_moves_a_rule() {
        let mut a = Raw::default();
        a.add_rule(Box2 {
            x0: 0.0,
            y0: 100.0,
            x1: 150.0,
            y1: 100.4,
        });
        let mut b = Raw::default();
        b.add_rule(Box2 {
            x0: 0.0,
            y0: 102.0,
            x1: 150.0,
            y1: 102.4,
        });
        assert_eq!(
            compare(&[&a.structure()], &[&b.structure()]).diff().rules,
            2
        );
    }

    fn full_table_lcs(left: &[(usize, Line)], right: &[(usize, Line)]) -> Vec<(usize, usize)> {
        let (n, m) = (left.len(), right.len());
        let mut table = vec![vec![0u32; m + 1]; n + 1];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                table[i][j] = if left[i].1.text == right[j].1.text {
                    table[i + 1][j + 1] + 1
                } else {
                    table[i + 1][j].max(table[i][j + 1])
                };
            }
        }
        let (mut i, mut j, mut pairs) = (0, 0, Vec::new());
        while i < n && j < m {
            if left[i].1.text == right[j].1.text {
                pairs.push((i, j));
                i += 1;
                j += 1;
            } else if table[i + 1][j] >= table[i][j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
        pairs
    }

    #[test]
    fn lcs_picks_the_same_pairs_as_the_full_table() {
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut below = |bound: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % bound
        };
        for _ in 0..500 {
            let alphabet = 1 + below(5);
            let mut side = || -> PageLines {
                (0..below(150))
                    .map(|_| {
                        let text = char::from(b'a' + below(alphabet) as u8).to_string();
                        (0, Line::of(glyphs(&text, 0.0, 0.0)))
                    })
                    .collect()
            };
            let (left, right) = (side(), side());
            assert_eq!(lcs(&left, &right), full_table_lcs(&left, &right));
        }
    }
}

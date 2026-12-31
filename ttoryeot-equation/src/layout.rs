use super::script::{Accent, BigOp, Cls, Face, Glyphs, GridKind, Node, rows_of};
use crate::Metrics;

const ASCENT: f32 = 0.8;
const DESCENT: f32 = 0.2;
const AXIS: f32 = 0.3;
const SCRIPT_SCALE: f32 = 0.673;
const SUP_RISE: f32 = 0.44;
const SUB_DROP: f32 = 0.35;
const BAR_THICKNESS: f32 = 0.045;
const FRAC_GAP: f32 = 0.135;
const FRAC_PAD: f32 = 0.13;
const FRAC_MARGIN: f32 = 0.12;
const ROW_GAP: f32 = 0.078;
const BIN_SPACE: f32 = 0.12;
const REL_SPACE: f32 = 0.16;

#[derive(Clone)]
pub struct Run {
    pub text: String,
    pub face: Face,
    pub size: f32,
    pub x: f32,
    pub y: f32,
    pub vs: f32,
}

#[derive(Clone, Copy)]
pub struct Rule {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy)]
pub struct Seg {
    pub a: (f32, f32),
    pub b: (f32, f32),
    pub width: f32,
}

#[derive(Default, Clone)]
pub struct Frame {
    pub width: f32,
    pub asc: f32,
    pub desc: f32,
    pub runs: Vec<Run>,
    pub rules: Vec<Rule>,
    pub segs: Vec<Seg>,
}

impl Frame {
    fn put(&mut self, mut other: Frame, x: f32, y: f32) {
        for run in &mut other.runs {
            run.x += x;
            run.y += y;
        }
        for rule in &mut other.rules {
            rule.x += x;
            rule.y += y;
        }
        for seg in &mut other.segs {
            seg.a = (seg.a.0 + x, seg.a.1 + y);
            seg.b = (seg.b.0 + x, seg.b.1 + y);
        }
        absorb(&mut self.runs, other.runs);
        absorb(&mut self.rules, other.rules);
        absorb(&mut self.segs, other.segs);
        self.asc = self.asc.max(other.asc - y);
        self.desc = self.desc.max(other.desc + y);
    }
}

fn absorb<T>(into: &mut Vec<T>, mut from: Vec<T>) {
    if into.is_empty() {
        *into = from;
    } else {
        into.append(&mut from);
    }
}

pub(super) struct Layout<'a, M> {
    pub(super) metrics: &'a mut M,
    pub(super) glyphs: Glyphs,
}

impl<M: Metrics> Layout<'_, M> {
    fn atom(&mut self, text: &str, face: Face, size: f32) -> Frame {
        let width = self.metrics.width(text, face, size);
        Frame {
            width,
            asc: ASCENT * size,
            desc: DESCENT * size,
            runs: vec![Run {
                text: text.to_string(),
                face,
                size,
                x: 0.0,
                y: 0.0,
                vs: 1.0,
            }],
            rules: Vec::new(),
            segs: Vec::new(),
        }
    }

    fn frame(&mut self, node: &Node, size: f32) -> (Frame, Cls) {
        match node {
            Node::Atom(text, face, class) => (self.atom(text, *face, size), *class),
            Node::Space(amount) => (
                Frame {
                    width: amount * size,
                    ..Frame::default()
                },
                Cls::Ord,
            ),
            Node::Group(list) => (self.seq(list, size), Cls::Ord),
            Node::Amp | Node::RowSep => (Frame::default(), Cls::Ord),
            Node::Script(base, sub, sup) => {
                let (boxed, class) = self.frame(base, size);
                (
                    self.scripts(boxed, sub.as_deref(), sup.as_deref(), size),
                    class,
                )
            }
            Node::Frac(numerator, denominator, bar) => {
                (self.frac(numerator, denominator, *bar, size), Cls::Ord)
            }
            Node::Root(content, index) => (self.root(content, index.as_deref(), size), Cls::Ord),
            Node::Fence(left, inner, right) => (self.fence(*left, inner, *right, size), Cls::Ord),
            Node::Grid(kind, cells) => (self.grid(*kind, cells, size), Cls::Ord),
            Node::BigOp(operator, sub, sup) => (
                self.bigop(*operator, sub.as_deref(), sup.as_deref(), size),
                Cls::Ord,
            ),
            Node::Accent(accent, inner) => (self.accent(*accent, inner, size), Cls::Ord),
        }
    }

    fn boxed(&mut self, node: &Node, size: f32) -> Frame {
        self.frame(node, size).0
    }

    pub(super) fn seq(&mut self, nodes: &[Node], size: f32) -> Frame {
        if nodes.iter().any(|node| matches!(node, Node::RowSep)) {
            return self.grid(GridKind::Lpile, &rows_of(nodes), size);
        }
        let mut out = Frame {
            asc: ASCENT * size,
            desc: DESCENT * size,
            ..Frame::default()
        };
        let mut previous: Option<Cls> = None;
        let mut x = 0.0;
        for node in nodes {
            match node {
                Node::Amp => continue,
                Node::Space(amount) => {
                    x += amount * size;
                    continue;
                }
                _ => {}
            }
            let (placed, mut class) = self.frame(node, size);
            if class == Cls::Bin
                && (previous.is_none()
                    || matches!(previous, Some(Cls::Bin | Cls::Rel | Cls::Open | Cls::Punct)))
            {
                class = Cls::Ord;
            }
            if let Some(before) = previous {
                x += spacing(before, class) * size;
            }
            let width = placed.width;
            out.put(placed, x, 0.0);
            x += width;
            previous = Some(class);
        }
        out.width = x;
        out
    }

    fn scripts(&mut self, base: Frame, sub: Option<&Node>, sup: Option<&Node>, size: f32) -> Frame {
        let (base_width, base_asc, base_desc) = (base.width, base.asc, base.desc);
        let mut out = Frame::default();
        out.put(base, 0.0, 0.0);
        let script_size = size * SCRIPT_SCALE;
        let upper = sup.map(|node| self.boxed(node, script_size));
        let lower = sub.map(|node| self.boxed(node, script_size));
        let mut rise = (SUP_RISE * size).max(base_asc - 0.36 * size);
        let mut drop = (SUB_DROP * size).max(base_desc + 0.15 * size);
        if let (Some(upper), Some(lower)) = (&upper, &lower) {
            let required = upper.desc + lower.asc + ROW_GAP * size;
            let shift = (required - rise - drop).max(0.0) / 2.0;
            rise += shift;
            drop += shift;
        }
        let mut width = 0.0f32;
        if let Some(placed) = upper {
            width = width.max(placed.width);
            out.put(placed, base_width, -rise);
        }
        if let Some(placed) = lower {
            width = width.max(placed.width);
            out.put(placed, base_width, drop);
        }
        out.width = base_width + width;
        out
    }

    fn frac(&mut self, numerator: &Node, denominator: &Node, bar: bool, size: f32) -> Frame {
        let top = self.boxed(numerator, size);
        let bottom = self.boxed(denominator, size);
        let pad = FRAC_PAD * size;
        let thickness = BAR_THICKNESS * size;
        let gap = FRAC_GAP * size;
        let axis = AXIS * size;
        let margin = FRAC_MARGIN * size;
        let width = top.width.max(bottom.width) + 2.0 * pad;
        let mut out = Frame::default();
        let top_x = margin + (width - top.width) / 2.0;
        let top_y = -(axis + thickness / 2.0 + gap + top.desc);
        out.put(top, top_x, top_y);
        let bottom_x = margin + (width - bottom.width) / 2.0;
        let bottom_y = -axis + thickness / 2.0 + gap + bottom.asc;
        out.put(bottom, bottom_x, bottom_y);
        if bar {
            out.rules.push(Rule {
                x: margin,
                y: -axis - thickness / 2.0,
                width,
                height: thickness,
            });
        }
        out.width = width + 2.0 * margin;
        out
    }

    fn root(&mut self, content: &Node, index: Option<&Node>, size: f32) -> Frame {
        let inner = self.boxed(content, size);
        let thickness = BAR_THICKNESS * size;
        let radical_size = size * 1.04;
        let radical = self.glyphs.radical();
        let ink = self.metrics.ink(&radical, Face::math(), radical_size);
        let bar_top = -(inner.asc + 0.2 * size);
        let needed = inner.desc - bar_top;
        let stretch = if ink.height() > 0.0 {
            1.0f32.max(needed / ink.height())
        } else {
            1.0
        };
        let y = bar_top + ink.max_y * stretch;
        let mut out = Frame::default();
        let mut shift = 0.0f32;
        if let Some(index) = index {
            let placed = self.boxed(index, size * SCRIPT_SCALE * SCRIPT_SCALE);
            let right = ink.min_x + 0.35 * size;
            shift = (placed.width - right).max(0.0);
            let x = shift + right - placed.width;
            out.put(placed, x, -0.47 * size);
        }
        let content_x = shift + (ink.max_x - 0.1 * size).max(ink.min_x + 0.3 * size);
        let bar_x = (shift + ink.max_x - 0.03 * size).min(content_x);
        out.runs.push(Run {
            text: radical,
            face: Face::math(),
            size: radical_size,
            x: shift,
            y,
            vs: stretch,
        });
        out.rules.push(Rule {
            x: bar_x,
            y: bar_top,
            width: content_x + inner.width + 0.1 * size - bar_x,
            height: thickness,
        });
        let inner_width = inner.width;
        out.put(inner, content_x, 0.0);
        out.asc = out.asc.max(-bar_top);
        out.desc = out.desc.max(y - ink.min_y * stretch);
        out.width = content_x + inner_width + 0.16 * size;
        out
    }

    fn delim(&mut self, delimiter: char, content: &Frame, size: f32, full: bool) -> Frame {
        let (character, face) = self.glyphs.delimiter(delimiter);
        let ink = self.metrics.ink(&character, face, size);
        let needed = content.asc + content.desc;
        let mut ratio = 1.0f32;
        if ink.height() > 0.0 && needed > ink.height() * 1.05 {
            ratio = needed / ink.height();
        }
        let hs = if full { 1.0 } else { 1.0 + 0.4 * (ratio - 1.0) };
        let scaled = size * hs;
        let vs = ratio / hs;
        let center = (content.asc - content.desc) / 2.0;
        let y = ink.mid_y() * ratio - center;
        let width = self.metrics.width(&character, face, scaled);
        let mut out = Frame {
            width,
            ..Frame::default()
        };
        out.runs.push(Run {
            text: character,
            face,
            size: scaled,
            x: 0.0,
            y,
            vs,
        });
        out.asc = (ink.max_y * ratio - y).max(0.0);
        out.desc = (y - ink.min_y * ratio).max(0.0);
        out
    }

    fn fence(&mut self, left: Option<char>, inner: &Node, right: Option<char>, size: f32) -> Frame {
        let content = self.boxed(inner, size);
        let mut out = Frame {
            asc: content.asc,
            desc: content.desc,
            ..Frame::default()
        };
        let left = left.map(|left| self.delim(left, &content, size, false));
        let right = right.map(|right| self.delim(right, &content, size, false));
        let mut x = 0.0;
        if let Some(placed) = left {
            let width = placed.width;
            out.put(placed, 0.0, 0.0);
            x = width;
        }
        let content_width = content.width;
        out.put(content, x, 0.0);
        x += content_width;
        if let Some(placed) = right {
            let width = placed.width;
            out.put(placed, x, 0.0);
            x += width;
        }
        out.width = x;
        out
    }

    fn grid(&mut self, kind: GridKind, cells: &[Vec<Node>], size: f32) -> Frame {
        let mut placed: Vec<Vec<Frame>> = Vec::new();
        for row in cells {
            let mut line = Vec::new();
            for cell in row {
                line.push(self.boxed(cell, size));
            }
            placed.push(line);
        }
        let columns = placed.iter().map(Vec::len).max().unwrap_or(0);
        let mut widths = vec![0.0f32; columns];
        for row in &placed {
            for (index, cell) in row.iter().enumerate() {
                widths[index] = widths[index].max(cell.width);
            }
        }
        if kind == GridKind::Cases {
            for width in widths.iter_mut() {
                if *width == 0.0 {
                    *width = 0.46 * size;
                }
            }
        }
        let column_gap = match kind {
            GridKind::Eqalign => 0.0,
            GridKind::Matrix | GridKind::Pmatrix | GridKind::Bmatrix | GridKind::Dmatrix => {
                0.8 * size
            }
            GridKind::Cases | GridKind::Pile | GridKind::Lpile | GridKind::Rpile => 0.2 * size,
        };
        let row_asc: Vec<f32> = placed
            .iter()
            .map(|row| {
                row.iter()
                    .map(|cell| cell.asc)
                    .fold(ASCENT * size, f32::max)
            })
            .collect();
        let row_desc: Vec<f32> = placed
            .iter()
            .map(|row| {
                row.iter()
                    .map(|cell| cell.desc)
                    .fold(DESCENT * size, f32::max)
            })
            .collect();
        let gap = ROW_GAP * size;
        let height: f32 = row_asc
            .iter()
            .zip(&row_desc)
            .map(|(asc, desc)| asc + desc)
            .sum::<f32>()
            + gap * (placed.len().saturating_sub(1)) as f32;
        let top = -(AXIS * size + height / 2.0);
        let offsets: Vec<f32> = widths
            .iter()
            .scan(0.0, |next, width| {
                let offset = *next;
                *next += width + column_gap;
                Some(offset)
            })
            .collect();
        let mut body = Frame::default();
        let mut y = top;
        for (row_index, row) in placed.into_iter().enumerate() {
            y += row_asc[row_index];
            for (column, ((cell, width), x)) in
                row.into_iter().zip(&widths).zip(&offsets).enumerate()
            {
                let slack = width - cell.width;
                let dx = match kind {
                    GridKind::Cases | GridKind::Lpile => 0.0,
                    GridKind::Rpile => slack,
                    GridKind::Eqalign => {
                        if column % 2 == 0 {
                            slack
                        } else {
                            0.0
                        }
                    }
                    GridKind::Pile
                    | GridKind::Matrix
                    | GridKind::Pmatrix
                    | GridKind::Bmatrix
                    | GridKind::Dmatrix => slack / 2.0,
                };
                body.put(cell, x + dx, y);
            }
            y += row_desc[row_index] + gap;
        }
        body.width = widths.iter().sum::<f32>() + column_gap * columns.saturating_sub(1) as f32;
        body.asc = body.asc.max(-top);
        body.desc = body.desc.max(top + height);
        let fences = match kind {
            GridKind::Cases => (Some('{'), None),
            GridKind::Pmatrix => (Some('('), Some(')')),
            GridKind::Bmatrix => (Some('['), Some(']')),
            GridKind::Dmatrix => (Some('|'), Some('|')),
            GridKind::Pile
            | GridKind::Lpile
            | GridKind::Rpile
            | GridKind::Eqalign
            | GridKind::Matrix => (None, None),
        };
        if fences.0.is_none() && fences.1.is_none() {
            return body;
        }
        let left = fences.0.map(|left| self.delim(left, &body, size, true));
        let right = fences.1.map(|right| self.delim(right, &body, size, true));
        let mut out = Frame::default();
        let mut x = 0.0;
        if let Some(placed) = left {
            let width = placed.width;
            out.put(placed, 0.0, 0.0);
            x = width
                + if kind == GridKind::Cases {
                    0.0
                } else {
                    0.1 * size
                };
        }
        let body_width = body.width;
        out.put(body, x, 0.0);
        x += body_width;
        if let Some(placed) = right {
            x += 0.1 * size;
            let width = placed.width;
            out.put(placed, x, 0.0);
            x += width;
        }
        out.width = x;
        out
    }

    fn bigop(
        &mut self,
        operator: BigOp,
        sub: Option<&Node>,
        sup: Option<&Node>,
        size: f32,
    ) -> Frame {
        let script_size = size * SCRIPT_SCALE;
        let lower = sub.map(|node| self.boxed(node, script_size));
        let upper = sup.map(|node| self.boxed(node, script_size));
        let mut out = Frame::default();
        let Some((glyph, scale, limits)) = self.glyphs.bigop(operator) else {
            let operator = self.atom("lim", Face::math(), size * 1.2);
            let drop = 0.06 * size;
            let width = operator
                .width
                .max(lower.as_ref().map_or(0.0, |frame| frame.width))
                .max(upper.as_ref().map_or(0.0, |frame| frame.width));
            let (asc, desc) = (operator.asc, operator.desc);
            let x = (width - operator.width) / 2.0;
            out.put(operator, x, drop);
            if let Some(lower) = lower {
                let x = (width - lower.width) / 2.0;
                let y = drop + desc + lower.asc;
                out.put(lower, x, y);
            }
            if let Some(upper) = upper {
                let x = (width - upper.width) / 2.0;
                let y = drop - asc - upper.desc;
                out.put(upper, x, y);
            }
            out.width = width;
            return out;
        };
        let glyph_size = size * scale;
        let ink = self.metrics.ink(&glyph, Face::math(), glyph_size);
        let y = ink.mid_y() - AXIS * size;
        let operator_width = self.metrics.width(&glyph, Face::math(), glyph_size);
        let mut operator = Frame {
            width: operator_width,
            ..Frame::default()
        };
        operator.runs.push(Run {
            text: glyph,
            face: Face::math(),
            size: glyph_size,
            x: 0.0,
            y,
            vs: 1.0,
        });
        operator.asc = (ink.max_y - y).max(0.0);
        operator.desc = (y - ink.min_y).max(0.0);
        let ink_top = y - ink.max_y;
        let ink_bottom = y - ink.min_y;
        if limits {
            let width = operator
                .width
                .max(lower.as_ref().map_or(0.0, |frame| frame.width))
                .max(upper.as_ref().map_or(0.0, |frame| frame.width));
            let x = (width - operator.width) / 2.0;
            out.put(operator, x, 0.0);
            if let Some(lower) = lower {
                let x = (width - lower.width) / 2.0;
                let y = ink_bottom + 0.05 * size + lower.asc;
                out.put(lower, x, y);
            }
            if let Some(upper) = upper {
                let x = (width - upper.width) / 2.0;
                let y = ink_top - 0.05 * size - upper.desc;
                out.put(upper, x, y);
            }
            out.width = width;
        } else {
            out.put(operator, 0.0, 0.0);
            let mut width = operator_width;
            if let Some(lower) = lower {
                let x = operator_width * 0.59;
                width = width.max(x + lower.width);
                out.put(lower, x, ink_bottom + 0.21 * size);
            }
            if let Some(upper) = upper {
                let x = operator_width * 1.04;
                width = width.max(x + upper.width);
                out.put(upper, x, ink_top + 0.35 * size);
            }
            out.width = width;
        }
        out
    }

    fn accent(&mut self, accent: Accent, inner: &Node, size: f32) -> Frame {
        let content = self.boxed(inner, size);
        let mut out = Frame::default();
        let (content_width, content_asc, content_desc) = (content.width, content.asc, content.desc);
        out.put(content, 0.0, 0.0);
        out.width = content_width;
        let thickness = BAR_THICKNESS * size;
        match accent {
            Accent::Overline => {
                let y = -(content_asc + 0.18 * size);
                out.rules.push(Rule {
                    x: 0.0,
                    y: y - thickness,
                    width: content_width,
                    height: thickness,
                });
                out.asc = out.asc.max(-y + thickness);
            }
            Accent::Underline => {
                let y = content_desc + 0.06 * size;
                out.rules.push(Rule {
                    x: 0.0,
                    y,
                    width: content_width,
                    height: thickness,
                });
                out.desc = out.desc.max(y + thickness);
            }
            Accent::Vector => {
                let y = -(content_asc + 0.2 * size);
                let head = 0.18 * size;
                let width = 0.045 * size;
                out.segs.push(Seg {
                    a: (0.0, y),
                    b: (content_width, y),
                    width,
                });
                out.segs.push(Seg {
                    a: (content_width, y),
                    b: (content_width - head, y - head / 2.0),
                    width,
                });
                out.segs.push(Seg {
                    a: (content_width, y),
                    b: (content_width - head, y + head / 2.0),
                    width,
                });
                out.asc = out.asc.max(-y + head / 2.0);
            }
            Accent::Mark(mark) => {
                let glyph = self.glyphs.accent(mark);
                let ink = self.metrics.ink(&glyph, Face::math(), size);
                let y = -(content_asc + 0.04 * size) + ink.min_y;
                let width = self.metrics.width(&glyph, Face::math(), size);
                out.runs.push(Run {
                    text: glyph,
                    face: Face::math(),
                    size,
                    x: (content_width - width) / 2.0,
                    y,
                    vs: 1.0,
                });
                out.asc = out.asc.max(ink.max_y - y);
            }
        }
        out
    }
}

fn spacing(before: Cls, after: Cls) -> f32 {
    if before == Cls::Rel || after == Cls::Rel {
        return if before == after { 0.0 } else { REL_SPACE };
    }
    if before == Cls::Bin || after == Cls::Bin {
        return BIN_SPACE;
    }
    0.0
}

use super::record::{self, Flags};
use super::{Renderer, mm, object_pos, pt};
use crate::components::Kind;
use crate::scene::{self, ImageData, Item, PathOp, Rect};
use hwp_model::{
    Border, BorderFill, Caption, ImageFill, Paragraph, Picture, RunItem, Section, Shape,
};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Copy, Default)]
struct Stack<T> {
    items: [T; 3],
    len: u8,
}

impl<T: Copy + Default> Stack<T> {
    fn of<const N: usize>(values: [T; N]) -> Self {
        let mut stack = Self::default();
        for value in values {
            stack.push(value);
        }
        stack
    }

    fn push(&mut self, value: T) {
        if let Some(slot) = self.items.get_mut(usize::from(self.len)) {
            *slot = value;
            self.len += 1;
        }
    }
}

impl<T> std::ops::Deref for Stack<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.items[..usize::from(self.len)]
    }
}

impl<T> std::ops::DerefMut for Stack<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        &mut self.items[..usize::from(self.len)]
    }
}

#[derive(Clone, Copy, Default)]
struct SmallDash {
    items: [f32; 6],
    len: u8,
}

impl SmallDash {
    fn of<const N: usize>(values: [f32; N]) -> Self {
        let mut dash = Self::default();
        for (slot, value) in dash.items.iter_mut().zip(values) {
            *slot = value;
            dash.len += 1;
        }
        dash
    }

    fn to_vec(self) -> Vec<f32> {
        self.items[..usize::from(self.len)].to_vec()
    }
}

#[derive(Clone, Copy, Default)]
struct Rail {
    offset: f32,
    width: f32,
    dash: SmallDash,
}

pub(crate) const DEVICE_UNIT: f32 = 72.0 / 600.0;

fn hancom_dash(width: f32) -> [f32; 2] {
    let units = (width / DEVICE_UNIT).round().max(1.0);
    [units * 7.0 / 5.0, units * 11.0 / 5.0].map(|count| count.floor() * DEVICE_UNIT)
}

pub(crate) fn multi_rail(kind: &str) -> bool {
    matches!(
        kind,
        "DOUBLE" | "DOUBLE_SLIM" | "SLIM_THICK" | "THICK_SLIM" | "SLIM_THICK_SLIM"
    )
}

fn rails(border: &Border) -> Stack<Rail> {
    if border.border_type == "NONE" || border.width <= 0.0 {
        return Stack::default();
    }
    let width = mm(border.width);
    let rail = |offset: f32, share: f32| Rail {
        offset,
        width: width * share,
        dash: SmallDash::default(),
    };
    match border.border_type.as_str() {
        "DOUBLE" | "DOUBLE_SLIM" => Stack::of([rail(0.375, 0.25), rail(-0.375, 0.25)]),
        "SLIM_THICK" => Stack::of([rail(0.30, 0.25), rail(-0.31, 0.55)]),
        "THICK_SLIM" => Stack::of([rail(0.31, 0.55), rail(-0.30, 0.25)]),
        "SLIM_THICK_SLIM" => Stack::of([rail(0.425, 0.15), rail(0.0, 0.30), rail(-0.425, 0.15)]),
        kind => {
            let w = width;
            let dash = match kind {
                "DASH" => SmallDash::of(hancom_dash(w)),
                "DOT" | "CIRCLE" => SmallDash::of([w, w * 2.0]),
                "DASH_DOT" => SmallDash::of([w * 4.0, w * 2.0, w, w * 2.0]),
                "DASH_DOT_DOT" => SmallDash::of([w * 4.0, w * 2.0, w, w * 2.0, w, w * 2.0]),
                "LONG_DASH" => SmallDash::of([w * 8.0, w * 2.0]),
                _ => SmallDash::default(),
            };
            Stack::of([Rail {
                offset: 0.0,
                width,
                dash,
            }])
        }
    }
}

fn stroke(rail: &Rail, color: u32, from: (f32, f32), to: (f32, f32), out: &mut Vec<Item>) {
    if rail.width <= 0.0 {
        return;
    }
    out.push(Item::Stroke {
        path: vec![PathOp::Move(from.0, from.1), PathOp::Line(to.0, to.1)],
        stroke: Box::new(scene::Stroke {
            width: rail.width,
            color,
            dash: rail.dash.to_vec(),
        }),
    });
}

pub(crate) fn border_items(border: &Border, from: (f32, f32), to: (f32, f32), out: &mut Vec<Item>) {
    let (run_x, run_y) = (to.0 - from.0, to.1 - from.1);
    let (nx, ny) = if from.1 == to.1 {
        (0.0, 1.0)
    } else if from.0 == to.0 {
        (1.0, 0.0)
    } else {
        let length = run_x.hypot(run_y);
        (-run_y / length, run_x / length)
    };
    let scale = mm(border.width);
    for rail in rails(border).iter() {
        let shift = scale * rail.offset;
        let (dx, dy) = (nx * shift, ny * shift);
        stroke(
            rail,
            border.color,
            (from.0 - dx, from.1 - dy),
            (to.0 - dx, to.1 - dy),
            out,
        );
    }
}

pub(crate) fn page_frame_items(
    [top, bottom, left, right]: [Option<&Border>; 4],
    rect: Rect,
    out: &mut Vec<Item>,
) {
    let sides = [top, bottom, left, right];
    let edges = [rect.y, rect.bottom(), rect.x, rect.right()];
    let outward = [-1.0f32, 1.0, -1.0, 1.0];
    let ordered = [0usize, 1, 2, 3].map(|side| {
        let mut list = sides[side].map(rails).unwrap_or_default();
        list.sort_by(|a, b| (a.offset * outward[side]).total_cmp(&(b.offset * outward[side])));
        list
    });
    for (side, border) in sides.iter().enumerate() {
        let Some(border) = border else {
            continue;
        };
        let horizontal = side < 2;
        let (start, end) = if horizontal { (2, 3) } else { (0, 1) };
        if !multi_rail(&border.border_type) {
            let (from, to) = (edges[start], edges[end]);
            let at = edges[side];
            if horizontal {
                border_items(border, (from, at), (to, at), out);
            } else {
                border_items(border, (at, from), (at, to), out);
            }
            continue;
        }
        for (rank, rail) in ordered[side].iter().enumerate() {
            let meet = |other: usize| {
                let Some(crossing) = sides[other] else {
                    return edges[other];
                };
                let list = &ordered[other];
                let Some(mate) = list.get(rank.min(list.len().saturating_sub(1))) else {
                    return edges[other];
                };
                edges[other] - mm(crossing.width) * mate.offset + outward[other] * mate.width / 2.0
            };
            let at = edges[side] - mm(border.width) * rail.offset;
            let (from, to) = (meet(start), meet(end));
            if horizontal {
                stroke(rail, border.color, (from, at), (to, at), out);
            } else {
                stroke(rail, border.color, (at, from), (at, to), out);
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum LineGrid {
    Body(f32, f32),
    Scaled,
}

impl LineGrid {
    fn origin(self, vertical: bool) -> Option<f32> {
        match self {
            Self::Body(x, y) => Some(if vertical { x } else { y }),
            Self::Scaled => None,
        }
    }
}

const THIN_MULTI_RAIL_MM: f64 = 0.2;

fn rail_lines(
    border: &Border,
    rails: &[Rail],
    edge: f32,
    origin: Option<f32>,
    outward: f32,
) -> Stack<(f32, Rail)> {
    let units = |at: f32| at / DEVICE_UNIT;
    let mut lines: Stack<(f32, Rail)> = Stack::default();
    for rail in rails {
        let offset = mm(border.width) * rail.offset / DEVICE_UNIT;
        let at = match origin {
            Some(origin) => {
                let round = |at: f32| (units(at) + 0.501).floor();
                let snapped = round(origin) + round(edge - origin);
                let shift = if matches!(border.border_type.as_str(), "DOUBLE" | "DOUBLE_SLIM") {
                    rail.offset.signum() * 1.5 * units(rail.width).round().max(1.0)
                } else {
                    offset
                };
                (snapped - shift).floor()
            }
            None => ((units(edge) - 0.501).ceil() - offset).floor(),
        };
        lines.push((at, *rail));
    }
    if border.width <= THIN_MULTI_RAIL_MM && multi_rail(&border.border_type) {
        lines.sort_by(|a, b| a.0.total_cmp(&b.0));
        for index in 1..lines.len() {
            let (previous, below) = lines[index - 1];
            let apart = units((below.width + lines[index].1.width) / 2.0).floor() + 1.0;
            lines[index].0 = lines[index].0.max(previous + apart);
        }
    }
    for line in lines.iter_mut() {
        line.0 *= DEVICE_UNIT;
    }
    lines.sort_by(|a, b| ((a.0 - edge) * outward).total_cmp(&((b.0 - edge) * outward)));
    lines
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Edge {
    Hidden,
    Drawn,
    Open,
}

struct Corner<'c> {
    edge: f32,
    outward: f32,
    across: (&'c Border, &'c [(f32, Rail)]),
    along: bool,
    beyond: bool,
    above: Option<&'c Border>,
    open: bool,
}

impl Corner<'_> {
    fn double_end(&self, inner: usize, count: usize) -> Option<f32> {
        let lines = self.across.1;
        if lines.len() < 2 {
            return None;
        }
        let side =
            |(at, rail): (f32, Rail), toward: f32| at + self.outward * toward * rail.width / 2.0;
        let (near, far) = (lines[0], lines[lines.len() - 1]);
        Some(if count < 2 && self.along {
            self.edge
        } else if count < 2 {
            side(near, -1.0)
        } else if inner == 0 || self.beyond {
            side(near, 1.0)
        } else if self.along {
            self.edge
        } else {
            side(far, 1.0)
        })
    }

    fn horizontal_end(&self, inner: usize, count: usize) -> f32 {
        self.double_end(inner, count).unwrap_or_else(|| {
            let (border, lines) = self.across;
            let reach = if count > 1 && !self.along && !self.open && !lines.is_empty() {
                -0.5
            } else {
                0.5
            };
            let width = self.above.unwrap_or(border).width;
            self.edge + self.outward * reach * mm(width)
        })
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn frame_items(
    fill: &BorderFill,
    rect: Rect,
    grid: LineGrid,
    (top, bottom): (Edge, Edge),
    joins: [[bool; 2]; 2],
    vertical_joins: [[bool; 2]; 2],
    above: [Option<&Border>; 2],
    crossing: [[Option<&Border>; 2]; 2],
    out: &mut Vec<Item>,
) {
    let shared = Shared::own(fill);
    let edges = (top, bottom);
    frame_edges(
        &shared,
        rect,
        grid,
        edges,
        joins,
        vertical_joins,
        above,
        crossing,
        out,
    );
}

pub(crate) struct Shared<'c> {
    pub own: [&'c Border; 4],
    pub ends: [[&'c Border; 2]; 4],
    pub spans: [Option<Vec<(f32, f32)>>; 4],
}

impl<'c> Shared<'c> {
    pub fn own(fill: &'c BorderFill) -> Self {
        let own = [&fill.left, &fill.right, &fill.top, &fill.bottom];
        Self {
            own,
            ends: own.map(|border| [border; 2]),
            spans: [None, None, None, None],
        }
    }

    fn draw(
        &self,
        side: usize,
        (rail, color): (&Rail, u32),
        (from, to): (f32, f32),
        at: f32,
        out: &mut Vec<Item>,
    ) {
        let mut segment = |from: f32, to: f32| {
            if side < 2 {
                stroke(rail, color, (at, from), (at, to), out);
            } else {
                stroke(rail, color, (from, at), (to, at), out);
            }
        };
        match &self.spans[side] {
            None => segment(from, to),
            Some(spans) => {
                for &(start, end) in spans {
                    let (start, end) = (start.max(from), end.min(to));
                    if start < end {
                        segment(start, end);
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn frame_edges(
    shared: &Shared<'_>,
    rect: Rect,
    grid: LineGrid,
    (top, bottom): (Edge, Edge),
    joins: [[bool; 2]; 2],
    vertical_joins: [[bool; 2]; 2],
    above: [Option<&Border>; 2],
    crossing: [[Option<&Border>; 2]; 2],
    out: &mut Vec<Item>,
) {
    let (min_x, min_y, max_x, max_y) = (rect.x, rect.y, rect.right(), rect.bottom());
    let (x0, y0) = (grid.origin(true), grid.origin(false));
    let place = [
        (min_x, x0, -1.0),
        (max_x, x0, 1.0),
        (min_y, y0, -1.0),
        (max_y, y0, 1.0),
    ];
    let lines_of = |side: usize, border: &Border| {
        let (edge, origin, outward) = place[side];
        rail_lines(border, &rails(border), edge, origin, outward)
    };
    let own = [0, 1, 2, 3].map(|side| lines_of(side, shared.own[side]));
    let ends = [0, 1, 2, 3].map(|side| shared.ends[side].map(|border| lines_of(side, border)));
    let drawn = [top != Edge::Hidden, bottom != Edge::Hidden];
    let open = [top == Edge::Open, bottom == Edge::Open];
    let horizontal_corner = |row: usize, col: usize| Corner {
        edge: [min_x, max_x][col],
        outward: [-1.0, 1.0][col],
        across: (shared.ends[col][row], &ends[col][row][..]),
        along: joins[row][col],
        beyond: vertical_joins[row][col] && !open[row],
        above: if row == 0 { above[col] } else { None },
        open: open[row],
    };
    let vertical_corner = |row: usize, col: usize| Corner {
        edge: [min_y, max_y][row],
        outward: [-1.0, 1.0][row],
        across: (shared.ends[2 + row][col], &ends[2 + row][col][..]),
        along: vertical_joins[row][col],
        beyond: joins[row][col],
        above: None,
        open: false,
    };
    for (row, _) in drawn.iter().enumerate().filter(|(_, drawn)| **drawn) {
        let side = 2 + row;
        let lines = &own[side];
        for (inner, &(y, ref rail)) in lines.iter().enumerate() {
            let x1 = horizontal_corner(row, 0).horizontal_end(inner, lines.len());
            let x2 = horizontal_corner(row, 1).horizontal_end(inner, lines.len());
            shared.draw(side, (rail, shared.own[side].color), (x1, x2), y, out);
        }
    }
    for col in [1, 0] {
        let lines = &own[col];
        for (inner, &(x, ref rail)) in lines.iter().enumerate() {
            let end = |row: usize| {
                let edge = [min_y, max_y][row];
                let crossed = crossing[row][col].filter(|_| drawn[row] && lines.len() < 2);
                if let Some(cross) = crossed {
                    let cross_lines = rail_lines(cross, &rails(cross), edge, y0, [-1.0, 1.0][row]);
                    if let Some(&(at, _)) = cross_lines.first().filter(|_| cross_lines.len() > 1) {
                        return at;
                    }
                }
                if drawn[row] {
                    vertical_corner(row, col)
                        .double_end(inner, lines.len())
                        .unwrap_or(edge)
                } else {
                    edge
                }
            };
            shared.draw(col, (rail, shared.own[col].color), (end(0), end(1)), x, out);
        }
    }
}

fn shape_dash(kind: &str, width: f32) -> Vec<f32> {
    if width <= 0.0 {
        return Vec::new();
    }
    match kind {
        "DASH" => vec![width * 8.2, width * 4.9],
        "LONG_DASH" => vec![width * 8.0, width * 2.0],
        "DASH_DOT" => vec![width * 4.0, width * 2.0, width, width * 2.0],
        "DASH_DOT_DOT" => vec![
            width * 4.0,
            width * 2.0,
            width,
            width * 2.0,
            width,
            width * 2.0,
        ],
        "DOT" | "CIRCLE" => vec![width, width * 2.0],
        other if other.contains("DASH") => vec![width * 4.0, width * 2.0],
        _ => Vec::new(),
    }
}

fn decode_image(bytes: &Arc<Vec<u8>>) -> Option<(ImageData, (u32, u32))> {
    let size = imagesize::blob_size(bytes).ok();
    let dims = size.map(|size| (size.width as u32, size.height as u32));
    let shared = || bytes.clone();
    match imagesize::image_type(bytes).ok()? {
        imagesize::ImageType::Png => Some((ImageData::Png(shared()), dims?)),
        imagesize::ImageType::Jpeg => Some((ImageData::Jpeg(shared()), dims?)),
        imagesize::ImageType::Gif => Some((ImageData::Gif(shared()), dims?)),
        imagesize::ImageType::Webp => Some((ImageData::Webp(shared()), dims?)),
        imagesize::ImageType::Bmp => {
            let decoder =
                image::codecs::bmp::BmpDecoder::new(std::io::Cursor::new(bytes.as_slice())).ok()?;
            Some((
                ImageData::Bmp(shared()),
                image::ImageDecoder::dimensions(&decoder),
            ))
        }
        _ => None,
    }
}

fn caption_of(item: &RunItem) -> Option<&Caption> {
    let caption = match item {
        RunItem::Table(table) => table.caption.as_ref(),
        RunItem::Picture(picture) => picture.caption.as_ref(),
        RunItem::Shape(shape) => shape.caption.as_ref(),
        _ => None,
    }?;
    (!caption.paragraphs.is_empty()).then_some(caption)
}

impl<'a> Renderer<'a> {
    pub(crate) fn object_size(&mut self, item: &'a RunItem) -> (f32, f32) {
        match item {
            RunItem::Table(table) => {
                let grid = self.grid(table);
                let (columns, rows) = &*grid;
                let spacing = table.cell_spacing.max(0.0);
                (
                    pt(columns.iter().sum::<f64>() + (columns.len() + 1) as f64 * spacing),
                    pt(rows.iter().sum::<f64>() + (rows.len() + 1) as f64 * spacing),
                )
            }
            RunItem::Picture(picture) => (pt(picture.width), pt(picture.height)),
            RunItem::Shape(shape) => {
                let key = (std::ptr::from_ref(shape) as usize, self.cell_squeeze);
                if let Some(size) = self.shape_sizes.get(&key) {
                    return *size;
                }
                let mut width = pt(shape.width);
                let mut height = pt(shape.height);
                if let Some(equation) = &shape.equation {
                    if (width <= 0.0 || height <= 0.0)
                        && let Some((mw, mh)) = self.equations.measure(self.fonts, equation)
                    {
                        if width <= 0.0 {
                            width = mw;
                        }
                        if height <= 0.0 {
                            height = mh;
                        }
                    }
                } else if shape
                    .paragraphs
                    .iter()
                    .any(|para| para.line_segs.is_empty())
                {
                    let margins = &shape.text_margins;
                    let content_w = shape.width - margins.left - margins.right;
                    let content = self.content_height(&shape.paragraphs, content_w);
                    height = height.max(pt(content + margins.top + margins.bottom));
                }
                let size = (width, height);
                self.shape_sizes.insert(key, size);
                size
            }
            _ => (0.0, 0.0),
        }
    }

    fn content_height(&mut self, paragraphs: &'a [Paragraph], width: f64) -> f64 {
        self.measure_block(paragraphs, width, &[])
            .bottom()
            .map_or(0.0, |bottom| bottom.max(0.0))
    }

    pub(crate) fn inline_equation_top(
        &mut self,
        item: &RunItem,
        baseline: f32,
        height: f32,
    ) -> Option<f32> {
        let RunItem::Shape(shape) = item else {
            return None;
        };
        let equation = shape.equation.as_ref()?;
        let fraction = self.equations.baseline_ratio(self.fonts, equation);
        Some(baseline - height * fraction)
    }

    pub(crate) fn border_line(&mut self, border: &Border, from: (f32, f32), to: (f32, f32)) {
        let mut items = Vec::new();
        border_items(border, from, to, &mut items);
        for item in items {
            self.add(item);
        }
    }

    pub(crate) fn caption_space(&mut self, item: &'a RunItem, width: f32) -> [f32; 4] {
        let Some(caption) = caption_of(item) else {
            return [0.0; 4];
        };
        let gap = pt(caption.gap);
        match caption.side.as_str() {
            "LEFT" => [pt(caption.width) + gap, 0.0, 0.0, 0.0],
            "RIGHT" => [0.0, 0.0, pt(caption.width) + gap, 0.0],
            side => {
                let height = self.caption_height(caption, width) + gap;
                if side == "TOP" {
                    [0.0, height, 0.0, 0.0]
                } else {
                    [0.0, 0.0, 0.0, height]
                }
            }
        }
    }

    fn caption_height(&mut self, caption: &'a Caption, width: f32) -> f32 {
        pt(self.content_height(&caption.paragraphs, f64::from(width) * 100.0))
    }

    pub(crate) fn draw_caption(&mut self, item: &'a RunItem, rect: Rect, section: &'a Section) {
        let Some(caption) = caption_of(item) else {
            return;
        };
        let gap = pt(caption.gap);
        let side_width = pt(caption.width);
        let (origin, width) = match caption.side.as_str() {
            "LEFT" => ((rect.x - gap - side_width, rect.y), side_width),
            "RIGHT" => ((rect.right() + gap, rect.y), side_width),
            "TOP" => {
                let height = self.caption_height(caption, rect.width);
                ((rect.x, rect.y - gap - height), rect.width)
            }
            _ => ((rect.x, rect.bottom() + gap), rect.width),
        };
        self.rec.begin(Kind::Caption, "캡션", "", Flags::default());
        let block = self.measure_block(&caption.paragraphs, f64::from(width) * 100.0, &[]);
        self.draw_block(&caption.paragraphs, &block, origin, width, section);
        self.rec.end();
    }

    pub(crate) fn place(&mut self, item: &'a RunItem, rect: Rect, section: &'a Section) {
        let label = if self.rec.is_on() {
            record::object_label(item)
        } else {
            None
        };
        let Some((kind, name, text)) = label else {
            self.place_object(item, rect, section);
            return;
        };
        let flags = Flags {
            floating: !object_pos(item).treat_as_char && !self.rec.inside_object(),
            behind: self.behind,
            hidden: false,
        };
        self.rec.begin(kind, &name, &text, flags);
        self.rec_extend(rect);
        self.place_object(item, rect, section);
        self.rec.end();
    }

    fn place_object(&mut self, item: &'a RunItem, rect: Rect, section: &'a Section) {
        match item {
            RunItem::Table(table) => self.layout_table(table, (rect.x, rect.y), section),
            RunItem::Picture(picture) => {
                self.place_picture(picture, rect);
                if let Some(border) = &picture.outline {
                    let (left, top, right, bottom) = (rect.x, rect.y, rect.right(), rect.bottom());
                    self.border_line(border, (left, top), (right, top));
                    self.border_line(border, (left, bottom), (right, bottom));
                    self.border_line(border, (left, top), (left, bottom));
                    self.border_line(border, (right, top), (right, bottom));
                }
            }
            RunItem::Shape(shape) => self.layout_shape(shape, rect, section),
            _ => {}
        }
    }

    fn image(&mut self, id: &str) -> Option<super::Decoded> {
        if let Some(cached) = self.images.get(id) {
            return cached.clone();
        }
        let decoded = self
            .bins
            .get(id)
            .and_then(|blob| decode_image(&blob.data))
            .map(|(data, size)| (Arc::new(data), size));
        self.images.insert(id.to_string(), decoded.clone());
        decoded
    }

    fn image_with_effect(
        &mut self,
        id: &str,
        effect: scene::ImageEffect,
    ) -> Option<(Arc<ImageData>, (u32, u32))> {
        let (base, size) = self.image(id)?;
        if effect == scene::ImageEffect::None {
            return Some((base, size));
        }
        let key = (id.to_string(), effect);
        let filtered = self
            .filtered_images
            .entry(key)
            .or_insert_with(|| {
                Arc::new(ImageData::Filtered {
                    source: base,
                    effect,
                })
            })
            .clone();
        Some((filtered, size))
    }

    fn metafile(&mut self, id: &str) -> Option<Arc<hwp_model::metafile::Metafile>> {
        if let Some(cached) = self.metafiles.get(id) {
            return cached.clone();
        }
        let parsed = self
            .bins
            .get(id)
            .and_then(|blob| hwp_model::metafile::parse(&blob.data).ok())
            .map(Arc::new);
        self.metafiles.insert(id.to_string(), parsed.clone());
        parsed
    }

    fn draw_metafile(
        &mut self,
        meta: &hwp_model::metafile::Metafile,
        rect: Rect,
        effect: scene::ImageEffect,
    ) {
        use hwp_model::metafile::{
            MetaOp, MetaPathOp, TA_BASELINE, TA_BOTTOM, TA_CENTER, TA_RIGHT,
        };
        if rect.width <= 0.0 || rect.height <= 0.0 || meta.width <= 0.0 || meta.height <= 0.0 {
            return;
        }
        let sx = rect.width / meta.width;
        let sy = rect.height / meta.height;
        let map_path = |ops: &[MetaPathOp]| -> Vec<PathOp> {
            ops.iter()
                .map(|&op| match op {
                    MetaPathOp::Move(x, y) => PathOp::Move(x, y),
                    MetaPathOp::Line(x, y) => PathOp::Line(x, y),
                    MetaPathOp::Cubic(x1, y1, x2, y2, x, y) => PathOp::Cubic(x1, y1, x2, y2, x, y),
                    MetaPathOp::Close => PathOp::Close,
                })
                .collect()
        };
        self.add(Item::Clip(rect));
        self.add(Item::Transform([sx, 0.0, 0.0, sy, rect.x, rect.y]));
        let mut clip_depth = 0usize;
        let mut saved_depths: Vec<usize> = Vec::new();
        let mut font_cache: HashMap<(&str, &'static str, bool), Option<crate::fonts::FaceId>> =
            HashMap::new();
        for op in &meta.ops {
            match op {
                MetaOp::Fill {
                    path,
                    color,
                    even_odd,
                } => {
                    let mapped = map_path(path);
                    let color = effect.apply_rgb(*color);
                    if !mapped.is_empty() {
                        if *even_odd {
                            self.add(Item::FillEvenOdd {
                                path: mapped,
                                color,
                                alpha: 1.0,
                            });
                        } else {
                            self.add(Item::Fill {
                                path: mapped,
                                color,
                                alpha: 1.0,
                            });
                        }
                    }
                }
                MetaOp::Stroke {
                    path,
                    color,
                    width,
                    dash,
                } => {
                    let mapped = map_path(path);
                    if !mapped.is_empty() && *width > 0.0 {
                        self.add(Item::Stroke {
                            path: mapped,
                            stroke: Box::new(scene::Stroke {
                                width: *width,
                                color: effect.apply_rgb(*color),
                                dash: dash.clone(),
                            }),
                        });
                    }
                }
                MetaOp::Bitmap {
                    x,
                    y,
                    width,
                    height,
                    bmp,
                } => {
                    if *width > 0.0 && *height > 0.0 && !bmp.is_empty() {
                        let base = Arc::new(ImageData::Bmp(Arc::new(bmp.clone())));
                        let data = if effect == scene::ImageEffect::None {
                            base
                        } else {
                            Arc::new(ImageData::Filtered {
                                source: base,
                                effect,
                            })
                        };
                        self.add(Item::Image {
                            data,
                            rect: Rect::new(*x, *y, *width, *height),
                        });
                    }
                }
                MetaOp::ClipRect {
                    x,
                    y,
                    width,
                    height,
                } => {
                    if *width > 0.0 && *height > 0.0 {
                        self.add(Item::Clip(Rect::new(*x, *y, *width, *height)));
                        clip_depth += 1;
                    }
                }
                MetaOp::Save => {
                    saved_depths.push(clip_depth);
                }
                MetaOp::Restore => {
                    let target = saved_depths.pop().unwrap_or(0);
                    while clip_depth > target {
                        self.add(Item::Pop);
                        clip_depth -= 1;
                    }
                }
                MetaOp::Text {
                    x,
                    y,
                    text,
                    font,
                    size,
                    bold,
                    italic,
                    underline,
                    strikeout,
                    color,
                    align,
                    angle_deg,
                    dx,
                } => {
                    if text.is_empty() || *size <= 0.0 {
                        continue;
                    }
                    if self.records_text {
                        self.record_text(text.clone());
                    }
                    let face_def = hwp_model::FontFace::new(if font.is_empty() {
                        "함초롬돋움".to_string()
                    } else {
                        font.clone()
                    });
                    let mut glyphs: Vec<(crate::fonts::FaceId, u32, f32, char)> = Vec::new();
                    let mut pen = 0.0f32;
                    for (idx, ch) in text.chars().enumerate() {
                        let lang = super::text::lang_of(ch);
                        let resolved = *font_cache
                            .entry((font.as_str(), lang, *bold))
                            .or_insert_with(|| {
                                self.rules
                                    .resolve(self.fonts, &face_def, lang, *bold)
                                    .map(|(id, _)| id)
                            });
                        let fallback_adv =
                            dx.get(idx).copied().filter(|v| v.is_finite() && *v > 0.0);
                        if let Some((face_id, info)) = self.glyph_for_metafile(resolved, ch) {
                            let adv = fallback_adv.unwrap_or(info.advance * *size);
                            glyphs.push((face_id, info.glyph, pen, ch));
                            pen += adv;
                        } else {
                            pen += fallback_adv.unwrap_or(*size * 0.5);
                        }
                    }
                    if glyphs.is_empty() {
                        continue;
                    }
                    let shift_x = match align & TA_CENTER {
                        TA_CENTER => -pen * 0.5,
                        TA_RIGHT => -pen,
                        _ => 0.0,
                    };
                    let baseline_y = match align & TA_BASELINE {
                        TA_BASELINE => *y,
                        TA_BOTTOM => *y - *size * 0.15,
                        _ => *y + *size * 0.85,
                    };
                    let rotated = angle_deg.abs() > 0.01;
                    if rotated {
                        let rad = (-angle_deg).to_radians();
                        let (sin, cos) = rad.sin_cos();
                        self.add(Item::Transform([cos, sin, -sin, cos, *x, baseline_y]));
                    }
                    let origin_x = if rotated { shift_x } else { *x + shift_x };
                    let origin_y = if rotated { 0.0 } else { baseline_y };
                    let bold_stroke = (*bold).then_some(*size * 0.02);
                    let text_color = effect.apply_rgb(*color);
                    let mut start = 0usize;
                    while start < glyphs.len() {
                        let face = glyphs[start].0;
                        let mut end = start + 1;
                        while end < glyphs.len() && glyphs[end].0 == face {
                            end += 1;
                        }
                        let mut run_text = String::new();
                        let mut ranges = Vec::with_capacity(end - start);
                        let mut run_glyphs = Vec::with_capacity(end - start);
                        for &(_, gid, gx, ch) in &glyphs[start..end] {
                            let s = run_text.len();
                            run_text.push(ch);
                            ranges.push(s..run_text.len());
                            run_glyphs.push((gid, gx));
                        }
                        self.add(Item::Glyphs(Box::new(scene::GlyphRun {
                            face,
                            size: *size,
                            origin: (origin_x, origin_y),
                            scale_x: 1.0,
                            pdf_character_spacing: None,
                            italic: *italic,
                            bold_stroke,
                            color: text_color,
                            glyphs: run_glyphs,
                            text: run_text,
                            ranges,
                        })));
                        start = end;
                    }
                    let line_thick = (*size * 0.06).max(0.4);
                    if *underline {
                        self.add(Item::FillRect {
                            rect: Rect::new(origin_x, origin_y + *size * 0.1, pen, line_thick),
                            color: text_color,
                            alpha: 1.0,
                        });
                    }
                    if *strikeout {
                        self.add(Item::FillRect {
                            rect: Rect::new(origin_x, origin_y - *size * 0.3, pen, line_thick),
                            color: text_color,
                            alpha: 1.0,
                        });
                    }
                    if rotated {
                        self.add(Item::Pop);
                    }
                }
            }
        }
        while clip_depth > 0 {
            self.add(Item::Pop);
            clip_depth -= 1;
        }
        self.add(Item::Pop);
        self.add(Item::Pop);
    }

    fn glyph_for_metafile(
        &mut self,
        face: Option<crate::fonts::FaceId>,
        ch: char,
    ) -> Option<(crate::fonts::FaceId, crate::fonts::GlyphInfo)> {
        if let Some(face) = face
            && let Some(info) = self.fonts.glyph(face, ch).filter(|info| info.glyph != 0)
        {
            return Some((face, info));
        }
        if let Some(found) = self.metafile_glyphs.get(&ch) {
            return *found;
        }
        let faces: Vec<_> = self.fonts.embeddable_faces().collect();
        let found = faces.into_iter().find_map(|fallback| {
            if !self.fonts.covers(fallback, ch) {
                return None;
            }
            self.fonts
                .glyph(fallback, ch)
                .filter(|info| info.glyph != 0)
                .map(|info| (fallback, info))
        });
        self.metafile_glyphs.insert(ch, found);
        found
    }

    pub(crate) fn image_fill(&mut self, fill: &ImageFill, rect: Rect) {
        let effect = scene::ImageEffect::from_name(&fill.effect);
        let Some((data, (px_w, px_h))) = self.image_with_effect(&fill.binary_id, effect) else {
            if let Some(meta) = self.metafile(&fill.binary_id) {
                self.draw_metafile(&meta, rect, effect);
            }
            return;
        };
        let nat_w = pt(f64::from(px_w) * 75.0);
        let nat_h = pt(f64::from(px_h) * 75.0);
        match fill.mode.as_str() {
            "TOTAL" => {
                self.add(Item::Image { data, rect });
            }
            "ZOOM" if nat_w > 0.0 && nat_h > 0.0 => {
                let scale = (rect.width / nat_w).min(rect.height / nat_h);
                let (w, h) = (nat_w * scale, nat_h * scale);
                let placed = Rect::new(
                    rect.x + (rect.width - w) / 2.0,
                    rect.y + (rect.height - h) / 2.0,
                    w,
                    h,
                );
                self.add(Item::Clip(rect));
                self.add(Item::Image { data, rect: placed });
                self.add(Item::Pop);
            }
            mode if mode.starts_with("TILE") && nat_w > 1.0 && nat_h > 1.0 => {
                self.add(Item::Clip(rect));
                let cols = ((rect.width / nat_w).ceil() as usize).min(64);
                let rows = ((rect.height / nat_h).ceil() as usize).min(64);
                match mode {
                    "TILE_HORZ_TOP" => {
                        for c in 0..cols {
                            let placed = Rect::new(rect.x + c as f32 * nat_w, rect.y, nat_w, nat_h);
                            self.add(Item::Image {
                                data: Arc::clone(&data),
                                rect: placed,
                            });
                        }
                    }
                    "TILE_HORZ_BOTTOM" => {
                        let y = rect.bottom() - nat_h;
                        for c in 0..cols {
                            let placed = Rect::new(rect.x + c as f32 * nat_w, y, nat_w, nat_h);
                            self.add(Item::Image {
                                data: Arc::clone(&data),
                                rect: placed,
                            });
                        }
                    }
                    "TILE_VERT_LEFT" => {
                        for r in 0..rows {
                            let placed = Rect::new(rect.x, rect.y + r as f32 * nat_h, nat_w, nat_h);
                            self.add(Item::Image {
                                data: Arc::clone(&data),
                                rect: placed,
                            });
                        }
                    }
                    "TILE_VERT_RIGHT" => {
                        let x = rect.right() - nat_w;
                        for r in 0..rows {
                            let placed = Rect::new(x, rect.y + r as f32 * nat_h, nat_w, nat_h);
                            self.add(Item::Image {
                                data: Arc::clone(&data),
                                rect: placed,
                            });
                        }
                    }
                    _ => {
                        for r in 0..rows {
                            for c in 0..cols {
                                let placed = Rect::new(
                                    rect.x + c as f32 * nat_w,
                                    rect.y + r as f32 * nat_h,
                                    nat_w,
                                    nat_h,
                                );
                                self.add(Item::Image {
                                    data: Arc::clone(&data),
                                    rect: placed,
                                });
                            }
                        }
                    }
                }
                self.add(Item::Pop);
            }
            "CENTER" | "CENTER_TOP" | "CENTER_BOTTOM" | "LEFT_CENTER" | "LEFT_TOP"
            | "LEFT_BOTTOM" | "RIGHT_CENTER" | "RIGHT_TOP" | "RIGHT_BOTTOM" => {
                let x = match fill.mode.as_str() {
                    "LEFT_CENTER" | "LEFT_TOP" | "LEFT_BOTTOM" => rect.x,
                    "RIGHT_CENTER" | "RIGHT_TOP" | "RIGHT_BOTTOM" => rect.right() - nat_w,
                    _ => rect.x + (rect.width - nat_w) / 2.0,
                };
                let y = match fill.mode.as_str() {
                    "CENTER_TOP" | "LEFT_TOP" | "RIGHT_TOP" => rect.y,
                    "CENTER_BOTTOM" | "LEFT_BOTTOM" | "RIGHT_BOTTOM" => rect.bottom() - nat_h,
                    _ => rect.y + (rect.height - nat_h) / 2.0,
                };
                let placed = Rect::new(x, y, nat_w, nat_h);
                self.add(Item::Clip(rect));
                self.add(Item::Image { data, rect: placed });
                self.add(Item::Pop);
            }
            _ => {
                self.add(Item::Image { data, rect });
            }
        }
    }

    fn place_picture(&mut self, picture: &Picture, rect: Rect) {
        let effect = scene::ImageEffect::from_name(&picture.effect);
        let Some((data, (px_w, px_h))) = self.image_with_effect(&picture.binary_id, effect) else {
            if let Some(meta) = self.metafile(&picture.binary_id) {
                let mut target = rect;
                let mut clipped = false;
                if let Some(clip) = picture.clip
                    && picture.orig_width > 0.0
                    && picture.orig_height > 0.0
                    && clip[1][0] > 0.0
                    && clip[1][1] > 0.0
                {
                    let sx = f64::from(rect.width) / clip[1][0];
                    let sy = f64::from(rect.height) / clip[1][1];
                    target = Rect::new(
                        rect.x - (clip[0][0] * sx) as f32,
                        rect.y - (clip[0][1] * sy) as f32,
                        (picture.orig_width * sx) as f32,
                        (picture.orig_height * sy) as f32,
                    );
                    self.add(Item::Clip(rect));
                    clipped = true;
                } else if picture.orig_width > 0.0
                    && picture.orig_height > 0.0
                    && picture.crop_left
                        + picture.crop_right
                        + picture.crop_top
                        + picture.crop_bottom
                        > 0.0
                {
                    let vis_w =
                        (picture.orig_width - picture.crop_left - picture.crop_right).max(1.0);
                    let vis_h =
                        (picture.orig_height - picture.crop_top - picture.crop_bottom).max(1.0);
                    let sx = f64::from(rect.width) / vis_w;
                    let sy = f64::from(rect.height) / vis_h;
                    target = Rect::new(
                        rect.x - (picture.crop_left * sx) as f32,
                        rect.y - (picture.crop_top * sy) as f32,
                        (picture.orig_width * sx) as f32,
                        (picture.orig_height * sy) as f32,
                    );
                    self.add(Item::Clip(rect));
                    clipped = true;
                }
                self.draw_metafile(&meta, target, effect);
                if clipped {
                    self.add(Item::Pop);
                }
            }
            return;
        };
        let (px_w, px_h) = (px_w as f64, px_h as f64);
        if px_w <= 0.0 || px_h <= 0.0 {
            return;
        }
        let mut crop: Option<(f64, f64, f64, f64)> = None;
        if let Some(clip) = picture.clip {
            let (x0, y0) = (clip[0][0], clip[0][1]);
            let (x1, y1) = (x0 + clip[1][0], y0 + clip[1][1]);
            if x1 > x0 && y1 > y0 {
                let holds =
                    |(w, h): (f64, f64)| w > 0.0 && h > 0.0 && x1 <= w * 1.01 && y1 <= h * 1.01;
                let stored = (picture.orig_width, picture.orig_height);
                let natural = (px_w * 75.0, px_h * 75.0);
                let reference = if holds(stored) {
                    Some(stored)
                } else if holds(natural) {
                    Some(natural)
                } else {
                    None
                };
                if let Some((rw, rh)) = reference {
                    let left = (x0 * px_w / rw).max(0.0).floor();
                    let top = (y0 * px_h / rh).max(0.0).floor();
                    let right = (x1 * px_w / rw).min(px_w).ceil();
                    let bottom = (y1 * px_h / rh).min(px_h).ceil();
                    let (w, h) = (right - left, bottom - top);
                    if w > 0.0 && h > 0.0 && (w < px_w - 1.0 || h < px_h - 1.0) {
                        crop = Some((left, top, w, h));
                    }
                }
            }
        } else if picture.orig_width > 0.0
            && picture.orig_height > 0.0
            && picture.crop_left + picture.crop_right + picture.crop_top + picture.crop_bottom > 0.0
        {
            let left = (picture.crop_left * px_w / picture.orig_width + 1e-6).floor();
            let top = (picture.crop_top * px_h / picture.orig_height + 1e-6).floor();
            let w = ((picture.orig_width - picture.crop_left - picture.crop_right) * px_w
                / picture.orig_width
                - 1e-6)
                .max(1.0)
                .ceil();
            let h = ((picture.orig_height - picture.crop_top - picture.crop_bottom) * px_h
                / picture.orig_height
                - 1e-6)
                .max(1.0)
                .ceil();
            crop = Some((left, top, w, h));
        }
        match crop {
            Some((left, top, w, h)) => {
                let sx = f64::from(rect.width) / w;
                let sy = f64::from(rect.height) / h;
                let full = Rect::new(
                    rect.x - (left * sx) as f32,
                    rect.y - (top * sy) as f32,
                    (px_w * sx) as f32,
                    (px_h * sy) as f32,
                );
                self.add(Item::Clip(rect));
                self.add(Item::Image { data, rect: full });
                self.add(Item::Pop);
            }
            None => self.add(Item::Image { data, rect }),
        }
    }

    fn layout_shape(&mut self, shape: &'a Shape, rect: Rect, section: &'a Section) {
        if let Some(equation) = &shape.equation {
            if self.records_text {
                self.record_text(equation.script.clone());
            }
            for item in self.equations.items(self.fonts, equation, rect) {
                self.add(item);
            }
            return;
        }
        let sx = if shape.width > 0.0 && rect.width > 0.0 {
            rect.width / pt(shape.width)
        } else {
            1.0
        };
        let sy = if shape.height > 0.0 && rect.height > 0.0 {
            rect.height / pt(shape.height)
        } else {
            1.0
        };
        let point = |p: [f64; 2]| (rect.x + pt(p[0]) * sx, rect.y + pt(p[1]) * sy);
        if shape.kind == "container" {
            for child in &shape.children {
                let size = match child.item.as_ref() {
                    RunItem::Picture(picture) => (picture.width, picture.height),
                    RunItem::Shape(shape) => (shape.width, shape.height),
                    _ => (0.0, 0.0),
                };
                if let Some(m) = child.transform
                    && size.0 > 0.0
                    && size.1 > 0.0
                {
                    let (a, b, c, d, e, f) = (m[0], m[1], m[2], m[3], m[4], m[5]);
                    let k = 0.01;
                    let transform = [
                        (a * f64::from(sx)) as f32,
                        (b * f64::from(sy)) as f32,
                        (c * f64::from(sx)) as f32,
                        (d * f64::from(sy)) as f32,
                        (e * k) as f32 * sx + rect.x,
                        (f * k) as f32 * sy + rect.y,
                    ];
                    self.add(Item::Transform(transform));
                    self.place(
                        &child.item,
                        Rect::new(0.0, 0.0, pt(size.0), pt(size.1)),
                        section,
                    );
                    self.add(Item::Pop);
                    continue;
                }
                let [origin, extent] = child.frame;
                self.place(
                    &child.item,
                    Rect::new(
                        rect.x + pt(origin[0]) * sx,
                        rect.y + pt(origin[1]) * sy,
                        pt(extent[0]) * sx,
                        pt(extent[1]) * sy,
                    ),
                    section,
                );
            }
            return;
        }
        let width = if shape.line_type == "NONE" {
            0.0
        } else {
            mm(shape.line_width)
        };
        let dash = shape_dash(&shape.line_type, width);
        let alpha = shape.fill_alpha as f32;
        match shape.kind.as_str() {
            "line" => {
                let (from, to) = if shape.points.len() >= 2 {
                    (point(shape.points[0]), point(shape.points[1]))
                } else {
                    ((rect.x, rect.y), (rect.right(), rect.bottom()))
                };
                self.shape_line(shape, (from, to), width, dash);
            }
            "polygon" | "curve" => {
                if shape.points.len() >= 2 {
                    let mut min_x = f32::INFINITY;
                    let mut min_y = f32::INFINITY;
                    let mut max_x = f32::NEG_INFINITY;
                    let mut max_y = f32::NEG_INFINITY;
                    let mut path: Vec<PathOp> = shape
                        .points
                        .iter()
                        .enumerate()
                        .map(|(index, p)| {
                            let (x, y) = point(*p);
                            min_x = min_x.min(x);
                            min_y = min_y.min(y);
                            max_x = max_x.max(x);
                            max_y = max_y.max(y);
                            if index == 0 {
                                PathOp::Move(x, y)
                            } else {
                                PathOp::Line(x, y)
                            }
                        })
                        .collect();
                    if shape.points.len() >= 3 && shape.points.first() == shape.points.last() {
                        path.push(PathOp::Close);
                    }
                    let fill = if shape.kind == "polygon" {
                        shape.fill_color
                    } else {
                        None
                    };
                    if let Some(fill_color) = fill {
                        self.add(Item::Fill {
                            path: path.clone(),
                            color: fill_color,
                            alpha,
                        });
                    }
                    if shape.kind == "polygon"
                        && shape.points.len() >= 3
                        && let Some(image) = &shape.image_fill
                    {
                        let bounds = if max_x > min_x && max_y > min_y {
                            Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
                        } else {
                            rect
                        };
                        let angle = shape.rotation.rem_euclid(360.0);
                        if angle.abs() > 0.1 && (360.0 - angle).abs() > 0.1 {
                            let rad = (angle as f32).to_radians();
                            let (sin, cos) = rad.sin_cos();
                            let cx = bounds.x + bounds.width / 2.0;
                            let cy = bounds.y + bounds.height / 2.0;
                            let swapped =
                                (angle - 90.0).abs() < 45.0 || (angle - 270.0).abs() < 45.0;
                            let (iw, ih) = if swapped {
                                (bounds.height, bounds.width)
                            } else {
                                (bounds.width, bounds.height)
                            };
                            self.add(Item::Transform([
                                cos,
                                sin,
                                -sin,
                                cos,
                                cx - cos * (iw / 2.0) + sin * (ih / 2.0),
                                cy - sin * (iw / 2.0) - cos * (ih / 2.0),
                            ]));
                            self.image_fill(image, Rect::new(0.0, 0.0, iw, ih));
                            self.add(Item::Pop);
                        } else {
                            self.image_fill(image, bounds);
                        }
                    }
                    if width > 0.0 {
                        self.add(Item::Stroke {
                            path,
                            stroke: Box::new(scene::Stroke {
                                width,
                                color: shape.line_color,
                                dash,
                            }),
                        });
                    }
                }
            }
            "ellipse" => {
                if let Some(image) = &shape.image_fill {
                    self.image_fill(image, rect);
                }
                self.path(
                    super::text::ellipse(rect),
                    shape.fill_color,
                    alpha,
                    shape.line_color,
                    width,
                    dash,
                );
            }
            "arc" => {
                if let Some(arc) = &shape.arc {
                    let c = point(arc.center);
                    let p1 = point(arc.axis1);
                    let p2 = point(arc.axis2);
                    let v1 = (p1.0 - c.0, p1.1 - c.1);
                    let v2 = (p2.0 - c.0, p2.1 - c.1);
                    if (v1.0.abs() + v1.1.abs()) > 1e-3 || (v2.0.abs() + v2.1.abs()) > 1e-3 {
                        const K: f32 = 0.552_284_8;
                        let c1 = (p1.0 + v2.0 * K, p1.1 + v2.1 * K);
                        let c2 = (p2.0 + v1.0 * K, p2.1 + v1.1 * K);
                        let (path, fill) = match arc.kind.as_str() {
                            "PIE" => (
                                vec![
                                    PathOp::Move(c.0, c.1),
                                    PathOp::Line(p1.0, p1.1),
                                    PathOp::Cubic(c1.0, c1.1, c2.0, c2.1, p2.0, p2.1),
                                    PathOp::Close,
                                ],
                                shape.fill_color,
                            ),
                            "CHORD" => (
                                vec![
                                    PathOp::Move(p1.0, p1.1),
                                    PathOp::Cubic(c1.0, c1.1, c2.0, c2.1, p2.0, p2.1),
                                    PathOp::Close,
                                ],
                                shape.fill_color,
                            ),
                            _ => (
                                vec![
                                    PathOp::Move(p1.0, p1.1),
                                    PathOp::Cubic(c1.0, c1.1, c2.0, c2.1, p2.0, p2.1),
                                ],
                                None,
                            ),
                        };
                        self.path(path, fill, alpha, shape.line_color, width, dash);
                    }
                }
            }
            "ole" => {}
            _ => {
                let radius =
                    rect.width.min(rect.height) * (shape.round_ratio as f32).min(50.0) / 100.0;
                if radius > 0.0 {
                    if let Some(image) = &shape.image_fill {
                        self.image_fill(image, rect);
                    }
                    self.path(
                        rounded(rect, radius),
                        shape.fill_color,
                        alpha,
                        shape.line_color,
                        width,
                        dash,
                    );
                } else {
                    if let Some(color) = shape.fill_color {
                        self.fill(rect, color, alpha);
                    }
                    if let Some(fill) = &shape.image_fill {
                        self.image_fill(fill, rect);
                    }
                    let (l, t, r, b) = (rect.x, rect.y, rect.right(), rect.bottom());
                    for (from, to) in [
                        ((l, t), (r, t)),
                        ((l, b), (r, b)),
                        ((l, t), (l, b)),
                        ((r, t), (r, b)),
                    ] {
                        self.shape_line(shape, (from, to), width, dash.clone());
                    }
                }
            }
        }
        if !shape.paragraphs.is_empty() {
            let margins = &shape.text_margins;
            let inner = rect.height - pt(margins.top + margins.bottom);
            let avail = rect.width - pt(margins.left + margins.right);
            let block = self.measure_block(&shape.paragraphs, f64::from(avail) * 100.0, &[]);
            let content = block.bottom().map_or(0.0, |bottom| bottom.max(0.0));
            let dy = match shape.text_vert_align.as_str() {
                "CENTER" => ((inner - pt(content)) / 2.0).max(0.0),
                "BOTTOM" => (inner - pt(content)).max(0.0),
                _ => 0.0,
            };
            let origin = (rect.x + pt(margins.left), rect.y + pt(margins.top) + dy);
            let saved = self.text_clip_bottom;
            let limit = rect.bottom() - pt(margins.bottom);
            self.text_clip_bottom = Some(saved.map_or(limit, |saved| saved.min(limit)));
            self.draw_block(&shape.paragraphs, &block, origin, avail, section);
            self.text_clip_bottom = saved;
        }
    }

    fn shape_line(
        &mut self,
        shape: &Shape,
        (from, to): ((f32, f32), (f32, f32)),
        width: f32,
        dash: Vec<f32>,
    ) {
        if multi_rail(&shape.line_type) {
            let border = Border {
                border_type: shape.line_type.clone(),
                width: shape.line_width,
                color: shape.line_color,
            };
            self.border_line(&border, from, to);
        } else {
            self.line(from, to, width, shape.line_color, dash);
        }
    }

    fn path(
        &mut self,
        path: Vec<PathOp>,
        fill: Option<u32>,
        alpha: f32,
        color: u32,
        width: f32,
        dash: Vec<f32>,
    ) {
        if let Some(fill) = fill {
            self.add(Item::Fill {
                path: path.clone(),
                color: fill,
                alpha,
            });
        }
        if width > 0.0 {
            self.add(Item::Stroke {
                path,
                stroke: Box::new(scene::Stroke { width, color, dash }),
            });
        }
    }
}

fn rounded(rect: Rect, radius: f32) -> Vec<PathOp> {
    const K: f32 = 0.552_284_8;
    let r = radius.min(rect.width / 2.0).min(rect.height / 2.0);
    let (l, t, rr, b) = (rect.x, rect.y, rect.right(), rect.bottom());
    let c = r * (1.0 - K);
    vec![
        PathOp::Move(l + r, t),
        PathOp::Line(rr - r, t),
        PathOp::Cubic(rr - c, t, rr, t + c, rr, t + r),
        PathOp::Line(rr, b - r),
        PathOp::Cubic(rr, b - c, rr - c, b, rr - r, b),
        PathOp::Line(l + r, b),
        PathOp::Cubic(l + c, b, l, b - c, l, b - r),
        PathOp::Line(l, t + r),
        PathOp::Cubic(l, t + c, l + c, t, l + r, t),
        PathOp::Close,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn top_starts(joins: [[bool; 2]; 2], vertical_joins: [[bool; 2]; 2]) -> Vec<f32> {
        let double = Border {
            border_type: "DOUBLE_SLIM".into(),
            width: 0.5,
            color: 0,
        };
        let fill = BorderFill {
            left: double.clone(),
            right: double.clone(),
            top: double.clone(),
            bottom: double,
            ..BorderFill::default()
        };
        let mut out = Vec::new();
        let rect = Rect::new(0.0, 0.0, 100.0, 50.0);
        frame_items(
            &fill,
            rect,
            LineGrid::Body(0.0, 0.0),
            (Edge::Drawn, Edge::Drawn),
            joins,
            vertical_joins,
            [None; 2],
            [[None; 2]; 2],
            &mut out,
        );
        let mut starts: Vec<(f32, f32)> = out
            .iter()
            .filter_map(|item| match item {
                Item::Stroke { path, .. } => match path[..] {
                    [PathOp::Move(x1, y1), PathOp::Line(_, y2)] if y1 == y2 && y1 < 25.0 => {
                        Some((y1, x1))
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect();
        starts.sort_by(|a, b| a.0.total_cmp(&b.0));
        starts.into_iter().map(|(_, x)| x).collect()
    }

    #[test]
    fn double_borders_close_each_quadrant_at_crossings() {
        let crossing = top_starts([[true; 2]; 2], [[true; 2]; 2]);
        assert_eq!(crossing.len(), 2);
        assert_eq!(crossing[0], crossing[1]);
        assert!(crossing[0] > 0.0);
        let corner = top_starts([[false; 2]; 2], [[false; 2]; 2]);
        assert!(corner[0] < 0.0 && corner[1] > 0.0);
    }

    fn grid_units(kind: &str, width: f64, hwpunit: f32, origin: Option<f32>) -> Vec<i32> {
        let border = Border {
            border_type: kind.into(),
            width,
            color: 0,
        };
        let rails = rails(&border);
        let mut units: Vec<i32> = rail_lines(
            &border,
            &rails,
            hwpunit / 100.0,
            origin.map(|origin| origin / 100.0),
            1.0,
        )
        .iter()
        .map(|(at, _)| (at / DEVICE_UNIT).round() as i32)
        .collect();
        units.sort_unstable();
        units
    }

    #[test]
    fn edge_grid_unit_depends_on_body_origin() {
        for (edge, unit) in [(8504.0, 709), (20504.0, 1709), (34504.0, 2876)] {
            assert_eq!(grid_units("SOLID", 0.12, edge, Some(8504.0)), vec![unit]);
        }
        for (edge, unit) in [(5669.0, 472), (5674.0, 472), (5675.0, 473)] {
            assert_eq!(grid_units("SOLID", 0.12, edge, Some(5669.0)), vec![unit]);
        }
    }

    #[test]
    fn scaled_page_rounds_the_edge_alone() {
        assert_eq!(grid_units("SOLID", 0.12, 5674.0, Some(5669.0)), vec![472]);
        assert_eq!(grid_units("SOLID", 0.12, 5674.0, None), vec![473]);
    }

    #[test]
    fn double_strands_sit_at_hancom_measured_offsets() {
        for (width, low, high) in [(0.4, 997, 1003), (0.5, 995, 1004), (0.7, 994, 1006)] {
            assert_eq!(
                grid_units("DOUBLE_SLIM", width, 12000.0, Some(0.0)),
                vec![low, high],
                "{width}mm"
            );
        }
    }

    #[test]
    fn huge_border_width_dashes_without_overflow() {
        for width in [1.0e12, f32::MAX] {
            let dash = hancom_dash(width);
            assert!(dash[0] > 0.0 && dash[0] <= dash[1], "{width}: {dash:?}");
        }
    }

    #[test]
    fn dash_matches_hancom_pdf_grid_counts() {
        for (width, on, off) in [(3.0, 4.0, 6.0), (4.0, 5.0, 8.0), (5.0, 7.0, 11.0)] {
            assert_eq!(
                hancom_dash(width * DEVICE_UNIT),
                [on * DEVICE_UNIT, off * DEVICE_UNIT]
            );
        }
    }

    #[test]
    fn single_side_stops_at_a_thicker_double_crossing_its_corner() {
        let solid = Border {
            border_type: "SOLID".into(),
            width: 0.12,
            color: 0,
        };
        let cross = Border {
            border_type: "DOUBLE_SLIM".into(),
            width: 0.7,
            color: 0,
        };
        let fill = BorderFill {
            right: solid,
            ..BorderFill::default()
        };
        let rect = Rect::new(0.0, 0.0, 100.0, 50.0);
        let mut out = Vec::new();
        frame_items(
            &fill,
            rect,
            LineGrid::Body(0.0, 0.0),
            (Edge::Drawn, Edge::Drawn),
            [[false; 2]; 2],
            [[true; 2]; 2],
            [None; 2],
            [[None, None], [None, Some(&cross)]],
            &mut out,
        );
        let cross_rails = rails(&cross);
        let top_line = rail_lines(&cross, &cross_rails, 50.0, Some(0.0), 1.0)[0].0;
        assert!(top_line < 50.0);
        let ends: Vec<f32> = out
            .iter()
            .filter_map(|item| match item {
                Item::Stroke { path, .. } => match path[..] {
                    [PathOp::Move(x0, _), PathOp::Line(x1, y1)] if x0 == x1 => Some(y1),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(ends, vec![top_line]);
    }

    #[test]
    fn thin_multi_rails_never_share_a_device_unit() {
        for kind in [
            "DOUBLE",
            "DOUBLE_SLIM",
            "SLIM_THICK",
            "THICK_SLIM",
            "SLIM_THICK_SLIM",
        ] {
            for width in [0.02, 0.05, 0.1, 0.12, 0.2] {
                for edge in [12000.0, 12005.0, 12011.0] {
                    for origin in [Some(0.0), None] {
                        let units = grid_units(kind, width, edge, origin);
                        assert!(
                            units.windows(2).all(|pair| pair[1] > pair[0]),
                            "{kind} {width} {edge} {origin:?}: {units:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn diagonal_rails_are_offset_along_the_normal() {
        let border = Border {
            border_type: "DOUBLE_SLIM".into(),
            width: 0.5,
            color: 0,
        };
        let mut out = Vec::new();
        border_items(&border, (0.0, 0.0), (30.0, 40.0), &mut out);
        assert_eq!(out.len(), 2);
        for item in out {
            let Item::Stroke { path, .. } = item else {
                panic!("stroke");
            };
            let [PathOp::Move(x1, y1), PathOp::Line(x2, y2)] = path[..] else {
                panic!("line");
            };
            assert!((x1 * 30.0 + y1 * 40.0).abs() < 1e-3, "{x1} {y1}");
            assert!(((x1 * x1 + y1 * y1).sqrt() - mm(0.5) * 0.375).abs() < 1e-3);
            assert!((x2 - x1 - 30.0).abs() < 1e-3 && (y2 - y1 - 40.0).abs() < 1e-3);
        }
    }

    #[test]
    fn shape_dashes_distinguish_dot_and_long_patterns() {
        assert_eq!(shape_dash("LONG_DASH", 1.0), [8.0, 2.0]);
        assert_eq!(shape_dash("DASH_DOT", 1.0), [4.0, 2.0, 1.0, 2.0]);
        assert_eq!(
            shape_dash("DASH_DOT_DOT", 1.0),
            [4.0, 2.0, 1.0, 2.0, 1.0, 2.0]
        );
        assert_eq!(shape_dash("CIRCLE", 1.0), [1.0, 2.0]);
        assert!(shape_dash("DOUBLE_SLIM", 1.0).is_empty());
    }

    #[test]
    fn multi_rail_page_frame_closes_its_corners() {
        let border = Border {
            border_type: "SLIM_THICK".into(),
            width: 1.0,
            color: 0,
        };
        let mut out = Vec::new();
        page_frame_items(
            [Some(&border); 4],
            Rect::new(0.0, 0.0, 100.0, 80.0),
            &mut out,
        );
        type End = ((f32, f32), (f32, f32), f32);
        let ends: Vec<End> = out
            .iter()
            .filter_map(|item| match item {
                Item::Stroke { path, stroke } => match path[..] {
                    [PathOp::Move(a, b), PathOp::Line(c, d)] => {
                        Some(((a, b), (c, d), stroke.width))
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(ends.len(), 8);
        for &(from, _, width) in &ends[..2] {
            assert!(
                ends[4..6].iter().any(|&(start, _, across)| {
                    (from.0 - (start.0 - across / 2.0)).abs() < 1e-3
                        && (start.1 - (from.1 - width / 2.0)).abs() < 1e-3
                }),
                "{ends:?}"
            );
        }
    }
}

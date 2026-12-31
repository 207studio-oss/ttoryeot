use crate::picture::Dib;
use std::cell::Cell;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fmt::Write;
use std::rc::Rc;

type Result<T> = std::result::Result<T, &'static str>;

const MAX_RECORDS: usize = 100_000;
const MAX_OPS: usize = 100_000;
const MAX_POINTS: usize = 65_536;
const MAX_OBJECTS: usize = 65_536;
const MAX_SAVE_DEPTH: usize = 64;
const MAX_TEXT_CHARS: usize = 65_536;
const MAX_BITMAP_TOTAL: usize = 64 << 20;
const BEZIER_KAPPA: f32 = 0.552_284_8;

const PS_SOLID: u32 = 0;
const PS_DASH: u32 = 1;
const PS_DOT: u32 = 2;
const PS_DASHDOT: u32 = 3;
const PS_DASHDOTDOT: u32 = 4;
const PS_NULL: u32 = 5;
const PS_USERSTYLE: u32 = 7;

const BS_SOLID: u32 = 0;
const BS_NULL: u32 = 1;
const BS_HATCHED: u32 = 2;

const ALTERNATE: u32 = 1;
const OPAQUE: u32 = 2;

const MWT_IDENTITY: u32 = 1;
const MWT_LEFTMULTIPLY: u32 = 2;
const MWT_RIGHTMULTIPLY: u32 = 3;
const MWT_SET: u32 = 4;

const ETO_OPAQUE: u32 = 0x0002;
const ETO_CLIPPED: u32 = 0x0004;
const ETO_SMALL_CHARS: u32 = 0x0200;
const ETO_NO_RECT: u32 = 0x0100;

const PT_CLOSEFIGURE: u8 = 0x01;
const PT_LINETO: u8 = 0x02;
const PT_BEZIERTO: u8 = 0x04;
const PT_MOVETO: u8 = 0x06;

const PATCOPY: u32 = 0x00F0_0021;
const BLACKNESS: u32 = 0x0000_0042;
const WHITENESS: u32 = 0x00FF_0062;

pub const TA_RIGHT: u32 = 0x0002;
pub const TA_CENTER: u32 = 0x0006;
pub const TA_BOTTOM: u32 = 0x0008;
pub const TA_BASELINE: u32 = 0x0018;
pub const TA_UPDATECP: u32 = 0x0001;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MetaPathOp {
    Move(f32, f32),
    Line(f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MetaOp {
    Fill {
        path: Vec<MetaPathOp>,
        color: u32,
        even_odd: bool,
    },
    Stroke {
        path: Vec<MetaPathOp>,
        color: u32,
        width: f32,
        dash: Vec<f32>,
    },
    Text {
        x: f32,
        y: f32,
        text: String,
        font: String,
        size: f32,
        bold: bool,
        italic: bool,
        underline: bool,
        strikeout: bool,
        color: u32,
        align: u32,
        angle_deg: f32,
        dx: Vec<f32>,
    },
    Bitmap {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        bmp: Vec<u8>,
    },
    ClipRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
    Save,
    Restore,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Metafile {
    pub width: f32,
    pub height: f32,
    pub ops: Vec<MetaOp>,
}

pub fn is_metafile(data: &[u8]) -> bool {
    is_emf(data) || is_wmf(data)
}

pub fn is_emf(data: &[u8]) -> bool {
    read32(data, 0) == Ok(1) && read32(data, 40) == Ok(0x464d_4520)
}

pub fn is_wmf(data: &[u8]) -> bool {
    read32(data, 0) == Ok(0x9ac6_cdd7)
        || (matches!(read16(data, 0), Ok(1 | 2))
            && read16(data, 2) == Ok(9)
            && matches!(read16(data, 4), Ok(0x100 | 0x300)))
}

pub fn parse(data: &[u8]) -> Result<Metafile> {
    run::<false>(data)
}

pub(crate) fn validate(data: &[u8]) -> Result<()> {
    run::<true>(data).map(drop)
}

fn run<const VALIDATE_ONLY: bool>(data: &[u8]) -> Result<Metafile> {
    if is_emf(data) {
        parse_emf::<VALIDATE_ONLY>(data)
    } else if is_wmf(data) {
        parse_wmf::<VALIDATE_ONLY>(data)
    } else {
        Err("not a WMF or EMF metafile")
    }
}

pub fn to_svg(meta: &Metafile) -> String {
    let w = meta.width.max(1.0);
    let h = meta.height.max(1.0);
    let mut out = String::with_capacity(svg_capacity(meta));
    out.push_str("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 ");
    push_f32_2(&mut out, w);
    out.push(' ');
    push_f32_2(&mut out, h);
    push_attr(&mut out, "\" width=\"", w);
    push_attr(&mut out, "\" height=\"", h);
    out.push_str("\">");
    let mut clip_id = 0usize;
    let mut open_clips = 0usize;
    let mut saved_clip_depths: Vec<usize> = Vec::new();
    let mut last_fill: Option<(&[MetaPathOp], std::ops::Range<usize>)> = None;
    for op in &meta.ops {
        match op {
            MetaOp::Fill {
                path,
                color,
                even_odd,
            } => {
                if path.is_empty() {
                    continue;
                }
                out.push_str("<path d=\"");
                let start = out.len();
                push_svg_path(&mut out, path);
                last_fill = Some((path, start..out.len()));
                out.push_str("\" fill=\"#");
                push_hex6(&mut out, *color);
                out.push('"');
                if *even_odd {
                    out.push_str(" fill-rule=\"evenodd\"");
                }
                out.push_str("/>");
            }
            MetaOp::Stroke {
                path,
                color,
                width,
                dash,
            } => {
                if path.is_empty() || *width <= 0.0 {
                    continue;
                }
                out.push_str("<path d=\"");
                match &last_fill {
                    Some((filled, range)) if same_path(filled, path) => {
                        out.extend_from_within(range.clone());
                    }
                    _ => push_svg_path(&mut out, path),
                }
                out.push_str("\" fill=\"none\" stroke=\"#");
                push_hex6(&mut out, *color);
                out.push_str("\" stroke-width=\"");
                push_fixed::<3>(&mut out, *width);
                out.push('"');
                if !dash.is_empty() {
                    out.push_str(" stroke-dasharray=\"");
                    for (idx, val) in dash.iter().enumerate() {
                        if idx > 0 {
                            out.push(',');
                        }
                        push_f32_2(&mut out, *val);
                    }
                    out.push('"');
                }
                out.push_str("/>");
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
                ..
            } => {
                if text.is_empty() || *size <= 0.0 {
                    continue;
                }
                let anchor = match align & TA_CENTER {
                    TA_CENTER => "middle",
                    TA_RIGHT => "end",
                    _ => "start",
                };
                let baseline_y = match align & TA_BASELINE {
                    TA_BASELINE => *y,
                    TA_BOTTOM => *y - size * 0.15,
                    _ => *y + size * 0.85,
                };
                push_attr(&mut out, "<text x=\"", *x);
                push_attr(&mut out, "\" y=\"", baseline_y);
                push_attr(&mut out, "\" font-size=\"", *size);
                out.push_str("\" fill=\"#");
                push_hex6(&mut out, *color);
                out.push_str("\" text-anchor=\"");
                out.push_str(anchor);
                out.push('"');
                if !font.is_empty() {
                    out.push_str(" font-family=\"");
                    push_xml_escaped(&mut out, font);
                    out.push('"');
                }
                if *bold {
                    out.push_str(" font-weight=\"bold\"");
                }
                if *italic {
                    out.push_str(" font-style=\"italic\"");
                }
                if *underline || *strikeout {
                    out.push_str(" text-decoration=\"");
                    out.push_str(match (*underline, *strikeout) {
                        (true, true) => "underline line-through",
                        (true, false) => "underline",
                        _ => "line-through",
                    });
                    out.push('"');
                }
                if angle_deg.abs() > 0.01 {
                    push_attr(&mut out, " transform=\"rotate(", -angle_deg);
                    push_attr(&mut out, " ", *x);
                    push_attr(&mut out, " ", baseline_y);
                    out.push_str(")\"");
                }
                out.push('>');
                push_xml_escaped(&mut out, text);
                out.push_str("</text>");
            }
            MetaOp::Bitmap {
                x,
                y,
                width,
                height,
                bmp,
            } => {
                if *width <= 0.0 || *height <= 0.0 || bmp.is_empty() {
                    continue;
                }
                push_attr(&mut out, "<image x=\"", *x);
                push_attr(&mut out, "\" y=\"", *y);
                push_attr(&mut out, "\" width=\"", *width);
                push_attr(&mut out, "\" height=\"", *height);
                out.push_str("\" preserveAspectRatio=\"none\" href=\"data:image/bmp;base64,");
                push_base64(&mut out, bmp);
                out.push_str("\"/>");
            }
            MetaOp::ClipRect {
                x,
                y,
                width,
                height,
            } => {
                if *width <= 0.0 || *height <= 0.0 {
                    continue;
                }
                clip_id += 1;
                let _ = write!(out, "<defs><clipPath id=\"c{clip_id}\">");
                push_attr(&mut out, "<rect x=\"", *x);
                push_attr(&mut out, "\" y=\"", *y);
                push_attr(&mut out, "\" width=\"", *width);
                push_attr(&mut out, "\" height=\"", *height);
                let _ = write!(
                    out,
                    "\"/></clipPath></defs><g clip-path=\"url(#c{clip_id})\">"
                );
                open_clips += 1;
            }
            MetaOp::Save => {
                saved_clip_depths.push(open_clips);
            }
            MetaOp::Restore => {
                let target = saved_clip_depths.pop().unwrap_or(0);
                while open_clips > target {
                    open_clips -= 1;
                    out.push_str("</g>");
                }
            }
        }
    }
    for _ in 0..open_clips {
        out.push_str("</g>");
    }
    out.push_str("</svg>");
    out
}

fn svg_capacity(meta: &Metafile) -> usize {
    meta.ops.iter().fold(160, |total, op| {
        total.saturating_add(match op {
            MetaOp::Fill { path, .. } | MetaOp::Stroke { path, .. } => 96 + path.len() * 24,
            MetaOp::Text { text, .. } => 192 + text.len(),
            MetaOp::Bitmap { bmp, .. } => 160 + bmp.len().div_ceil(3) * 4,
            MetaOp::ClipRect { .. } => 192,
            MetaOp::Save | MetaOp::Restore => 8,
        })
    })
}

fn same_path(a: &[MetaPathOp], b: &[MetaPathOp]) -> bool {
    let bits = |op: &MetaPathOp| match *op {
        MetaPathOp::Move(x, y) => (0, [x, y, 0.0, 0.0, 0.0, 0.0].map(f32::to_bits)),
        MetaPathOp::Line(x, y) => (1, [x, y, 0.0, 0.0, 0.0, 0.0].map(f32::to_bits)),
        MetaPathOp::Cubic(a, b, c, d, e, f) => (2, [a, b, c, d, e, f].map(f32::to_bits)),
        MetaPathOp::Close => (3, [0; 6]),
    };
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| bits(a) == bits(b))
}

fn push_fixed<const DIGITS: u32>(out: &mut String, value: f32) {
    let scaled = (f64::from(value).abs() * f64::from(10u32.pow(DIGITS))).round_ties_even();
    if scaled.is_nan() || scaled >= 1e15 {
        let _ = write!(out, "{value:.*}", DIGITS as usize);
        return;
    }
    let mut rest = scaled as u64;
    let mut buffer = [0u8; 24];
    let mut at = buffer.len();
    let mut put = |byte: u8| {
        at -= 1;
        buffer[at] = byte;
    };
    for _ in 0..DIGITS {
        put(b'0' + (rest % 10) as u8);
        rest /= 10;
    }
    put(b'.');
    loop {
        put(b'0' + (rest % 10) as u8);
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    if value.is_sign_negative() {
        put(b'-');
    }
    out.push_str(std::str::from_utf8(&buffer[at..]).unwrap_or_default());
}

fn push_f32_2(out: &mut String, value: f32) {
    push_fixed::<2>(out, value);
}

fn push_attr(out: &mut String, prefix: &str, value: f32) {
    out.push_str(prefix);
    push_f32_2(out, value);
}

fn push_hex6(out: &mut String, color: u32) {
    for shift in [20, 16, 12, 8, 4, 0] {
        out.push(char::from(
            b"0123456789abcdef"[((color >> shift) & 0xF) as usize],
        ));
    }
}

fn push_svg_path(out: &mut String, ops: &[MetaPathOp]) {
    for op in ops {
        match *op {
            MetaPathOp::Move(x, y) => {
                push_attr(out, "M", x);
                push_attr(out, " ", y);
            }
            MetaPathOp::Line(x, y) => {
                push_attr(out, "L", x);
                push_attr(out, " ", y);
            }
            MetaPathOp::Cubic(x1, y1, x2, y2, x, y) => {
                push_attr(out, "C", x1);
                for value in [y1, x2, y2, x, y] {
                    push_attr(out, " ", value);
                }
            }
            MetaPathOp::Close => out.push('Z'),
        }
    }
}

fn push_xml_escaped(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
}

fn push_base64(out: &mut String, input: &[u8]) {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let digit = |triple: u32, shift: u32| char::from(TABLE[((triple >> shift) & 0x3F) as usize]);
    let (chunks, tail) = input.as_chunks::<3>();
    for &[b0, b1, b2] in chunks {
        let triple = u32::from_be_bytes([0, b0, b1, b2]);
        for shift in [18, 12, 6, 0] {
            out.push(digit(triple, shift));
        }
    }
    if let Some(&b0) = tail.first() {
        let b1 = tail.get(1).copied();
        let triple = u32::from_be_bytes([0, b0, b1.unwrap_or(0), 0]);
        out.push(digit(triple, 18));
        out.push(digit(triple, 12));
        out.push(if b1.is_some() { digit(triple, 6) } else { '=' });
        out.push('=');
    }
}

#[derive(Clone, Debug)]
struct Pen {
    style: u32,
    width: f32,
    color: u32,
    custom_dash: Option<Rc<[f32]>>,
}

impl Default for Pen {
    fn default() -> Self {
        Self {
            style: PS_SOLID,
            width: 1.0,
            color: 0x0000_0000,
            custom_dash: None,
        }
    }
}

impl Pen {
    fn visible(&self) -> bool {
        (self.style & 0x0F) != PS_NULL
    }

    fn dash(&self, scaled_width: f32) -> Vec<f32> {
        let w = scaled_width.max(0.5);
        match self.style & 0x0F {
            PS_DASH => vec![w * 4.0, w * 2.0],
            PS_DOT => vec![w, w * 2.0],
            PS_DASHDOT => vec![w * 4.0, w * 2.0, w, w * 2.0],
            PS_DASHDOTDOT => vec![w * 4.0, w * 2.0, w, w * 2.0, w, w * 2.0],
            PS_USERSTYLE => self
                .custom_dash
                .as_deref()
                .map_or_else(Vec::new, <[f32]>::to_vec),
            _ => Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Brush {
    style: u32,
    color: u32,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            style: BS_SOLID,
            color: 0x00FF_FFFF,
        }
    }
}

impl Brush {
    fn visible(&self) -> bool {
        self.style == BS_SOLID || self.style == BS_HATCHED
    }
}

#[derive(Clone, Debug)]
struct Font {
    height: f32,
    escapement_tenths_deg: i32,
    bold: bool,
    italic: bool,
    underline: bool,
    strikeout: bool,
    charset: u8,
    face: Option<Rc<str>>,
}

impl Default for Font {
    fn default() -> Self {
        Self {
            height: 12.0,
            escapement_tenths_deg: 0,
            bold: false,
            italic: false,
            underline: false,
            strikeout: false,
            charset: 0,
            face: None,
        }
    }
}

type Palette = Option<Rc<[[u8; 3]]>>;

#[derive(Clone, Debug)]
enum GdiObject {
    Pen(Pen),
    Brush(Brush),
    Font(Font),
    Palette(Palette),
    Region(Option<[f32; 4]>),
    Dummy,
}

#[derive(Clone, Copy, Debug)]
struct Matrix {
    m11: f32,
    m12: f32,
    m21: f32,
    m22: f32,
    dx: f32,
    dy: f32,
}

impl Matrix {
    fn identity() -> Self {
        Self {
            m11: 1.0,
            m12: 0.0,
            m21: 0.0,
            m22: 1.0,
            dx: 0.0,
            dy: 0.0,
        }
    }

    fn multiply(a: Self, b: Self) -> Self {
        Self {
            m11: a.m11 * b.m11 + a.m12 * b.m21,
            m12: a.m11 * b.m12 + a.m12 * b.m22,
            m21: a.m21 * b.m11 + a.m22 * b.m21,
            m22: a.m21 * b.m12 + a.m22 * b.m22,
            dx: a.dx * b.m11 + a.dy * b.m21 + b.dx,
            dy: a.dx * b.m12 + a.dy * b.m22 + b.dy,
        }
    }

    fn apply(self, x: f32, y: f32) -> (f32, f32) {
        (
            x * self.m11 + y * self.m21 + self.dx,
            x * self.m12 + y * self.m22 + self.dy,
        )
    }

    fn scale_x(self) -> f32 {
        (self.m11 * self.m11 + self.m12 * self.m12).sqrt()
    }

    fn scale_y(self) -> f32 {
        (self.m21 * self.m21 + self.m22 * self.m22).sqrt()
    }
}

#[derive(Clone, Copy)]
struct View {
    win_org: (f32, f32),
    win_ext: (f32, f32),
    vp_org: (f32, f32),
    vp_ext: (f32, f32),
    has_win_ext: bool,
    has_vp_ext: bool,
    world: Matrix,
}

#[derive(Clone, Copy)]
struct Mapping {
    passthrough: bool,
    ratio: (f32, f32),
    scale: (f32, f32),
}

#[derive(Clone)]
struct DcState {
    view: View,
    mapping: Cell<Option<Mapping>>,
    pen: Pen,
    brush: Brush,
    font: Font,
    palette: Palette,
    text_color: u32,
    bk_color: u32,
    bk_mode: u32,
    text_align: u32,
    poly_fill_mode: u32,
    arc_clockwise: bool,
    cp: (f32, f32),
    clip_pushed: bool,
}

impl DcState {
    fn view_mut(&mut self) -> &mut View {
        self.mapping.set(None);
        &mut self.view
    }
}

impl Default for DcState {
    fn default() -> Self {
        Self {
            view: View {
                win_org: (0.0, 0.0),
                win_ext: (1.0, 1.0),
                vp_org: (0.0, 0.0),
                vp_ext: (1.0, 1.0),
                has_win_ext: false,
                has_vp_ext: false,
                world: Matrix::identity(),
            },
            mapping: Cell::new(None),
            pen: Pen::default(),
            brush: Brush::default(),
            font: Font::default(),
            palette: None,
            text_color: 0x0000_0000,
            bk_color: 0x00FF_FFFF,
            bk_mode: OPAQUE,
            text_align: 0,
            poly_fill_mode: ALTERNATE,
            arc_clockwise: false,
            cp: (0.0, 0.0),
            clip_pushed: false,
        }
    }
}

#[derive(Default)]
struct PathSink<const VALIDATE_ONLY: bool> {
    ops: Vec<MetaPathOp>,
    len: usize,
}

impl<const VALIDATE_ONLY: bool> PathSink<VALIDATE_ONLY> {
    fn with_capacity(capacity: usize) -> Self {
        Self {
            ops: Vec::with_capacity(if VALIDATE_ONLY { 0 } else { capacity }),
            len: 0,
        }
    }

    fn push(&mut self, op: MetaPathOp) {
        self.len += 1;
        if !VALIDATE_ONLY {
            self.ops.push(op);
        }
    }

    fn append(&mut self, mut other: Self) {
        self.len += other.len;
        self.ops.append(&mut other.ops);
    }

    fn clear(&mut self) {
        self.len = 0;
        self.ops.clear();
    }

    fn is_empty(&self) -> bool {
        self.len == 0
    }
}

#[derive(Clone, Copy)]
enum PointSlice<'a> {
    Short(&'a [[u8; 4]]),
    Long(&'a [[u8; 8]]),
}

impl<'a> PointSlice<'a> {
    fn len(self) -> usize {
        match self {
            Self::Short(points) => points.len(),
            Self::Long(points) => points.len(),
        }
    }

    fn get(self, index: usize) -> (f32, f32) {
        match self {
            Self::Short(points) => {
                let [a, b, c, d] = points[index];
                (
                    f32::from(i16::from_le_bytes([a, b])),
                    f32::from(i16::from_le_bytes([c, d])),
                )
            }
            Self::Long(points) => {
                let [a, b, c, d, e, f, g, h] = points[index];
                (
                    i32::from_le_bytes([a, b, c, d]) as f32,
                    i32::from_le_bytes([e, f, g, h]) as f32,
                )
            }
        }
    }

    fn iter(self) -> impl Iterator<Item = (f32, f32)> + 'a {
        (0..self.len()).map(move |index| self.get(index))
    }
}

struct Canvas<const VALIDATE_ONLY: bool> {
    dc: DcState,
    saved: Vec<DcState>,
    objects: Vec<Option<GdiObject>>,
    free_slots: BinaryHeap<Reverse<usize>>,
    ops: Vec<MetaOp>,
    op_count: usize,
    in_path: bool,
    path: PathSink<VALIDATE_ONLY>,
    path_has_start: bool,
    bitmap_bytes: usize,
    use_window_as_device: bool,
}

impl<const VALIDATE_ONLY: bool> Canvas<VALIDATE_ONLY> {
    fn new(use_window_as_device: bool) -> Self {
        Self {
            dc: DcState::default(),
            saved: Vec::new(),
            objects: Vec::new(),
            free_slots: BinaryHeap::new(),
            ops: Vec::new(),
            op_count: 0,
            in_path: false,
            path: PathSink::default(),
            path_has_start: false,
            bitmap_bytes: 0,
            use_window_as_device,
        }
    }

    fn alloc_wmf_object(&mut self, obj: GdiObject) -> Result<()> {
        if let Some(Reverse(index)) = self.free_slots.pop() {
            self.objects[index] = Some(obj);
            return Ok(());
        }
        if self.objects.len() >= MAX_OBJECTS {
            return Err("too many GDI objects");
        }
        self.objects.push(Some(obj));
        Ok(())
    }

    fn set_emf_object(&mut self, handle: u32, obj: GdiObject) -> Result<()> {
        let index = handle as usize;
        if index >= MAX_OBJECTS {
            return Err("invalid GDI object handle");
        }
        if index >= self.objects.len() {
            self.objects.resize(index + 1, None);
        }
        self.objects[index] = Some(obj);
        Ok(())
    }

    fn select_object(&mut self, handle: u32) {
        if handle >= 0x8000_0000 {
            match handle & 0xFF {
                0 => {
                    self.dc.brush = Brush {
                        style: BS_SOLID,
                        color: 0x00FF_FFFF,
                    }
                }
                1 => {
                    self.dc.brush = Brush {
                        style: BS_SOLID,
                        color: 0x00C0_C0C0,
                    }
                }
                2 => {
                    self.dc.brush = Brush {
                        style: BS_SOLID,
                        color: 0x0080_8080,
                    }
                }
                3 => {
                    self.dc.brush = Brush {
                        style: BS_SOLID,
                        color: 0x0040_4040,
                    }
                }
                4 => {
                    self.dc.brush = Brush {
                        style: BS_SOLID,
                        color: 0x0000_0000,
                    }
                }
                5 => {
                    self.dc.brush = Brush {
                        style: BS_NULL,
                        color: 0,
                    }
                }
                6 => {
                    self.dc.pen = Pen {
                        style: PS_SOLID,
                        width: 1.0,
                        color: 0x00FF_FFFF,
                        custom_dash: None,
                    }
                }
                7 => {
                    self.dc.pen = Pen {
                        style: PS_SOLID,
                        width: 1.0,
                        color: 0x0000_0000,
                        custom_dash: None,
                    }
                }
                8 => {
                    self.dc.pen = Pen {
                        style: PS_NULL,
                        width: 0.0,
                        color: 0,
                        custom_dash: None,
                    }
                }
                10..=17 => self.dc.font = Font::default(),
                _ => {}
            }
            return;
        }
        let Some(obj) = self.objects.get(handle as usize).and_then(Clone::clone) else {
            return;
        };
        match obj {
            GdiObject::Pen(pen) => self.dc.pen = pen,
            GdiObject::Brush(brush) => self.dc.brush = brush,
            GdiObject::Font(font) => self.dc.font = font,
            GdiObject::Palette(pal) => self.dc.palette = pal,
            GdiObject::Region(Some([l, t, r, b])) => {
                let _ = self.intersect_clip(l, t, r, b);
            }
            GdiObject::Region(None) | GdiObject::Dummy => {}
        }
    }

    fn delete_object(&mut self, handle: u32) {
        let index = handle as usize;
        if self.objects.get_mut(index).and_then(Option::take).is_some() {
            self.free_slots.push(Reverse(index));
        }
    }

    fn save_dc(&mut self) -> Result<()> {
        if self.saved.len() >= MAX_SAVE_DEPTH {
            return Err("GDI SaveDC depth limit exceeded");
        }
        let mut snapshot = self.dc.clone();
        snapshot.clip_pushed = false;
        self.saved.push(snapshot);
        self.push_op(|_| MetaOp::Save)
    }

    fn restore_dc(&mut self, n: i32) -> Result<()> {
        let count = if n < 0 {
            n.unsigned_abs() as usize
        } else if n > 0 {
            let target = (n as usize).saturating_sub(1);
            self.saved.len().saturating_sub(target)
        } else {
            return Ok(());
        };
        for _ in 0..count {
            let Some(prev) = self.saved.pop() else {
                break;
            };
            self.dc = prev;
            self.push_op(|_| MetaOp::Restore)?;
        }
        Ok(())
    }

    fn push_op(&mut self, make: impl FnOnce(&DcState) -> MetaOp) -> Result<()> {
        if self.op_count >= MAX_OPS {
            return Err("metafile drawing limit exceeded");
        }
        self.op_count += 1;
        if !VALIDATE_ONLY {
            let op = make(&self.dc);
            self.ops.push(op);
        }
        Ok(())
    }

    fn mapping(&self) -> Mapping {
        if let Some(mapping) = self.dc.mapping.get() {
            return mapping;
        }
        let view = &self.dc.view;
        let passthrough = self.use_window_as_device && !view.has_vp_ext;
        let ratio = |win: f32, vp: f32| {
            if view.has_win_ext && view.has_vp_ext && win.abs() > 1e-6 {
                vp / win
            } else {
                1.0
            }
        };
        let ratio = (
            ratio(view.win_ext.0, view.vp_ext.0),
            ratio(view.win_ext.1, view.vp_ext.1),
        );
        let (wsx, wsy) = (view.world.scale_x(), view.world.scale_y());
        let mapping = Mapping {
            passthrough,
            ratio,
            scale: if passthrough {
                (wsx, wsy)
            } else {
                (wsx * ratio.0.abs(), wsy * ratio.1.abs())
            },
        };
        self.dc.mapping.set(Some(mapping));
        mapping
    }

    fn map_point(&self, x: f32, y: f32) -> (f32, f32) {
        let mapping = self.mapping();
        let view = &self.dc.view;
        let (wx, wy) = view.world.apply(x, y);
        if mapping.passthrough {
            return (wx, wy);
        }
        (
            (wx - view.win_org.0) * mapping.ratio.0 + view.vp_org.0,
            (wy - view.win_org.1) * mapping.ratio.1 + view.vp_org.1,
        )
    }

    fn map_scale(&self) -> (f32, f32) {
        self.mapping().scale
    }

    fn pen_width(&self) -> f32 {
        let (sx, sy) = self.map_scale();
        let scale = ((sx + sy) * 0.5).max(1e-4);
        if self.dc.pen.width <= 0.0 {
            1.0
        } else {
            (self.dc.pen.width * scale).max(0.5)
        }
    }

    fn emit_path(&mut self, path: PathSink<VALIDATE_ONLY>, fill: bool, stroke: bool) -> Result<()> {
        if path.is_empty() {
            return Ok(());
        }
        if self.in_path {
            self.path.append(path);
            self.path_has_start = true;
            return Ok(());
        }
        let stroke = stroke && self.dc.pen.visible();
        let mut ops = path.ops;
        if fill && self.dc.brush.visible() {
            let path = if stroke {
                ops.clone()
            } else {
                std::mem::take(&mut ops)
            };
            self.push_op(|dc| MetaOp::Fill {
                path,
                color: dc.brush.color,
                even_odd: dc.poly_fill_mode == ALTERNATE,
            })?;
        }
        if stroke {
            let width = self.pen_width();
            self.push_op(|dc| MetaOp::Stroke {
                path: ops,
                color: dc.pen.color,
                width,
                dash: dc.pen.dash(width),
            })?;
        }
        Ok(())
    }

    fn line_to(&mut self, x: f32, y: f32) -> Result<()> {
        let from = self.map_point(self.dc.cp.0, self.dc.cp.1);
        let to = self.map_point(x, y);
        self.dc.cp = (x, y);
        if self.in_path {
            if !self.path_has_start {
                self.path.push(MetaPathOp::Move(from.0, from.1));
                self.path_has_start = true;
            }
            self.path.push(MetaPathOp::Line(to.0, to.1));
            return Ok(());
        }
        let mut path = PathSink::with_capacity(2);
        path.push(MetaPathOp::Move(from.0, from.1));
        path.push(MetaPathOp::Line(to.0, to.1));
        self.emit_path(path, false, true)
    }

    fn add_line(&self, path: &mut PathSink<VALIDATE_ONLY>, points: PointSlice<'_>) {
        for (idx, (x, y)) in points.iter().enumerate() {
            let p = self.map_point(x, y);
            path.push(if idx == 0 {
                MetaPathOp::Move(p.0, p.1)
            } else {
                MetaPathOp::Line(p.0, p.1)
            });
        }
    }

    fn polyline(&mut self, points: PointSlice<'_>, from_cp: bool) -> Result<()> {
        let count = points.len();
        if count == 0 {
            return Ok(());
        }
        let mut path = PathSink::with_capacity(count + 1);
        if from_cp {
            let start = self.map_point(self.dc.cp.0, self.dc.cp.1);
            if !self.in_path || !self.path_has_start {
                path.push(MetaPathOp::Move(start.0, start.1));
            }
            for (x, y) in points.iter() {
                let p = self.map_point(x, y);
                path.push(MetaPathOp::Line(p.0, p.1));
            }
            self.dc.cp = points.get(count - 1);
        } else {
            if count < 2 {
                return Ok(());
            }
            self.add_line(&mut path, points);
        }
        self.emit_path(path, false, true)
    }

    fn polygon(&mut self, points: PointSlice<'_>) -> Result<()> {
        if points.len() < 2 {
            return Ok(());
        }
        let mut path = PathSink::with_capacity(points.len() + 1);
        self.add_line(&mut path, points);
        path.push(MetaPathOp::Close);
        self.emit_path(path, true, true)
    }

    fn poly_bezier(&mut self, points: PointSlice<'_>, from_cp: bool) -> Result<()> {
        let mut path = PathSink::with_capacity(points.len() / 3 + 1);
        let first = if from_cp {
            let start = self.map_point(self.dc.cp.0, self.dc.cp.1);
            if !self.in_path || !self.path_has_start {
                path.push(MetaPathOp::Move(start.0, start.1));
            }
            0
        } else {
            if points.len() == 0 {
                return Ok(());
            }
            let (x0, y0) = points.get(0);
            let start = self.map_point(x0, y0);
            path.push(MetaPathOp::Move(start.0, start.1));
            1
        };
        for i in (first..points.len().saturating_sub(2)).step_by(3) {
            let [a, b, c] = [points.get(i), points.get(i + 1), points.get(i + 2)];
            let c1 = self.map_point(a.0, a.1);
            let c2 = self.map_point(b.0, b.1);
            let end = self.map_point(c.0, c.1);
            path.push(MetaPathOp::Cubic(c1.0, c1.1, c2.0, c2.1, end.0, end.1));
            if from_cp {
                self.dc.cp = c;
            }
        }
        self.emit_path(path, false, true)
    }

    fn rectangle(&mut self, l: f32, t: f32, r: f32, b: f32) -> Result<()> {
        let p0 = self.map_point(l, t);
        let p1 = self.map_point(r, t);
        let p2 = self.map_point(r, b);
        let p3 = self.map_point(l, b);
        let mut path = PathSink::with_capacity(5);
        path.push(MetaPathOp::Move(p0.0, p0.1));
        path.push(MetaPathOp::Line(p1.0, p1.1));
        path.push(MetaPathOp::Line(p2.0, p2.1));
        path.push(MetaPathOp::Line(p3.0, p3.1));
        path.push(MetaPathOp::Close);
        self.emit_path(path, true, true)
    }

    fn round_rect(&mut self, l: f32, t: f32, r: f32, b: f32, rw: f32, rh: f32) -> Result<()> {
        let (x0, x1) = (l.min(r), l.max(r));
        let (y0, y1) = (t.min(b), t.max(b));
        let rx = (rw.abs() * 0.5).min((x1 - x0) * 0.5);
        let ry = (rh.abs() * 0.5).min((y1 - y0) * 0.5);
        if rx <= 1e-4 || ry <= 1e-4 {
            return self.rectangle(l, t, r, b);
        }
        let cx = rx * (1.0 - BEZIER_KAPPA);
        let cy = ry * (1.0 - BEZIER_KAPPA);
        let raw = [
            MetaPathOp::Move(x0 + rx, y0),
            MetaPathOp::Line(x1 - rx, y0),
            MetaPathOp::Cubic(x1 - cx, y0, x1, y0 + cy, x1, y0 + ry),
            MetaPathOp::Line(x1, y1 - ry),
            MetaPathOp::Cubic(x1, y1 - cy, x1 - cx, y1, x1 - rx, y1),
            MetaPathOp::Line(x0 + rx, y1),
            MetaPathOp::Cubic(x0 + cx, y1, x0, y1 - cy, x0, y1 - ry),
            MetaPathOp::Line(x0, y0 + ry),
            MetaPathOp::Cubic(x0, y0 + cy, x0 + cx, y0, x0 + rx, y0),
            MetaPathOp::Close,
        ];
        self.emit_mapped(&raw, true)
    }

    fn ellipse(&mut self, l: f32, t: f32, r: f32, b: f32) -> Result<()> {
        let cx = (l + r) * 0.5;
        let cy = (t + b) * 0.5;
        let rx = (r - l) * 0.5;
        let ry = (b - t) * 0.5;
        let raw = [
            MetaPathOp::Move(cx + rx, cy),
            MetaPathOp::Cubic(
                cx + rx,
                cy + ry * BEZIER_KAPPA,
                cx + rx * BEZIER_KAPPA,
                cy + ry,
                cx,
                cy + ry,
            ),
            MetaPathOp::Cubic(
                cx - rx * BEZIER_KAPPA,
                cy + ry,
                cx - rx,
                cy + ry * BEZIER_KAPPA,
                cx - rx,
                cy,
            ),
            MetaPathOp::Cubic(
                cx - rx,
                cy - ry * BEZIER_KAPPA,
                cx - rx * BEZIER_KAPPA,
                cy - ry,
                cx,
                cy - ry,
            ),
            MetaPathOp::Cubic(
                cx + rx * BEZIER_KAPPA,
                cy - ry,
                cx + rx,
                cy - ry * BEZIER_KAPPA,
                cx + rx,
                cy,
            ),
            MetaPathOp::Close,
        ];
        self.emit_mapped(&raw, true)
    }

    #[allow(clippy::too_many_arguments)]
    fn arc_like(
        &mut self,
        l: f32,
        t: f32,
        r: f32,
        b: f32,
        sx: f32,
        sy: f32,
        ex: f32,
        ey: f32,
        mode: ArcMode,
    ) -> Result<()> {
        let cx = (l + r) * 0.5;
        let cy = (t + b) * 0.5;
        let rx = ((r - l) * 0.5).abs();
        let ry = ((b - t) * 0.5).abs();
        if rx <= 1e-4 || ry <= 1e-4 {
            return Ok(());
        }
        let start = ((sy - cy) / ry).atan2((sx - cx) / rx);
        let end = ((ey - cy) / ry).atan2((ex - cx) / rx);
        let mut sweep = if self.dc.arc_clockwise {
            end - start
        } else {
            start - end
        };
        if sweep <= 1e-5 {
            sweep += std::f32::consts::TAU;
        }
        let signed_sweep = if self.dc.arc_clockwise { sweep } else { -sweep };
        let mut raw = arc_beziers(cx, cy, rx, ry, start, signed_sweep);
        match mode {
            ArcMode::Arc => self.emit_mapped(raw.as_slice(), false),
            ArcMode::ArcTo => {
                let end_angle = start + signed_sweep;
                let end_pt = (cx + rx * end_angle.cos(), cy + ry * end_angle.sin());
                let path = self.map_arc_from_cp(raw.as_slice());
                self.dc.cp = end_pt;
                self.emit_path(path, false, true)
            }
            ArcMode::Chord => {
                raw.push(MetaPathOp::Close);
                self.emit_mapped(raw.as_slice(), true)
            }
            ArcMode::Pie => {
                raw.push(MetaPathOp::Line(cx, cy));
                raw.push(MetaPathOp::Close);
                self.emit_mapped(raw.as_slice(), true)
            }
        }
    }

    fn angle_arc(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        start_deg: f32,
        sweep_deg: f32,
    ) -> Result<()> {
        if radius <= 0.0 {
            return Ok(());
        }
        let start = -start_deg.to_radians();
        let sweep = -sweep_deg.to_radians();
        let raw = arc_beziers(cx, cy, radius, radius, start, sweep);
        let path = self.map_arc_from_cp(raw.as_slice());
        let end = start + sweep;
        self.dc.cp = (cx + radius * end.cos(), cy + radius * end.sin());
        self.emit_path(path, false, true)
    }

    fn map_op(&self, op: MetaPathOp) -> MetaPathOp {
        match op {
            MetaPathOp::Move(x, y) => {
                let p = self.map_point(x, y);
                MetaPathOp::Move(p.0, p.1)
            }
            MetaPathOp::Line(x, y) => {
                let p = self.map_point(x, y);
                MetaPathOp::Line(p.0, p.1)
            }
            MetaPathOp::Cubic(x1, y1, x2, y2, x, y) => {
                let c1 = self.map_point(x1, y1);
                let c2 = self.map_point(x2, y2);
                let p = self.map_point(x, y);
                MetaPathOp::Cubic(c1.0, c1.1, c2.0, c2.1, p.0, p.1)
            }
            MetaPathOp::Close => MetaPathOp::Close,
        }
    }

    fn emit_mapped(&mut self, raw: &[MetaPathOp], fill: bool) -> Result<()> {
        let mut path = PathSink::with_capacity(raw.len());
        for &op in raw {
            path.push(self.map_op(op));
        }
        self.emit_path(path, fill, true)
    }

    fn map_arc_from_cp(&self, raw: &[MetaPathOp]) -> PathSink<VALIDATE_ONLY> {
        let prev = self.map_point(self.dc.cp.0, self.dc.cp.1);
        let mut path = PathSink::with_capacity(raw.len() + 1);
        for (idx, &op) in raw.iter().enumerate() {
            match self.map_op(op) {
                MetaPathOp::Move(x, y) if idx == 0 => {
                    path.push(MetaPathOp::Move(prev.0, prev.1));
                    path.push(MetaPathOp::Line(x, y));
                }
                mapped => path.push(mapped),
            }
        }
        path
    }

    fn emit_text(
        &mut self,
        x: f32,
        y: f32,
        run: TextRun,
        opts: u32,
        rect: Option<[f32; 4]>,
        dx: Vec<f32>,
    ) -> Result<()> {
        let (tx, ty) = if self.dc.text_align & TA_UPDATECP != 0 {
            self.dc.cp
        } else {
            (x, y)
        };
        let mut clipped = false;
        if let Some([l, t, r, b]) = rect {
            let p0 = self.map_point(l, t);
            let p1 = self.map_point(r, b);
            let rx = p0.0.min(p1.0);
            let ry = p0.1.min(p1.1);
            let rw = (p0.0 - p1.0).abs();
            let rh = (p0.1 - p1.1).abs();
            if opts & ETO_OPAQUE != 0 && rw > 0.0 && rh > 0.0 {
                self.push_op(|dc| MetaOp::Fill {
                    path: rect_path(rx, ry, rw, rh),
                    color: dc.bk_color,
                    even_odd: false,
                })?;
            }
            if opts & ETO_CLIPPED != 0 && rw > 0.0 && rh > 0.0 {
                self.push_op(|_| MetaOp::Save)?;
                self.push_op(|_| MetaOp::ClipRect {
                    x: rx,
                    y: ry,
                    width: rw,
                    height: rh,
                })?;
                clipped = true;
            }
        }
        if run.present {
            let (px, py) = self.map_point(tx, ty);
            let (sx, sy) = self.map_scale();
            let size = (self.dc.font.height.abs() * sy).max(1.0);
            self.push_op(|dc| MetaOp::Text {
                x: px,
                y: py,
                text: run.text,
                font: dc.font.face.as_deref().unwrap_or_default().to_owned(),
                size,
                bold: dc.font.bold,
                italic: dc.font.italic,
                underline: dc.font.underline,
                strikeout: dc.font.strikeout,
                color: dc.text_color,
                align: dc.text_align,
                angle_deg: dc.font.escapement_tenths_deg as f32 / 10.0,
                dx: dx.into_iter().map(|d| d * sx).collect(),
            })?;
        }
        if clipped {
            self.push_op(|_| MetaOp::Restore)?;
        }
        Ok(())
    }

    fn emit_dib(
        &mut self,
        data: &[u8],
        bits: Option<&[u8]>,
        indexed: bool,
        [dx, dy, dw, dh]: [f32; 4],
    ) -> Result<()> {
        let held = indexed.then(|| self.dc.palette.clone());
        let palette = held.as_ref().map(|p| p.as_deref().unwrap_or_default());
        let dib = Dib::parse(data, bits, palette)?;
        self.bitmap_bytes = self
            .bitmap_bytes
            .checked_add(dib.bmp_len()?)
            .ok_or("bitmap memory limit exceeded")?;
        if self.bitmap_bytes > MAX_BITMAP_TOTAL {
            return Err("bitmap memory limit exceeded");
        }
        let p0 = self.map_point(dx, dy);
        let p1 = self.map_point(dx + dw, dy + dh);
        let x = p0.0.min(p1.0);
        let y = p0.1.min(p1.1);
        let width = (p0.0 - p1.0).abs();
        let height = (p0.1 - p1.1).abs();
        if width <= 0.0 || height <= 0.0 {
            return Ok(());
        }
        let bmp = if VALIDATE_ONLY {
            Vec::new()
        } else {
            dib.into_bmp(palette)?
        };
        self.push_op(|_| MetaOp::Bitmap {
            x,
            y,
            width,
            height,
            bmp,
        })
    }

    fn emit_rop_fill(&mut self, dx: f32, dy: f32, dw: f32, dh: f32, rop: u32) -> Result<()> {
        let color = match rop {
            PATCOPY if self.dc.brush.visible() => self.dc.brush.color,
            BLACKNESS => 0x0000_0000,
            WHITENESS => 0x00FF_FFFF,
            _ => return Ok(()),
        };
        let p0 = self.map_point(dx, dy);
        let p1 = self.map_point(dx + dw, dy + dh);
        let x = p0.0.min(p1.0);
        let y = p0.1.min(p1.1);
        let w = (p0.0 - p1.0).abs();
        let h = (p0.1 - p1.1).abs();
        if w > 0.0 && h > 0.0 {
            self.push_op(|_| MetaOp::Fill {
                path: rect_path(x, y, w, h),
                color,
                even_odd: false,
            })?;
        }
        Ok(())
    }

    fn intersect_clip(&mut self, l: f32, t: f32, r: f32, b: f32) -> Result<()> {
        let p0 = self.map_point(l, t);
        let p1 = self.map_point(r, b);
        let x = p0.0.min(p1.0);
        let y = p0.1.min(p1.1);
        let width = (p0.0 - p1.0).abs();
        let height = (p0.1 - p1.1).abs();
        if width > 0.0 && height > 0.0 {
            self.dc.clip_pushed = true;
            self.push_op(|_| MetaOp::ClipRect {
                x,
                y,
                width,
                height,
            })?;
        }
        Ok(())
    }

    fn finish(mut self, explicit_bounds: Option<[f32; 4]>) -> Metafile {
        let bounds = explicit_bounds
            .filter(|&[l, t, r, b]| {
                [l, t, r, b].iter().all(|v| v.is_finite())
                    && (r - l).abs() > 1e-3
                    && (b - t).abs() > 1e-3
            })
            .or_else(|| compute_bounds(&self.ops))
            .unwrap_or([0.0, 0.0, 100.0, 100.0]);
        let [l, t, r, b] = bounds;
        let flip_x = r < l;
        let flip_y = b < t;
        let min_x = l.min(r);
        let min_y = t.min(b);
        let width = (r - l).abs().max(1.0);
        let height = (b - t).abs().max(1.0);
        let map_x = |x: f32| if flip_x { l - x } else { x - min_x };
        let map_y = |y: f32| if flip_y { t - y } else { y - min_y };
        let identity = !flip_x && !flip_y && min_x.to_bits() == 0 && min_y.to_bits() == 0;
        for op in &mut self.ops {
            match op {
                MetaOp::Fill { .. } | MetaOp::Stroke { .. } | MetaOp::Text { .. } if identity => {}
                MetaOp::Fill { path, .. } | MetaOp::Stroke { path, .. } => {
                    for p in path {
                        match p {
                            MetaPathOp::Move(x, y) | MetaPathOp::Line(x, y) => {
                                *x = map_x(*x);
                                *y = map_y(*y);
                            }
                            MetaPathOp::Cubic(x1, y1, x2, y2, x, y) => {
                                *x1 = map_x(*x1);
                                *y1 = map_y(*y1);
                                *x2 = map_x(*x2);
                                *y2 = map_y(*y2);
                                *x = map_x(*x);
                                *y = map_y(*y);
                            }
                            MetaPathOp::Close => {}
                        }
                    }
                }
                MetaOp::Text { x, y, .. } => {
                    *x = map_x(*x);
                    *y = map_y(*y);
                }
                MetaOp::Bitmap {
                    x,
                    y,
                    width: w,
                    height: h,
                    ..
                }
                | MetaOp::ClipRect {
                    x,
                    y,
                    width: w,
                    height: h,
                } => {
                    let x0 = map_x(*x);
                    let x1 = map_x(*x + *w);
                    let y0 = map_y(*y);
                    let y1 = map_y(*y + *h);
                    *x = x0.min(x1);
                    *y = y0.min(y1);
                    *w = (x0 - x1).abs();
                    *h = (y0 - y1).abs();
                }
                MetaOp::Save | MetaOp::Restore => {}
            }
        }
        Metafile {
            width,
            height,
            ops: self.ops,
        }
    }
}

#[derive(Clone, Copy)]
enum ArcMode {
    Arc,
    ArcTo,
    Chord,
    Pie,
}

const MAX_ARC_OPS: usize = 19;

struct ArcPath {
    ops: [MetaPathOp; MAX_ARC_OPS],
    len: usize,
}

impl ArcPath {
    fn push(&mut self, op: MetaPathOp) {
        self.ops[self.len] = op;
        self.len += 1;
    }

    fn as_slice(&self) -> &[MetaPathOp] {
        &self.ops[..self.len]
    }
}

fn arc_beziers(cx: f32, cy: f32, rx: f32, ry: f32, start: f32, sweep: f32) -> ArcPath {
    let steps = ((sweep.abs() / std::f32::consts::FRAC_PI_2).ceil() as usize).clamp(1, 16);
    let delta = sweep / steps as f32;
    let alpha = (4.0 / 3.0) * (delta / 4.0).tan();
    let mut ops = ArcPath {
        ops: [MetaPathOp::Close; MAX_ARC_OPS],
        len: 0,
    };
    let mut angle = start;
    let mut p0 = (cx + rx * angle.cos(), cy + ry * angle.sin());
    ops.push(MetaPathOp::Move(p0.0, p0.1));
    for _ in 0..steps {
        let next = angle + delta;
        let (s0, c0) = angle.sin_cos();
        let (s1, c1) = next.sin_cos();
        let p1 = (cx + rx * c1, cy + ry * s1);
        let cp1 = (p0.0 - alpha * rx * s0, p0.1 + alpha * ry * c0);
        let cp2 = (p1.0 + alpha * rx * s1, p1.1 - alpha * ry * c1);
        ops.push(MetaPathOp::Cubic(cp1.0, cp1.1, cp2.0, cp2.1, p1.0, p1.1));
        angle = next;
        p0 = p1;
    }
    ops
}

fn rect_path(x: f32, y: f32, w: f32, h: f32) -> Vec<MetaPathOp> {
    vec![
        MetaPathOp::Move(x, y),
        MetaPathOp::Line(x + w, y),
        MetaPathOp::Line(x + w, y + h),
        MetaPathOp::Line(x, y + h),
        MetaPathOp::Close,
    ]
}

fn compute_bounds(ops: &[MetaOp]) -> Option<[f32; 4]> {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut touch = |x: f32, y: f32| {
        if x.is_finite() && y.is_finite() {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
    };
    for op in ops {
        match op {
            MetaOp::Fill { path, .. } | MetaOp::Stroke { path, .. } => {
                for p in path {
                    match *p {
                        MetaPathOp::Move(x, y) | MetaPathOp::Line(x, y) => touch(x, y),
                        MetaPathOp::Cubic(x1, y1, x2, y2, x, y) => {
                            touch(x1, y1);
                            touch(x2, y2);
                            touch(x, y);
                        }
                        MetaPathOp::Close => {}
                    }
                }
            }
            MetaOp::Text {
                x, y, size, text, ..
            } => {
                touch(*x, *y);
                touch(*x + text.chars().count() as f32 * size * 0.6, *y + *size);
            }
            MetaOp::Bitmap {
                x,
                y,
                width,
                height,
                ..
            } => {
                touch(*x, *y);
                touch(*x + *width, *y + *height);
            }
            MetaOp::ClipRect { .. } | MetaOp::Save | MetaOp::Restore => {}
        }
    }
    (min_x.is_finite() && max_x > min_x && max_y > min_y).then_some([min_x, min_y, max_x, max_y])
}

fn color_ref(raw: u32) -> u32 {
    let r = raw & 0xFF;
    let g = (raw >> 8) & 0xFF;
    let b = (raw >> 16) & 0xFF;
    (r << 16) | (g << 8) | b
}

fn charset_encoding(charset: u8) -> Option<&'static encoding_rs::Encoding> {
    match charset {
        128 => Some(encoding_rs::SHIFT_JIS),
        129 | 130 => Some(encoding_rs::EUC_KR),
        134 => Some(encoding_rs::GBK),
        136 => Some(encoding_rs::BIG5),
        161 => Some(encoding_rs::WINDOWS_1253),
        162 => Some(encoding_rs::WINDOWS_1254),
        163 => Some(encoding_rs::WINDOWS_1258),
        177 => Some(encoding_rs::WINDOWS_1255),
        178 => Some(encoding_rs::WINDOWS_1256),
        186 => Some(encoding_rs::WINDOWS_1257),
        204 => Some(encoding_rs::WINDOWS_1251),
        238 => Some(encoding_rs::WINDOWS_1250),
        _ => None,
    }
}

fn dbcs_lead_byte(charset: u8, b: u8) -> bool {
    match charset {
        128 => matches!(b, 0x81..=0x9F | 0xE0..=0xFC),
        129 | 130 | 134 | 136 => b >= 0x81,
        _ => false,
    }
}

fn decode_ansi(bytes: &[u8], charset: u8) -> String {
    let trimmed = bytes
        .iter()
        .position(|&b| b == 0)
        .map_or(bytes, |end| &bytes[..end]);
    if trimmed.is_ascii() {
        return String::from_utf8_lossy(trimmed).into_owned();
    }
    if let Some(enc) = charset_encoding(charset) {
        return enc.decode_without_bom_handling(trimmed).0.into_owned();
    }
    if let Ok(utf8) = std::str::from_utf8(trimmed) {
        return utf8.to_string();
    }
    encoding_rs::WINDOWS_1252
        .decode_without_bom_handling(trimmed)
        .0
        .into_owned()
}

fn collapse_dbcs_dx(bytes: &[u8], charset: u8, raw_dx: Vec<f32>) -> Vec<f32> {
    if raw_dx.is_empty() || !matches!(charset, 128 | 129 | 130 | 134 | 136) {
        return raw_dx;
    }
    let trimmed = bytes
        .iter()
        .position(|&b| b == 0)
        .map_or(bytes, |end| &bytes[..end]);
    if trimmed.is_ascii() || raw_dx.len() < trimmed.len() {
        return raw_dx;
    }
    let mut out = Vec::with_capacity(trimmed.len());
    let mut i = 0;
    while i < trimmed.len() {
        if dbcs_lead_byte(charset, trimmed[i]) && i + 1 < trimmed.len() {
            out.push(raw_dx[i] + raw_dx[i + 1]);
            i += 2;
        } else {
            out.push(raw_dx[i]);
            i += 1;
        }
    }
    out
}

fn utf16_units(bytes: &[u8]) -> impl Iterator<Item = u16> + '_ {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|&u| u != 0)
}

fn decode_utf16le(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() / 2);
    out.extend(
        char::decode_utf16(utf16_units(bytes))
            .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER)),
    );
    out
}

#[derive(Default)]
struct TextRun {
    present: bool,
    text: String,
}

fn ansi_run<const VALIDATE_ONLY: bool>(bytes: &[u8], charset: u8) -> TextRun {
    TextRun {
        present: bytes.first().is_some_and(|&b| b != 0),
        text: if VALIDATE_ONLY {
            String::new()
        } else {
            decode_ansi(bytes, charset)
        },
    }
}

fn utf16_run<const VALIDATE_ONLY: bool>(bytes: &[u8]) -> TextRun {
    TextRun {
        present: utf16_units(bytes).next().is_some(),
        text: if VALIDATE_ONLY {
            String::new()
        } else {
            decode_utf16le(bytes)
        },
    }
}

fn parse_wmf<const VALIDATE_ONLY: bool>(data: &[u8]) -> Result<Metafile> {
    let (start, placeable_bounds) = if read32(data, 0)? == 0x9ac6_cdd7 {
        take(data, 0, 22)?;
        let l = f32::from(read16(data, 6)? as i16);
        let t = f32::from(read16(data, 8)? as i16);
        let r = f32::from(read16(data, 10)? as i16);
        let b = f32::from(read16(data, 12)? as i16);
        (22usize, Some([l, t, r, b]))
    } else {
        (0usize, None)
    };
    let data = data.get(start..).ok_or("truncated header")?;
    if !matches!(read16(data, 0)?, 1 | 2)
        || read16(data, 2)? != 9
        || !matches!(read16(data, 4)?, 0x100 | 0x300)
    {
        return Err("invalid header");
    }
    let size = (read32(data, 6)? as usize)
        .checked_mul(2)
        .ok_or("invalid size")?;
    let data = data.get(..size).ok_or("truncated metafile")?;
    let mut canvas = Canvas::<VALIDATE_ONLY>::new(true);
    let mut position = 18usize;
    let mut records = 0usize;
    let mut first_window_bounds: Option<[f32; 4]> = None;
    let mut has_win_org = false;
    while position < data.len() {
        records += 1;
        if records > MAX_RECORDS {
            return Err("too many WMF records");
        }
        let words = read32(data, position)? as usize;
        let rec_size = words.checked_mul(2).ok_or("invalid record size")?;
        if rec_size < 6 {
            return Err("invalid record size");
        }
        let rec = take(data, position, rec_size)?;
        let func = read16(rec, 4)?;
        position += rec_size;
        if func == 0 {
            if rec_size == 6 && position == data.len() {
                let bounds = if canvas.dc.view.has_vp_ext {
                    Some([
                        canvas.dc.view.vp_org.0,
                        canvas.dc.view.vp_org.1,
                        canvas.dc.view.vp_org.0 + canvas.dc.view.vp_ext.0,
                        canvas.dc.view.vp_org.1 + canvas.dc.view.vp_ext.1,
                    ])
                } else {
                    first_window_bounds.or(placeable_bounds)
                };
                return Ok(canvas.finish(bounds));
            }
            return Err("invalid end record");
        }
        match func {
            0x0201 => canvas.dc.bk_color = color_ref(read32(rec, 6)?),
            0x0102 => canvas.dc.bk_mode = u32::from(read16(rec, 6)?),
            0x0106 => canvas.dc.poly_fill_mode = u32::from(read16(rec, 6)?),
            0x0209 => canvas.dc.text_color = color_ref(read32(rec, 6)?),
            0x012E => canvas.dc.text_align = u32::from(read16(rec, 6)?),
            0x020B => {
                let y = f32::from(read16(rec, 6)? as i16);
                let x = f32::from(read16(rec, 8)? as i16);
                canvas.dc.view_mut().win_org = (x, y);
                has_win_org = true;
                if canvas.dc.view.has_win_ext && first_window_bounds.is_none() {
                    first_window_bounds = Some([
                        x,
                        y,
                        x + canvas.dc.view.win_ext.0,
                        y + canvas.dc.view.win_ext.1,
                    ]);
                }
            }
            0x020C => {
                let y = f32::from(read16(rec, 6)? as i16);
                let x = f32::from(read16(rec, 8)? as i16);
                if x.abs() > 1e-6 && y.abs() > 1e-6 {
                    canvas.dc.view_mut().win_ext = (x, y);
                    canvas.dc.view_mut().has_win_ext = true;
                    if first_window_bounds.is_none() {
                        let (ox, oy) = if has_win_org {
                            canvas.dc.view.win_org
                        } else {
                            (0.0, 0.0)
                        };
                        first_window_bounds = Some([ox, oy, ox + x, oy + y]);
                    }
                }
            }
            0x020D => {
                let y = f32::from(read16(rec, 6)? as i16);
                let x = f32::from(read16(rec, 8)? as i16);
                canvas.dc.view_mut().vp_org = (x, y);
            }
            0x020E => {
                let y = f32::from(read16(rec, 6)? as i16);
                let x = f32::from(read16(rec, 8)? as i16);
                if x.abs() > 1e-6 && y.abs() > 1e-6 {
                    canvas.dc.view_mut().vp_ext = (x, y);
                    canvas.dc.view_mut().has_vp_ext = true;
                }
            }
            0x020F => {
                let dy = f32::from(read16(rec, 6)? as i16);
                let dx = f32::from(read16(rec, 8)? as i16);
                canvas.dc.view_mut().win_org.0 += dx;
                canvas.dc.view_mut().win_org.1 += dy;
            }
            0x0410 => {
                let yd = f32::from(read16(rec, 6)? as i16);
                let yn = f32::from(read16(rec, 8)? as i16);
                let xd = f32::from(read16(rec, 10)? as i16);
                let xn = f32::from(read16(rec, 12)? as i16);
                if xd.abs() > 1e-6 && yd.abs() > 1e-6 {
                    canvas.dc.view_mut().win_ext.0 *= xn / xd;
                    canvas.dc.view_mut().win_ext.1 *= yn / yd;
                }
            }
            0x0211 => {
                let dy = f32::from(read16(rec, 6)? as i16);
                let dx = f32::from(read16(rec, 8)? as i16);
                canvas.dc.view_mut().vp_org.0 += dx;
                canvas.dc.view_mut().vp_org.1 += dy;
            }
            0x0412 => {
                let yd = f32::from(read16(rec, 6)? as i16);
                let yn = f32::from(read16(rec, 8)? as i16);
                let xd = f32::from(read16(rec, 10)? as i16);
                let xn = f32::from(read16(rec, 12)? as i16);
                if xd.abs() > 1e-6 && yd.abs() > 1e-6 {
                    canvas.dc.view_mut().vp_ext.0 *= xn / xd;
                    canvas.dc.view_mut().vp_ext.1 *= yn / yd;
                }
            }
            0x001E => canvas.save_dc()?,
            0x0127 => canvas.restore_dc(i32::from(read16(rec, 6)? as i16))?,
            0x0416 => {
                let b = f32::from(read16(rec, 6)? as i16);
                let r = f32::from(read16(rec, 8)? as i16);
                let t = f32::from(read16(rec, 10)? as i16);
                let l = f32::from(read16(rec, 12)? as i16);
                canvas.intersect_clip(l, t, r, b)?;
            }
            0x02FA => {
                let style = u32::from(read16(rec, 6)?);
                let width = f32::from((read16(rec, 8)? as i16).abs());
                let color = color_ref(read32(rec, 12)?);
                canvas.alloc_wmf_object(GdiObject::Pen(Pen {
                    style,
                    width,
                    color,
                    custom_dash: None,
                }))?;
            }
            0x02FC => {
                let style = u32::from(read16(rec, 6)?);
                let color = color_ref(read32(rec, 8)?);
                canvas.alloc_wmf_object(GdiObject::Brush(Brush { style, color }))?;
            }
            0x02FB => {
                let height = f32::from(read16(rec, 6)? as i16);
                let escapement = i32::from(read16(rec, 10)? as i16);
                let weight = read16(rec, 14)? as i16;
                let italic = rec.get(16).copied().unwrap_or(0) != 0;
                let underline = rec.get(17).copied().unwrap_or(0) != 0;
                let strikeout = rec.get(18).copied().unwrap_or(0) != 0;
                let charset = rec.get(19).copied().unwrap_or(0);
                let face = rec
                    .get(24..rec.len().min(56))
                    .filter(|_| !VALIDATE_ONLY)
                    .map(|bytes| Rc::from(decode_ansi(bytes, charset)));
                canvas.alloc_wmf_object(GdiObject::Font(Font {
                    height,
                    escapement_tenths_deg: escapement,
                    bold: weight >= 600,
                    italic,
                    underline,
                    strikeout,
                    charset,
                    face,
                }))?;
            }
            0x00F7 => {
                let count = usize::from(read16(rec, 8)?).min(256);
                canvas.alloc_wmf_object(GdiObject::Palette(read_palette::<VALIDATE_ONLY>(
                    rec, 10, count,
                )))?;
            }
            0x01F9 | 0x0142 => {
                canvas.alloc_wmf_object(GdiObject::Brush(Brush {
                    style: BS_NULL,
                    color: 0,
                }))?;
            }
            0x06FF => {
                let bounds = if rec.len() >= 26 {
                    Some([
                        f32::from(read16(rec, 18)? as i16),
                        f32::from(read16(rec, 20)? as i16),
                        f32::from(read16(rec, 22)? as i16),
                        f32::from(read16(rec, 24)? as i16),
                    ])
                } else {
                    None
                };
                canvas.alloc_wmf_object(GdiObject::Region(bounds))?;
            }
            0x012D | 0x0234 | 0x012C => {
                let idx = u32::from(read16(rec, 6)?);
                canvas.select_object(idx);
            }
            0x0228 | 0x0429 | 0x012B => {
                let rgn_idx = usize::from(read16(rec, 6)?);
                if let Some(&Some(GdiObject::Region(Some([l, t, r, b])))) =
                    canvas.objects.get(rgn_idx)
                {
                    if func == 0x0228 {
                        if let Ok(brush_idx) = read16(rec, 8) {
                            let saved = canvas.dc.brush;
                            canvas.select_object(u32::from(brush_idx));
                            canvas.rectangle(l, t, r, b)?;
                            canvas.dc.brush = saved;
                        }
                    } else if func == 0x012B {
                        canvas.rectangle(l, t, r, b)?;
                    } else {
                        let saved_brush = canvas.dc.brush;
                        canvas.dc.brush.style = BS_NULL;
                        canvas.rectangle(l, t, r, b)?;
                        canvas.dc.brush = saved_brush;
                    }
                }
            }
            0x01F0 => {
                let idx = u32::from(read16(rec, 6)?);
                canvas.delete_object(idx);
            }
            0x0214 => {
                let y = f32::from(read16(rec, 6)? as i16);
                let x = f32::from(read16(rec, 8)? as i16);
                canvas.dc.cp = (x, y);
            }
            0x0213 => {
                let y = f32::from(read16(rec, 6)? as i16);
                let x = f32::from(read16(rec, 8)? as i16);
                canvas.line_to(x, y)?;
            }
            0x0324 | 0x0325 => {
                let count = usize::from(read16(rec, 6)?);
                if count > MAX_POINTS {
                    return Err("too many points");
                }
                let pts = read_points_i16(rec, 8, count)?;
                if func == 0x0324 {
                    canvas.polygon(pts)?;
                } else {
                    canvas.polyline(pts, false)?;
                }
            }
            0x0538 => {
                let poly_count = usize::from(read16(rec, 6)?);
                if poly_count > MAX_POINTS {
                    return Err("too many polygons");
                }
                let mut total = 0usize;
                for i in 0..poly_count {
                    let c = usize::from(read16(rec, 8 + i * 2)?);
                    total = total.checked_add(c).ok_or("point overflow")?;
                    if total > MAX_POINTS {
                        return Err("too many points");
                    }
                }
                let mut cursor = 8 + poly_count * 2;
                let mut combined = PathSink::with_capacity(total + poly_count);
                for i in 0..poly_count {
                    let c = usize::from(read16(rec, 8 + i * 2)?);
                    let pts = read_points_i16(rec, cursor, c)?;
                    cursor += c * 4;
                    if pts.len() >= 2 {
                        canvas.add_line(&mut combined, pts);
                        combined.push(MetaPathOp::Close);
                    }
                }
                canvas.emit_path(combined, true, true)?;
            }
            0x041B => {
                let b = f32::from(read16(rec, 6)? as i16);
                let r = f32::from(read16(rec, 8)? as i16);
                let t = f32::from(read16(rec, 10)? as i16);
                let l = f32::from(read16(rec, 12)? as i16);
                canvas.rectangle(l, t, r, b)?;
            }
            0x061C => {
                let eh = f32::from(read16(rec, 6)? as i16);
                let ew = f32::from(read16(rec, 8)? as i16);
                let b = f32::from(read16(rec, 10)? as i16);
                let r = f32::from(read16(rec, 12)? as i16);
                let t = f32::from(read16(rec, 14)? as i16);
                let l = f32::from(read16(rec, 16)? as i16);
                canvas.round_rect(l, t, r, b, ew, eh)?;
            }
            0x0418 => {
                let b = f32::from(read16(rec, 6)? as i16);
                let r = f32::from(read16(rec, 8)? as i16);
                let t = f32::from(read16(rec, 10)? as i16);
                let l = f32::from(read16(rec, 12)? as i16);
                canvas.ellipse(l, t, r, b)?;
            }
            0x0817 | 0x081A | 0x0830 => {
                let ey = f32::from(read16(rec, 6)? as i16);
                let ex = f32::from(read16(rec, 8)? as i16);
                let sy = f32::from(read16(rec, 10)? as i16);
                let sx = f32::from(read16(rec, 12)? as i16);
                let b = f32::from(read16(rec, 14)? as i16);
                let r = f32::from(read16(rec, 16)? as i16);
                let t = f32::from(read16(rec, 18)? as i16);
                let l = f32::from(read16(rec, 20)? as i16);
                let mode = match func {
                    0x0817 => ArcMode::Arc,
                    0x081A => ArcMode::Pie,
                    _ => ArcMode::Chord,
                };
                canvas.arc_like(l, t, r, b, sx, sy, ex, ey, mode)?;
            }
            0x061D => {
                let rop = read32(rec, 6)?;
                let h = f32::from(read16(rec, 10)? as i16);
                let w = f32::from(read16(rec, 12)? as i16);
                let y = f32::from(read16(rec, 14)? as i16);
                let x = f32::from(read16(rec, 16)? as i16);
                canvas.emit_rop_fill(x, y, w, h, rop)?;
            }
            0x041F => {
                let color = color_ref(read32(rec, 6)?);
                let y = f32::from(read16(rec, 10)? as i16);
                let x = f32::from(read16(rec, 12)? as i16);
                let p = canvas.map_point(x, y);
                canvas.push_op(|_| MetaOp::Fill {
                    path: rect_path(p.0, p.1, 1.0, 1.0),
                    color,
                    even_odd: false,
                })?;
            }
            0x0521 => {
                let len = usize::from(read16(rec, 6)?);
                if len > MAX_TEXT_CHARS {
                    return Err("text too long");
                }
                let text = ansi_run::<VALIDATE_ONLY>(take(rec, 8, len)?, canvas.dc.font.charset);
                let pos_off = 8 + len.next_multiple_of(2);
                let y = f32::from(read16(rec, pos_off)? as i16);
                let x = f32::from(read16(rec, pos_off + 2)? as i16);
                canvas.emit_text(x, y, text, 0, None, Vec::new())?;
            }
            0x0A32 => {
                let y = f32::from(read16(rec, 6)? as i16);
                let x = f32::from(read16(rec, 8)? as i16);
                let len = usize::try_from(read16(rec, 10)? as i16).unwrap_or(0);
                if len > MAX_TEXT_CHARS {
                    return Err("text too long");
                }
                let opts = u32::from(read16(rec, 12)?);
                let mut cursor = 14usize;
                let rect = if opts & (ETO_OPAQUE | ETO_CLIPPED) != 0 {
                    let l = f32::from(read16(rec, cursor)? as i16);
                    let t = f32::from(read16(rec, cursor + 2)? as i16);
                    let r = f32::from(read16(rec, cursor + 4)? as i16);
                    let b = f32::from(read16(rec, cursor + 6)? as i16);
                    cursor += 8;
                    Some([l, t, r, b])
                } else {
                    None
                };
                let raw_text = take(rec, cursor, len)?;
                let charset = canvas.dc.font.charset;
                let text = ansi_run::<VALIDATE_ONLY>(raw_text, charset);
                cursor += len.next_multiple_of(2);
                let mut dx = Vec::new();
                if !VALIDATE_ONLY && cursor + len * 2 <= rec.len() {
                    dx.reserve(len);
                    for i in 0..len {
                        dx.push(f32::from(read16(rec, cursor + i * 2)? as i16));
                    }
                    dx = collapse_dbcs_dx(raw_text, charset, dx);
                }
                canvas.emit_text(x, y, text, opts, rect, dx)?;
            }
            _ => match func & 0xFF {
                0x43 => {
                    let rop = read32(rec, 6)?;
                    let usage = read16(rec, 10)?;
                    let dh = f32::from(read16(rec, 20)? as i16);
                    let dw = f32::from(read16(rec, 22)? as i16);
                    let dy = f32::from(read16(rec, 24)? as i16);
                    let dx = f32::from(read16(rec, 26)? as i16);
                    let dib = rec.get(28..).ok_or("truncated DIB record")?;
                    if dib.is_empty() {
                        canvas.emit_rop_fill(dx, dy, dw, dh, rop)?;
                    } else {
                        canvas.emit_dib(dib, None, usage == 1, [dx, dy, dw, dh])?;
                    }
                }
                0x41 => {
                    let rop = read32(rec, 6)?;
                    let dh = f32::from(read16(rec, 18)? as i16);
                    let dw = f32::from(read16(rec, 20)? as i16);
                    let dy = f32::from(read16(rec, 22)? as i16);
                    let dx = f32::from(read16(rec, 24)? as i16);
                    if words != usize::from(func >> 8) + 3 {
                        let dib = rec.get(26..).ok_or("truncated DIB record")?;
                        canvas.emit_dib(dib, None, false, [dx, dy, dw, dh])?;
                    } else {
                        canvas.emit_rop_fill(dx, dy, dw, dh, rop)?;
                    }
                }
                0x40 => {
                    let rop = read32(rec, 6)?;
                    let dh = f32::from(read16(rec, 14)? as i16);
                    let dw = f32::from(read16(rec, 16)? as i16);
                    let dy = f32::from(read16(rec, 18)? as i16);
                    let dx = f32::from(read16(rec, 20)? as i16);
                    if words != usize::from(func >> 8) + 3 {
                        let dib = rec.get(22..).ok_or("truncated DIB record")?;
                        canvas.emit_dib(dib, None, false, [dx, dy, dw, dh])?;
                    } else {
                        canvas.emit_rop_fill(dx, dy, dw, dh, rop)?;
                    }
                }
                0x33 => {
                    let usage = read16(rec, 6)?;
                    let dh = f32::from(read16(rec, 16)? as i16);
                    let dw = f32::from(read16(rec, 18)? as i16);
                    let dy = f32::from(read16(rec, 20)? as i16);
                    let dx = f32::from(read16(rec, 22)? as i16);
                    let dib = rec.get(24..).ok_or("truncated DIB record")?;
                    canvas.emit_dib(dib, None, usage == 1, [dx, dy, dw, dh])?;
                }
                0x22 | 0x23 => {
                    let rop = read32(rec, 6)?;
                    if func & 0xFF == 0x22 && rec.len() >= 22 {
                        let dh = f32::from(read16(rec, 14)? as i16);
                        let dw = f32::from(read16(rec, 16)? as i16);
                        let dy = f32::from(read16(rec, 18)? as i16);
                        let dx = f32::from(read16(rec, 20)? as i16);
                        canvas.emit_rop_fill(dx, dy, dw, dh, rop)?;
                    } else if func & 0xFF == 0x23 && rec.len() >= 26 {
                        let dh = f32::from(read16(rec, 18)? as i16);
                        let dw = f32::from(read16(rec, 20)? as i16);
                        let dy = f32::from(read16(rec, 22)? as i16);
                        let dx = f32::from(read16(rec, 24)? as i16);
                        canvas.emit_rop_fill(dx, dy, dw, dh, rop)?;
                    }
                }
                _ => {}
            },
        }
    }
    Err("missing end record")
}

fn parse_emf<const VALIDATE_ONLY: bool>(data: &[u8]) -> Result<Metafile> {
    if read32(data, 0)? != 1 || read32(data, 40)? != 0x464d_4520 {
        return Err("invalid header");
    }
    let header_size = read32(data, 4)? as usize;
    if header_size < 88 || !header_size.is_multiple_of(4) {
        return Err("invalid header size");
    }
    let total_bytes = read32(data, 48)? as usize;
    let data = take(data, 0, total_bytes)?;
    take(data, 0, header_size)?;
    let record_count = read32(data, 52)?;
    let rcl_bounds = [
        read32(data, 8)? as i32 as f32,
        read32(data, 12)? as i32 as f32,
        read32(data, 16)? as i32 as f32,
        read32(data, 20)? as i32 as f32,
    ];
    let explicit_bounds = (rcl_bounds[2] > rcl_bounds[0] && rcl_bounds[3] > rcl_bounds[1])
        .then_some([
            rcl_bounds[0],
            rcl_bounds[1],
            rcl_bounds[2] + 1.0,
            rcl_bounds[3] + 1.0,
        ]);
    let mut canvas = Canvas::<VALIDATE_ONLY>::new(false);
    let mut count = 1u64;
    let mut position = header_size;
    while position < data.len() {
        if count as usize > MAX_RECORDS {
            return Err("too many EMF records");
        }
        let rec_size = read32(data, position + 4)? as usize;
        if rec_size < 8 || !rec_size.is_multiple_of(4) {
            return Err("invalid record size");
        }
        let rec = take(data, position, rec_size)?;
        position += rec_size;
        count += 1;
        let kind = read32(rec, 0)?;
        match kind {
            14 => {
                if rec_size >= 20 && position == data.len() && count == u64::from(record_count) {
                    return Ok(canvas.finish(explicit_bounds));
                }
                return Err("invalid end record");
            }
            2..=6 => {
                let n = read32(rec, 24)? as usize;
                if n > MAX_POINTS {
                    return Err("too many points");
                }
                let pts = read_points_i32(rec, 28, n)?;
                match kind {
                    2 => canvas.poly_bezier(pts, false)?,
                    3 => canvas.polygon(pts)?,
                    4 => canvas.polyline(pts, false)?,
                    5 => canvas.poly_bezier(pts, true)?,
                    6 => canvas.polyline(pts, true)?,
                    _ => {}
                }
            }
            85..=89 => {
                let n = read32(rec, 24)? as usize;
                if n > MAX_POINTS {
                    return Err("too many points");
                }
                let pts = read_points_i16(rec, 28, n)?;
                match kind {
                    85 => canvas.poly_bezier(pts, false)?,
                    86 => canvas.polygon(pts)?,
                    87 => canvas.polyline(pts, false)?,
                    88 => canvas.poly_bezier(pts, true)?,
                    89 => canvas.polyline(pts, true)?,
                    _ => {}
                }
            }
            7 | 8 | 90 | 91 => {
                let poly_count = read32(rec, 24)? as usize;
                let total_pts = read32(rec, 28)? as usize;
                if poly_count > MAX_POINTS || total_pts > MAX_POINTS {
                    return Err("too many points");
                }
                let mut sum = 0usize;
                for i in 0..poly_count {
                    let c = read32(rec, 32 + i * 4)? as usize;
                    sum = sum.checked_add(c).ok_or("point overflow")?;
                    if sum > MAX_POINTS {
                        return Err("too many points");
                    }
                }
                let mut cursor = 32 + poly_count * 4;
                let is_16 = matches!(kind, 90 | 91);
                let is_poly = matches!(kind, 8 | 91);
                let mut combined = PathSink::with_capacity(sum + poly_count);
                for i in 0..poly_count {
                    let c = read32(rec, 32 + i * 4)? as usize;
                    let pts = if is_16 {
                        let p = read_points_i16(rec, cursor, c)?;
                        cursor += c * 4;
                        p
                    } else {
                        let p = read_points_i32(rec, cursor, c)?;
                        cursor += c * 8;
                        p
                    };
                    if pts.len() >= 2 {
                        canvas.add_line(&mut combined, pts);
                        if is_poly {
                            combined.push(MetaPathOp::Close);
                        }
                    }
                }
                canvas.emit_path(combined, is_poly, true)?;
            }
            9 => {
                let x = read32(rec, 8)? as i32 as f32;
                let y = read32(rec, 12)? as i32 as f32;
                if x.abs() > 1e-6 && y.abs() > 1e-6 {
                    canvas.dc.view_mut().win_ext = (x, y);
                    canvas.dc.view_mut().has_win_ext = true;
                }
            }
            10 => {
                canvas.dc.view_mut().win_org = (
                    read32(rec, 8)? as i32 as f32,
                    read32(rec, 12)? as i32 as f32,
                );
            }
            11 => {
                let x = read32(rec, 8)? as i32 as f32;
                let y = read32(rec, 12)? as i32 as f32;
                if x.abs() > 1e-6 && y.abs() > 1e-6 {
                    canvas.dc.view_mut().vp_ext = (x, y);
                    canvas.dc.view_mut().has_vp_ext = true;
                }
            }
            12 => {
                canvas.dc.view_mut().vp_org = (
                    read32(rec, 8)? as i32 as f32,
                    read32(rec, 12)? as i32 as f32,
                );
            }
            15 => {
                let x = read32(rec, 8)? as i32 as f32;
                let y = read32(rec, 12)? as i32 as f32;
                let color = color_ref(read32(rec, 16)?);
                let p = canvas.map_point(x, y);
                canvas.push_op(|_| MetaOp::Fill {
                    path: rect_path(p.0, p.1, 1.0, 1.0),
                    color,
                    even_odd: false,
                })?;
            }
            18 => canvas.dc.bk_mode = read32(rec, 8)?,
            19 => canvas.dc.poly_fill_mode = read32(rec, 8)?,
            22 => canvas.dc.text_align = read32(rec, 8)?,
            24 => canvas.dc.text_color = color_ref(read32(rec, 8)?),
            25 => canvas.dc.bk_color = color_ref(read32(rec, 8)?),
            27 => {
                let x = read32(rec, 8)? as i32 as f32;
                let y = read32(rec, 12)? as i32 as f32;
                canvas.dc.cp = (x, y);
                if canvas.in_path {
                    let p = canvas.map_point(x, y);
                    canvas.path.push(MetaPathOp::Move(p.0, p.1));
                    canvas.path_has_start = true;
                }
            }
            30 => {
                let l = read32(rec, 8)? as i32 as f32;
                let t = read32(rec, 12)? as i32 as f32;
                let r = read32(rec, 16)? as i32 as f32;
                let b = read32(rec, 20)? as i32 as f32;
                canvas.intersect_clip(l, t, r, b)?;
            }
            31 => {
                let xn = read32(rec, 8)? as i32 as f32;
                let xd = read32(rec, 12)? as i32 as f32;
                let yn = read32(rec, 16)? as i32 as f32;
                let yd = read32(rec, 20)? as i32 as f32;
                if xd.abs() > 1e-6 && yd.abs() > 1e-6 {
                    canvas.dc.view_mut().vp_ext.0 *= xn / xd;
                    canvas.dc.view_mut().vp_ext.1 *= yn / yd;
                }
            }
            32 => {
                let xn = read32(rec, 8)? as i32 as f32;
                let xd = read32(rec, 12)? as i32 as f32;
                let yn = read32(rec, 16)? as i32 as f32;
                let yd = read32(rec, 20)? as i32 as f32;
                if xd.abs() > 1e-6 && yd.abs() > 1e-6 {
                    canvas.dc.view_mut().win_ext.0 *= xn / xd;
                    canvas.dc.view_mut().win_ext.1 *= yn / yd;
                }
            }
            33 => canvas.save_dc()?,
            34 => canvas.restore_dc(read32(rec, 8)? as i32)?,
            35 => {
                canvas.dc.view_mut().world = read_xform(rec, 8)?;
            }
            36 => {
                let xf = read_xform(rec, 8)?;
                let mode = read32(rec, 32)?;
                canvas.dc.view_mut().world = match mode {
                    MWT_IDENTITY => Matrix::identity(),
                    MWT_LEFTMULTIPLY => Matrix::multiply(xf, canvas.dc.view.world),
                    MWT_RIGHTMULTIPLY => Matrix::multiply(canvas.dc.view.world, xf),
                    MWT_SET => xf,
                    _ => canvas.dc.view.world,
                };
            }
            37 | 48 => canvas.select_object(read32(rec, 8)?),
            38 => {
                let handle = read32(rec, 8)?;
                let style = read32(rec, 12)?;
                let width = (read32(rec, 16)? as i32).abs() as f32;
                let color = color_ref(read32(rec, 24)?);
                canvas.set_emf_object(
                    handle,
                    GdiObject::Pen(Pen {
                        style,
                        width,
                        color,
                        custom_dash: None,
                    }),
                )?;
            }
            95 => {
                let handle = read32(rec, 8)?;
                let style = read32(rec, 28)?;
                let width = read32(rec, 32)? as f32;
                let color = color_ref(read32(rec, 40)?);
                let num_entries = (read32(rec, 48)? as usize).min(32);
                let custom_dash = (!VALIDATE_ONLY && num_entries > 0).then(|| {
                    (0..num_entries)
                        .filter_map(|i| read32(rec, 52 + i * 4).ok())
                        .map(|v| (v as f32).max(0.5))
                        .collect()
                });
                canvas.set_emf_object(
                    handle,
                    GdiObject::Pen(Pen {
                        style,
                        width,
                        color,
                        custom_dash,
                    }),
                )?;
            }
            39 => {
                let handle = read32(rec, 8)?;
                let style = read32(rec, 12)?;
                let color = color_ref(read32(rec, 16)?);
                canvas.set_emf_object(handle, GdiObject::Brush(Brush { style, color }))?;
            }
            40 => canvas.delete_object(read32(rec, 8)?),
            49 => {
                let handle = read32(rec, 8)?;
                let count = usize::from(read16(rec, 14)?).min(256);
                let palette = read_palette::<VALIDATE_ONLY>(rec, 16, count);
                canvas.set_emf_object(handle, GdiObject::Palette(palette))?;
            }
            82 => {
                let handle = read32(rec, 8)?;
                let height = read32(rec, 12)? as i32 as f32;
                let escapement = read32(rec, 20)? as i32;
                let weight = read32(rec, 28)? as i32;
                let italic = rec.get(32).copied().unwrap_or(0) != 0;
                let underline = rec.get(33).copied().unwrap_or(0) != 0;
                let strikeout = rec.get(34).copied().unwrap_or(0) != 0;
                let charset = rec.get(35).copied().unwrap_or(0);
                let face = rec
                    .get(40..rec.len().min(104))
                    .filter(|_| !VALIDATE_ONLY)
                    .map(|bytes| Rc::from(decode_utf16le(bytes)));
                canvas.set_emf_object(
                    handle,
                    GdiObject::Font(Font {
                        height,
                        escapement_tenths_deg: escapement,
                        bold: weight >= 600,
                        italic,
                        underline,
                        strikeout,
                        charset,
                        face,
                    }),
                )?;
            }
            93 | 94 => {
                let handle = read32(rec, 8)?;
                canvas.set_emf_object(handle, GdiObject::Dummy)?;
            }
            41 => {
                let cx = read32(rec, 8)? as i32 as f32;
                let cy = read32(rec, 12)? as i32 as f32;
                let radius = read32(rec, 16)? as f32;
                let start = read_f32(rec, 20)?;
                let sweep = read_f32(rec, 24)?;
                canvas.angle_arc(cx, cy, radius, start, sweep)?;
            }
            42 | 43 => {
                let l = read32(rec, 8)? as i32 as f32;
                let t = read32(rec, 12)? as i32 as f32;
                let r = read32(rec, 16)? as i32 as f32;
                let b = read32(rec, 20)? as i32 as f32;
                if kind == 42 {
                    canvas.ellipse(l, t, r, b)?;
                } else {
                    canvas.rectangle(l, t, r, b)?;
                }
            }
            44 => {
                let l = read32(rec, 8)? as i32 as f32;
                let t = read32(rec, 12)? as i32 as f32;
                let r = read32(rec, 16)? as i32 as f32;
                let b = read32(rec, 20)? as i32 as f32;
                let w = read32(rec, 24)? as i32 as f32;
                let h = read32(rec, 28)? as i32 as f32;
                canvas.round_rect(l, t, r, b, w, h)?;
            }
            45 | 46 | 47 | 55 => {
                let l = read32(rec, 8)? as i32 as f32;
                let t = read32(rec, 12)? as i32 as f32;
                let r = read32(rec, 16)? as i32 as f32;
                let b = read32(rec, 20)? as i32 as f32;
                let sx = read32(rec, 24)? as i32 as f32;
                let sy = read32(rec, 28)? as i32 as f32;
                let ex = read32(rec, 32)? as i32 as f32;
                let ey = read32(rec, 36)? as i32 as f32;
                let mode = match kind {
                    45 => ArcMode::Arc,
                    46 => ArcMode::Chord,
                    47 => ArcMode::Pie,
                    _ => ArcMode::ArcTo,
                };
                canvas.arc_like(l, t, r, b, sx, sy, ex, ey, mode)?;
            }
            54 => {
                let x = read32(rec, 8)? as i32 as f32;
                let y = read32(rec, 12)? as i32 as f32;
                canvas.line_to(x, y)?;
            }
            56 | 92 => {
                let n = read32(rec, 24)? as usize;
                if n > MAX_POINTS {
                    return Err("too many points");
                }
                let (pts, types_off) = if kind == 92 {
                    (read_points_i16(rec, 28, n)?, 28 + n * 4)
                } else {
                    (read_points_i32(rec, 28, n)?, 28 + n * 8)
                };
                let types = take(rec, types_off, n)?;
                let mut ops = PathSink::with_capacity(n);
                let mut i = 0;
                while i < n {
                    let t = types[i];
                    let base = t & !PT_CLOSEFIGURE;
                    match base {
                        PT_MOVETO => {
                            let p = canvas.map_point(pts.get(i).0, pts.get(i).1);
                            ops.push(MetaPathOp::Move(p.0, p.1));
                            canvas.dc.cp = pts.get(i);
                            i += 1;
                        }
                        PT_LINETO => {
                            let p = canvas.map_point(pts.get(i).0, pts.get(i).1);
                            ops.push(MetaPathOp::Line(p.0, p.1));
                            canvas.dc.cp = pts.get(i);
                            if t & PT_CLOSEFIGURE != 0 {
                                ops.push(MetaPathOp::Close);
                            }
                            i += 1;
                        }
                        PT_BEZIERTO if i + 2 < n => {
                            let c1 = canvas.map_point(pts.get(i).0, pts.get(i).1);
                            let c2 = canvas.map_point(pts.get(i + 1).0, pts.get(i + 1).1);
                            let end = canvas.map_point(pts.get(i + 2).0, pts.get(i + 2).1);
                            ops.push(MetaPathOp::Cubic(c1.0, c1.1, c2.0, c2.1, end.0, end.1));
                            canvas.dc.cp = pts.get(i + 2);
                            if types[i + 2] & PT_CLOSEFIGURE != 0 {
                                ops.push(MetaPathOp::Close);
                            }
                            i += 3;
                        }
                        _ => i += 1,
                    }
                }
                canvas.emit_path(ops, false, true)?;
            }
            57 => canvas.dc.arc_clockwise = read32(rec, 8)? == 2,
            59 => {
                canvas.in_path = true;
                canvas.path.clear();
                canvas.path_has_start = false;
            }
            60 => {
                canvas.in_path = false;
            }
            61 => {
                if canvas.in_path {
                    canvas.path.push(MetaPathOp::Close);
                }
            }
            62..=64 => {
                canvas.in_path = false;
                let path = std::mem::take(&mut canvas.path);
                canvas.path_has_start = false;
                canvas.emit_path(path, kind == 62 || kind == 63, kind == 63 || kind == 64)?;
            }
            68 => {
                canvas.in_path = false;
                canvas.path.clear();
                canvas.path_has_start = false;
            }
            76 | 77 | 114 | 116 => {
                take(rec, 0, 100)?;
                let x = read32(rec, 24)? as i32 as f32;
                let y = read32(rec, 28)? as i32 as f32;
                let w = read32(rec, 32)? as i32 as f32;
                let h = read32(rec, 36)? as i32 as f32;
                let rop = read32(rec, 40)?;
                let usage = read32(rec, 80)?;
                let off_bmi = read32(rec, 84)? as usize;
                let cb_bmi = read32(rec, 88)? as usize;
                let off_bits = read32(rec, 92)? as usize;
                let cb_bits = read32(rec, 96)? as usize;
                if cb_bmi == 0 && cb_bits == 0 {
                    if kind == 76 {
                        canvas.emit_rop_fill(x, y, w, h, rop)?;
                    }
                    continue;
                }
                let min_off = if kind == 76 { 100 } else { 108 };
                if off_bmi < min_off || off_bits < min_off {
                    return Err("invalid DIB offsets");
                }
                let info = take(rec, off_bmi, cb_bmi)?;
                let bits = take(rec, off_bits, cb_bits)?;
                if off_bmi < off_bits + cb_bits && off_bits < off_bmi + cb_bmi {
                    return Err("overlapping DIB buffers");
                }
                canvas.emit_dib(info, Some(bits), usage == 1, [x, y, w, h])?;
            }
            80 => {
                take(rec, 0, 76)?;
                let x = read32(rec, 24)? as i32 as f32;
                let y = read32(rec, 28)? as i32 as f32;
                let w = read32(rec, 40)? as i32 as f32;
                let h = read32(rec, 44)? as i32 as f32;
                let off_bmi = read32(rec, 48)? as usize;
                let cb_bmi = read32(rec, 52)? as usize;
                let off_bits = read32(rec, 56)? as usize;
                let cb_bits = read32(rec, 60)? as usize;
                let usage = read32(rec, 64)?;
                if cb_bmi == 0 && cb_bits == 0 {
                    continue;
                }
                if off_bmi < 76 || off_bits < 76 {
                    return Err("invalid DIB offsets");
                }
                let info = take(rec, off_bmi, cb_bmi)?;
                let bits = take(rec, off_bits, cb_bits)?;
                if off_bmi < off_bits + cb_bits && off_bits < off_bmi + cb_bmi {
                    return Err("overlapping DIB buffers");
                }
                canvas.emit_dib(info, Some(bits), usage == 1, [x, y, w, h])?;
            }
            81 => {
                take(rec, 0, 80)?;
                let x = read32(rec, 24)? as i32 as f32;
                let y = read32(rec, 28)? as i32 as f32;
                let off_bmi = read32(rec, 48)? as usize;
                let cb_bmi = read32(rec, 52)? as usize;
                let off_bits = read32(rec, 56)? as usize;
                let cb_bits = read32(rec, 60)? as usize;
                let usage = read32(rec, 64)?;
                let w = read32(rec, 72)? as i32 as f32;
                let h = read32(rec, 76)? as i32 as f32;
                if cb_bmi == 0 && cb_bits == 0 {
                    continue;
                }
                if off_bmi < 80 || off_bits < 80 {
                    return Err("invalid DIB offsets");
                }
                let info = take(rec, off_bmi, cb_bmi)?;
                let bits = take(rec, off_bits, cb_bits)?;
                if off_bmi < off_bits + cb_bits && off_bits < off_bmi + cb_bmi {
                    return Err("overlapping DIB buffers");
                }
                canvas.emit_dib(info, Some(bits), usage == 1, [x, y, w, h])?;
            }
            83 | 84 => {
                take(rec, 0, 76)?;
                let x = read32(rec, 36)? as i32 as f32;
                let y = read32(rec, 40)? as i32 as f32;
                let n_chars = read32(rec, 44)? as usize;
                if n_chars > MAX_TEXT_CHARS {
                    return Err("text too long");
                }
                let off_string = read32(rec, 48)? as usize;
                let opts = read32(rec, 52)?;
                let rect = if opts & (ETO_OPAQUE | ETO_CLIPPED) != 0 {
                    Some([
                        read32(rec, 56)? as i32 as f32,
                        read32(rec, 60)? as i32 as f32,
                        read32(rec, 64)? as i32 as f32,
                        read32(rec, 68)? as i32 as f32,
                    ])
                } else {
                    None
                };
                let off_dx = read32(rec, 72)? as usize;
                let charset = canvas.dc.font.charset;
                let raw_ansi = if n_chars > 0 && off_string != 0 && kind != 84 {
                    Some(take(rec, off_string, n_chars)?)
                } else {
                    None
                };
                let text = if n_chars == 0 || off_string == 0 {
                    TextRun::default()
                } else if kind == 84 {
                    utf16_run::<VALIDATE_ONLY>(take(rec, off_string, n_chars * 2)?)
                } else {
                    ansi_run::<VALIDATE_ONLY>(raw_ansi.unwrap_or(&[]), charset)
                };
                let mut dx = Vec::new();
                if !VALIDATE_ONLY && off_dx >= 76 && off_dx + n_chars * 4 <= rec.len() {
                    dx.reserve(n_chars);
                    for i in 0..n_chars {
                        dx.push(read32(rec, off_dx + i * 4)? as i32 as f32);
                    }
                    if let Some(raw) = raw_ansi {
                        dx = collapse_dbcs_dx(raw, charset, dx);
                    }
                }
                canvas.emit_text(x, y, text, opts, rect, dx)?;
            }
            108 => {
                take(rec, 0, 36)?;
                let x = read32(rec, 8)? as i32 as f32;
                let y = read32(rec, 12)? as i32 as f32;
                let n_chars = read32(rec, 16)? as usize;
                if n_chars > MAX_TEXT_CHARS {
                    return Err("text too long");
                }
                let opts = read32(rec, 20)?;
                let text_off = if opts & ETO_NO_RECT != 0 { 36 } else { 52 };
                let text = if n_chars == 0 {
                    TextRun::default()
                } else if opts & ETO_SMALL_CHARS != 0 {
                    ansi_run::<VALIDATE_ONLY>(take(rec, text_off, n_chars)?, canvas.dc.font.charset)
                } else {
                    utf16_run::<VALIDATE_ONLY>(take(rec, text_off, n_chars * 2)?)
                };
                canvas.emit_text(x, y, text, 0, None, Vec::new())?;
            }
            _ => {}
        }
    }
    Err("missing end record")
}

fn read_xform(data: &[u8], offset: usize) -> Result<Matrix> {
    let m11 = read_f32(data, offset)?;
    let m12 = read_f32(data, offset + 4)?;
    let m21 = read_f32(data, offset + 8)?;
    let m22 = read_f32(data, offset + 12)?;
    let dx = read_f32(data, offset + 16)?;
    let dy = read_f32(data, offset + 20)?;
    if ![m11, m12, m21, m22, dx, dy].iter().all(|v| v.is_finite()) {
        return Err("non-finite transform");
    }
    Ok(Matrix {
        m11,
        m12,
        m21,
        m22,
        dx,
        dy,
    })
}

fn read_points_i16(data: &[u8], offset: usize, count: usize) -> Result<PointSlice<'_>> {
    let bytes = count.checked_mul(4).ok_or("point overflow")?;
    let slice = take(data, offset, bytes)?;
    Ok(PointSlice::Short(slice.as_chunks::<4>().0))
}

fn read_points_i32(data: &[u8], offset: usize, count: usize) -> Result<PointSlice<'_>> {
    let bytes = count.checked_mul(8).ok_or("point overflow")?;
    let slice = take(data, offset, bytes)?;
    Ok(PointSlice::Long(slice.as_chunks::<8>().0))
}

fn read_palette<const VALIDATE_ONLY: bool>(data: &[u8], offset: usize, count: usize) -> Palette {
    (!VALIDATE_ONLY && count > 0).then(|| {
        let entries: Vec<[u8; 3]> = (0..count)
            .filter_map(|i| {
                let at = offset + i * 4;
                data.get(at..at + 3).map(|rgb| [rgb[0], rgb[1], rgb[2]])
            })
            .collect();
        Rc::from(entries)
    })
}

fn take(data: &[u8], offset: usize, size: usize) -> Result<&[u8]> {
    let end = offset.checked_add(size).ok_or("invalid data size")?;
    data.get(offset..end).ok_or("truncated data")
}

fn read16(data: &[u8], offset: usize) -> Result<u16> {
    let bytes: [u8; 2] = take(data, offset, 2)?
        .try_into()
        .map_err(|_| "truncated word")?;
    Ok(u16::from_le_bytes(bytes))
}

fn read32(data: &[u8], offset: usize) -> Result<u32> {
    let bytes: [u8; 4] = take(data, offset, 4)?
        .try_into()
        .map_err(|_| "truncated dword")?;
    Ok(u32::from_le_bytes(bytes))
}

fn read_f32(data: &[u8], offset: usize) -> Result<f32> {
    Ok(f32::from_bits(read32(data, offset)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(values: &[u16]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    fn dwords(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    fn wmf_rec(func: u16, payload: &[u8]) -> Vec<u8> {
        let mut r = dwords(&[((6 + payload.len()).div_ceil(2)) as u32]);
        r.extend(words(&[func]));
        r.extend(payload);
        if !r.len().is_multiple_of(2) {
            r.push(0);
        }
        r
    }

    fn build_wmf(records: &[Vec<u8>]) -> Vec<u8> {
        let mut body = Vec::new();
        for r in records {
            body.extend(r);
        }
        body.extend(wmf_rec(0, &[]));
        let mut file = words(&[1, 9, 0x300]);
        file.extend(dwords(&[((18 + body.len()) / 2) as u32]));
        file.resize(18, 0);
        file.extend(body);
        file
    }

    fn emf_rec(kind: u32, payload: &[u8]) -> Vec<u8> {
        let size = (8 + payload.len()).next_multiple_of(4);
        let mut r = dwords(&[kind, size as u32]);
        r.extend(payload);
        r.resize(size, 0);
        r
    }

    fn build_emf(bounds: [i32; 4], records: &[Vec<u8>]) -> Vec<u8> {
        let mut body = Vec::new();
        for r in records {
            body.extend(r);
        }
        body.extend(emf_rec(14, &dwords(&[0, 0, 20])));
        let total = (88 + body.len()) as u32;
        let mut hdr = dwords(&[
            1,
            88,
            bounds[0] as u32,
            bounds[1] as u32,
            bounds[2] as u32,
            bounds[3] as u32,
            0,
            0,
            1000,
            1000,
            0x464d_4520,
            0x0001_0000,
            total,
            (records.len() + 2) as u32,
        ]);
        hdr.resize(88, 0);
        hdr.extend(body);
        hdr
    }

    #[test]
    fn parses_wmf_vectors_text_and_svg() {
        let wmf = build_wmf(&[
            wmf_rec(0x020B, &words(&[0, 0])),
            wmf_rec(0x020C, &words(&[100, 200])),
            wmf_rec(0x02FA, &words(&[0, 2, 0, 0x00FF, 0x0000])),
            wmf_rec(0x012D, &words(&[0])),
            wmf_rec(0x02FC, &words(&[0, 0xFF00, 0x0000, 0])),
            wmf_rec(0x012D, &words(&[1])),
            wmf_rec(0x041B, &words(&[80, 150, 10, 20])),
            wmf_rec(0x0418, &words(&[90, 180, 20, 100])),
            wmf_rec(0x0521, &[2, 0, b'H', b'i', 40, 0, 30, 0]),
        ]);
        let meta = parse(&wmf).expect("parse WMF");
        assert_eq!((meta.width, meta.height), (200.0, 100.0));
        assert!(meta.ops.iter().any(|op| matches!(
            op,
            MetaOp::Fill {
                color: 0x00FF00,
                ..
            }
        )));
        assert!(meta.ops.iter().any(|op| matches!(
            op,
            MetaOp::Stroke {
                color: 0xFF0000,
                ..
            }
        )));
        assert!(meta
            .ops
            .iter()
            .any(|op| matches!(op, MetaOp::Text { text, .. } if text == "Hi")));
        let svg = to_svg(&meta);
        assert!(svg.starts_with("<svg ") && svg.contains("viewBox=\"0 0 200.00 100.00\""));
        assert!(svg.contains(">Hi</text>"));
    }

    #[test]
    fn parses_emf_paths_transforms_and_unicode_text() {
        let mut text_rec = vec![0u8; 76 - 8];
        text_rec[28..32].copy_from_slice(&10i32.to_le_bytes());
        text_rec[32..36].copy_from_slice(&20i32.to_le_bytes());
        text_rec[36..40].copy_from_slice(&2u32.to_le_bytes());
        text_rec[40..44].copy_from_slice(&76u32.to_le_bytes());
        for ch in "가A".encode_utf16() {
            text_rec.extend(ch.to_le_bytes());
        }
        let emf = build_emf(
            [0, 0, 99, 49],
            &[
                emf_rec(39, &dwords(&[1, 0, 0x0011_2233, 0])),
                emf_rec(37, &dwords(&[1])),
                emf_rec(59, &[]),
                emf_rec(27, &dwords(&[5, 5])),
                emf_rec(54, &dwords(&[50, 5])),
                emf_rec(54, &dwords(&[50, 40])),
                emf_rec(61, &[]),
                emf_rec(60, &[]),
                emf_rec(63, &[]),
                emf_rec(84, &text_rec),
            ],
        );
        let meta = parse(&emf).expect("parse EMF");
        assert_eq!((meta.width, meta.height), (100.0, 50.0));
        assert!(meta.ops.iter().any(|op| matches!(
            op,
            MetaOp::Fill {
                color: 0x332211,
                ..
            }
        )));
        assert!(meta
            .ops
            .iter()
            .any(|op| matches!(op, MetaOp::Stroke { .. })));
        assert!(meta
            .ops
            .iter()
            .any(|op| matches!(op, MetaOp::Text { text, .. } if text == "가A")));
    }

    #[test]
    fn fixed_point_formatting_matches_std() {
        let edges = [
            0.0,
            -0.0,
            0.005,
            -0.005,
            0.125,
            2.675,
            -1234.565,
            1e20,
            f32::MAX,
            f32::NAN,
            f32::NEG_INFINITY,
        ];
        let sweep = (0..200_000u32).map(|i| f32::from_bits(i.wrapping_mul(21_481)));
        for value in edges.into_iter().chain(sweep) {
            let mut two = String::new();
            push_f32_2(&mut two, value);
            assert_eq!(two, format!("{value:.2}"));
            let mut three = String::new();
            push_fixed::<3>(&mut three, value);
            assert_eq!(three, format!("{value:.3}"));
        }
    }

    #[test]
    fn freed_wmf_slots_are_reused_lowest_first() {
        let mut canvas = Canvas::<false>::new(true);
        for _ in 0..4 {
            canvas.alloc_wmf_object(GdiObject::Dummy).expect("alloc");
        }
        for handle in [2, 0, 2] {
            canvas.delete_object(handle);
        }
        for expected in [0, 2, 4] {
            canvas
                .alloc_wmf_object(GdiObject::Region(None))
                .expect("alloc");
            assert!(matches!(
                canvas.objects[expected],
                Some(GdiObject::Region(None))
            ));
        }
        assert_eq!(canvas.objects.len(), 5);
    }

    #[test]
    fn wmf_hangeul_charset_decodes_cp949_and_collapses_dbcs_dx() {
        let mut ko_font = vec![0u8; 26];
        ko_font[0..2].copy_from_slice(&(-20i16).to_le_bytes());
        ko_font[13] = 129;
        ko_font[18..22].copy_from_slice(&[0xB1, 0xBC, 0xB8, 0xB2]);
        let mut ansi_font = vec![0u8; 26];
        ansi_font[0..2].copy_from_slice(&(-20i16).to_le_bytes());
        ansi_font[13] = 0;
        let mut ext_ko = Vec::new();
        ext_ko.extend(words(&[10, 20, 4, 0]));
        ext_ko.extend([0xB9, 0xAE, 0xC0, 0xDA]);
        ext_ko.extend(words(&[96, 0, 96, 0]));
        let mut ext_ansi = Vec::new();
        ext_ansi.extend(words(&[30, 20, 3, 0]));
        ext_ansi.extend([0x91, b'A', 0x92, 0]);
        let wmf = build_wmf(&[
            wmf_rec(0x020B, &words(&[0, 0])),
            wmf_rec(0x020C, &words(&[200, 300])),
            wmf_rec(0x02FB, &ko_font),
            wmf_rec(0x012D, &words(&[0])),
            wmf_rec(0x0A32, &ext_ko),
            wmf_rec(0x02FB, &ansi_font),
            wmf_rec(0x012D, &words(&[1])),
            wmf_rec(0x0A32, &ext_ansi),
        ]);
        let meta = parse(&wmf).expect("parse WMF");
        assert!(meta.ops.iter().any(|op| matches!(
            op,
            MetaOp::Text { text, font, dx, .. }
                if text == "문자" && font == "굴림" && dx == &[96.0, 96.0]
        )));
        assert!(meta
            .ops
            .iter()
            .any(|op| matches!(op, MetaOp::Text { text, .. } if text == "\u{2018}A\u{2019}")));
    }
}

use super::object::Edge;
use super::object::{DEVICE_UNIT, multi_rail};
use super::{Renderer, object_pos, pt};
use crate::fonts::{FaceId, GlyphInfo};
use crate::profile::{Profile, Profiles};
use crate::scene::{self, GlyphRun, Item, PathOp};
use hwp_model::{
    Border, CharPr, Compose, FIXED_SPACE, FontFace, LineSeg, NO_BREAK_SPACE, Note, ParaPr,
    Paragraph, RunItem, TabPr,
};
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Lang {
    Hangul,
    Latin,
    Hanja,
    Japanese,
    Other,
    Symbol,
    #[allow(dead_code)]
    User,
}

impl Lang {
    pub const COUNT: usize = 7;

    pub fn of(ch: char) -> Self {
        match u32::from(ch) {
            0xAC00..=0xD7A3
            | 0x1100..=0x11FF
            | 0x3130..=0x318F
            | 0xA960..=0xA97F
            | 0xD7B0..=0xD7FF => Self::Hangul,
            0x0020..=0x007E | 0x00A0..=0x024F | 0x2005 | 0x2007 => Self::Latin,
            0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF | 0x2E80..=0x2FDF => Self::Hanja,
            0x3040..=0x30FF | 0x31F0..=0x31FF => Self::Japanese,
            0x2000..=0x2BFF | 0x3000..=0x303F | 0xFF00..=0xFFEF => Self::Symbol,
            _ => Self::Other,
        }
    }

    pub fn name(self) -> &'static str {
        [
            "hangul", "latin", "hanja", "japanese", "other", "symbol", "user",
        ][self as usize]
    }
}

const HAS_UNDERLINE: u8 = 1;
const HAS_STRIKEOUT: u8 = 1 << 1;
const HAS_TRACK: u8 = 1 << 2;
const HAS_COMPOSE: u8 = 1 << 3;
const HAS_TAB_LEADER: u8 = 1 << 4;
const HAS_BG_SHADE: u8 = 1 << 5;
const HAS_CHAR_BORDER: u8 = 1 << 6;
const MULTI_RAIL_UNDERLINE_SCALE: f64 = 3.0;

pub(crate) struct Atom<'a> {
    pub ch: char,
    pub char_pr: i32,
    pub object: Option<&'a RunItem>,
    pub filler: bool,
    pub note_ref: bool,
    pub note: Option<&'a Note>,
    pub tab_width: Option<f32>,
    pub tab_leader: &'a str,
    pub track: Option<bool>,
    pub compose: Option<&'a Compose>,
    pub source: Option<u32>,
}

impl<'a> Atom<'a> {
    pub fn plain(ch: char, char_pr: i32) -> Self {
        Self {
            ch,
            char_pr,
            object: None,
            filler: false,
            note_ref: false,
            note: None,
            tab_width: None,
            tab_leader: "NONE",
            track: None,
            compose: None,
            source: None,
        }
    }

    fn filler(char_pr: i32) -> Self {
        Self {
            filler: true,
            ..Self::plain(' ', char_pr)
        }
    }
}

pub(crate) const TRACK_COLOR: u32 = 0xFF_00_00;
const TRACK_STROKE: f32 = 0.45;

const LEADER_DOT: char = '\u{B7}';
const LEADER_DOT_SLOT: f32 = 0.25;
const CENTERED_ASCENT: f32 = 0.85;

#[derive(Clone, Copy)]
pub(crate) struct Style {
    pub face: Option<FaceId>,
    pub size: f32,
    pub ratio: f32,
    pub ascii_scale: f32,
    pub bold_stroke: Option<f32>,
    pub italic: bool,
    pub ascent: f32,
    pub descent: f32,
    pub x_height: f32,
    pub hft: Option<usize>,
    pub substituted: bool,
    pub known_profile: bool,
    pub profile: Option<&'static Profile>,
    pub spacing_scale: f32,
    pub dy: f32,
}

fn line_text(line: &Line<'_>) -> String {
    let mut text = String::new();
    for glyph in &line.glyphs {
        match glyph.kind {
            Kind::Text | Kind::Space if !invisible(glyph.ch) => text.push(glyph.ch),
            Kind::Tab | Kind::FixedTab => text.push('\t'),
            _ => {}
        }
    }
    text.truncate(text.trim_end().len());
    text
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Advances {
    Exact,
    Hancom,
}

const GLYPH_UNIT: f32 = 72.0 / 1800.0;

fn hancom_advance(em: f32, size: f32) -> f32 {
    let size_units = (size / GLYPH_UNIT + 1e-3).floor();
    (em * size_units + 0.5 + 1e-3).floor() * GLYPH_UNIT
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Text,
    Space,
    Tab,
    FixedTab,
    Object,
}

struct Glyph<'a> {
    kind: Kind,
    ch: char,
    x: f32,
    advance: f32,
    spacing: f32,
    pdf_character_spacing: Option<f32>,
    face: Option<FaceId>,
    glyph: u32,
    size: f32,
    scale_x: f32,
    substituted: bool,
    italic: bool,
    bold_stroke: Option<f32>,
    dy: f32,
    ascent: f32,
    descent: f32,
    x_height: f32,
    char_pr: &'a CharPr,
    leader: &'a str,
    object: Option<&'a RunItem>,
    track: Option<bool>,
    compose: Option<&'a Compose>,
    source: Option<u32>,
}

impl Glyph<'_> {
    fn flags(&self) -> u8 {
        let cp = self.char_pr;
        let leader = matches!(self.kind, Kind::Tab | Kind::FixedTab) && self.leader != "NONE";
        [
            (
                cp.underline != "NONE" && !cp.underline.is_empty(),
                HAS_UNDERLINE,
            ),
            (cp.strikeout, HAS_STRIKEOUT),
            (self.track.is_some(), HAS_TRACK),
            (self.compose.is_some(), HAS_COMPOSE),
            (leader, HAS_TAB_LEADER),
            (cp.shade_color.is_some(), HAS_BG_SHADE),
            (
                cp.border_fill_id_ref != 0 && self.kind != Kind::Object,
                HAS_CHAR_BORDER,
            ),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .fold(0, |flags, (_, flag)| flags | flag)
    }
}

pub(crate) struct Placed<'a> {
    pub item: &'a RunItem,
    pub x: f32,
}

pub(crate) struct Line<'a> {
    glyphs: Vec<Glyph<'a>>,
    pub width: f32,
    pub full_width: f32,
    last_spacing: f32,
    flags: u8,
    pub objects: Vec<Placed<'a>>,
}

impl Line<'_> {
    pub(crate) fn tracked(&self) -> bool {
        self.glyphs
            .iter()
            .any(|glyph| glyph.track.is_some() && glyph.kind == Kind::Text)
    }

    pub(crate) fn descent(&self) -> f32 {
        self.glyphs
            .iter()
            .map(|glyph| glyph.descent)
            .fold(0.0, f32::max)
    }

    pub(crate) fn align_vertically(&mut self, align: &str, height: f32) -> Option<f32> {
        let offset = |glyph: &Glyph| match align {
            "TOP" => Some(glyph.ascent),
            "CENTER" => Some((height - glyph.size).max(0.0) / 2.0 + glyph.size * CENTERED_ASCENT),
            "BOTTOM" => Some(height - glyph.descent),
            _ => None,
        };
        let tallest = self
            .glyphs
            .iter()
            .filter(|glyph| glyph.kind == Kind::Text)
            .max_by(|a, b| a.size.total_cmp(&b.size))?;
        let line = offset(tallest)?;
        for glyph in &mut self.glyphs {
            if glyph.kind == Kind::Text {
                glyph.dy += offset(glyph).unwrap_or(line) - line;
            }
        }
        Some(line)
    }

    fn measure(&mut self) {
        let mut pen = 0.0;
        for glyph in &mut self.glyphs {
            glyph.x = pen;
            pen += glyph.advance;
        }
        self.full_width = pen;
        let last = self.glyphs.iter().rposition(|glyph| match glyph.kind {
            Kind::Space => false,
            Kind::Tab => {
                glyph.leader != "NONE"
                    || (glyph.char_pr.underline != "NONE" && !glyph.char_pr.underline.is_empty())
                    || glyph.char_pr.strikeout
            }
            _ => true,
        });
        self.width = last.map_or(0.0, |index| {
            self.glyphs[index].x + self.glyphs[index].advance
        });
        self.last_spacing = last.map_or(0.0, |index| self.glyphs[index].spacing);
        self.objects = self
            .glyphs
            .iter()
            .filter_map(|glyph| glyph.object.map(|item| Placed { item, x: glyph.x }))
            .collect();
    }
}

fn is_pua(ch: char) -> bool {
    matches!(ch, '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{FFFFD}' | '\u{100000}'..='\u{10FFFD}')
}

fn fallback_chars(ch: char) -> &'static [char] {
    match ch {
        '\u{30FB}' | '\u{2027}' => &['·', '.'],
        '\u{275A}' => &['│', '|'],
        '\u{223C}' => &['~', '∼'],
        '\u{2600}' => &['★', '*'],
        '\u{2611}' => &['✓', '□', 'v'],
        '\u{2610}' => &['□'],
        '\u{2612}' => &['×', '□'],
        '\u{F02D}' => &['−', '-'],
        '\u{F046}' => &['☞', '→', '>'],
        '\u{F06C}' => &['●', '•'],
        '\u{F06D}' => &['○', '◦'],
        '\u{F06E}' => &['■', '▪'],
        '\u{F06F}' | '\u{F070}' | '\u{F071}' | '\u{F072}' => &['☐', '□', '▫'],
        '\u{F073}' | '\u{F074}' | '\u{F075}' | '\u{F076}' => &['◆', '◇'],
        '\u{F077}' | '\u{F0A8}' => &['◇', '◆'],
        '\u{F09E}' => &['·', '•'],
        '\u{F09F}' | '\u{F0B7}' => &['•', '·'],
        '\u{F0A1}' => &['○', '◦'],
        '\u{F0A4}' => &['◎', '○'],
        '\u{F0A7}' => &['▪', '■'],
        '\u{F0AB}' => &['★', '*'],
        '\u{F0D7}' => &['×'],
        '\u{F0D8}' => &['▶', '→', '>'],
        '\u{F0FC}' => &['✓', 'v'],
        '\u{F0FD}' => &['☒', '×', '□'],
        '\u{F0FE}' => &['☑', '✓', '■'],
        '\u{F02B1}' => &['①', '1'],
        '\u{F02B2}' => &['②', '2'],
        '\u{F02B3}' => &['③', '3'],
        '\u{F02B4}' => &['④', '4'],
        '\u{F02B5}' => &['⑤', '5'],
        '\u{F02B6}' => &['⑥', '6'],
        '\u{F02B7}' => &['⑦', '7'],
        '\u{F02B8}' => &['⑧', '8'],
        '\u{F02B9}' => &['⑨', '9'],
        '\u{F02BA}' => &['⑩', '0'],
        '\u{F0854}'..='\u{F085F}' => &['●', '•'],
        _ => &[],
    }
}

pub fn lang_of(ch: char) -> &'static str {
    Lang::of(ch).name()
}

fn no_line_start(ch: char) -> bool {
    matches!(
        ch,
        '.' | ','
            | ')'
            | ']'
            | '}'
            | '!'
            | '?'
            | ':'
            | ';'
            | '\''
            | '"'
            | '%'
            | '~'
            | '\u{2019}'
            | '\u{201D}'
            | '\u{2026}'
            | '\u{00B7}'
            | '\u{3001}'
            | '\u{3002}'
            | '\u{3009}'
            | '\u{300B}'
            | '\u{300D}'
            | '\u{300F}'
            | '\u{3011}'
            | '\u{FF09}'
            | '\u{FF0C}'
            | '\u{FF0E}'
    )
}

fn wide(ch: char) -> bool {
    matches!(Lang::of(ch), Lang::Hangul | Lang::Hanja | Lang::Japanese)
}

const SCRIPT_SCALE: f32 = 0.64;

pub(super) fn invisible(ch: char) -> bool {
    ch.is_control()
        || matches!(
            ch,
            '\u{200B}'..='\u{200F}' | '\u{FEFF}' | '\u{FFFC}' | FIELD_START
        )
}

const FIELD_START: char = '\u{FFF9}';

fn is_field_start(id: &str) -> bool {
    id == "hp:fieldBegin" || id.starts_with('%')
}

const EXACT_TAB_SEGMENT: usize = 256;

pub(crate) struct TabStops<'a> {
    stops: Vec<(f32, &'a str, &'a str)>,
    interval: f32,
}

impl<'a> TabStops<'a> {
    fn new(tab_pr: Option<&'a TabPr>, interval: f32) -> Self {
        let mut stops: Vec<(f32, &'a str, &'a str)> = tab_pr
            .map(|tab_pr| {
                tab_pr
                    .stops
                    .iter()
                    .map(|stop| (pt(stop.position), stop.kind.as_str(), stop.leader.as_str()))
                    .collect()
            })
            .unwrap_or_default();
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        Self {
            stops,
            interval: if interval > 0.0 { interval } else { 40.0 },
        }
    }

    fn after(&self, pen: f32) -> (f32, &'a str, &'a str) {
        self.stops
            .iter()
            .find(|stop| stop.0 > pen + 0.01)
            .copied()
            .unwrap_or((
                (pen / self.interval).floor() * self.interval + self.interval,
                "LEFT",
                "NONE",
            ))
    }
}

fn tab_start(kind: &str, target: f32, segment: f32, decimal: f32) -> f32 {
    match kind {
        "RIGHT" => target - segment,
        "CENTER" => target - segment / 2.0,
        "DECIMAL" => target - decimal,
        _ => target,
    }
}

struct AlignedTab<'a> {
    kind: &'a str,
    target: f32,
    before: f32,
    advances: Vec<f32>,
    segment: f32,
    decimal: f32,
    decimal_closed: bool,
    ink: Option<(usize, f32, f32)>,
}

impl AlignedTab<'_> {
    fn pen_after(&self, count: usize, segment: f32) -> f32 {
        let start = tab_start(self.kind, self.target, self.segment, self.decimal);
        let start = self.before + (start - self.before).max(0.0);
        if count <= EXACT_TAB_SEGMENT {
            self.advances[..count]
                .iter()
                .fold(start, |pen, advance| pen + advance)
        } else {
            start + segment
        }
    }
}

struct RunningLine<'a> {
    stops: Arc<TabStops<'a>>,
    pen: f32,
    ink: f32,
    spacing: f32,
    tab: Option<AlignedTab<'a>>,
}

impl<'a> RunningLine<'a> {
    fn new(stops: Arc<TabStops<'a>>) -> Self {
        Self {
            stops,
            pen: 0.0,
            ink: 0.0,
            spacing: 0.0,
            tab: None,
        }
    }

    fn push(&mut self, glyph: &Glyph) {
        if matches!(glyph.kind, Kind::Tab | Kind::FixedTab) {
            (self.ink, self.spacing) = self.ink();
            self.pen = self.full_width();
            self.tab = None;
        }
        if glyph.kind == Kind::Tab {
            let (target, kind, _) = self.stops.after(self.pen);
            if matches!(kind, "RIGHT" | "CENTER" | "DECIMAL") {
                self.tab = Some(AlignedTab {
                    kind,
                    target,
                    before: self.pen,
                    advances: Vec::new(),
                    segment: 0.0,
                    decimal: 0.0,
                    decimal_closed: false,
                    ink: None,
                });
            } else {
                self.pen += (target - self.pen).max(0.0);
            }
            return;
        }
        let inked = glyph.kind != Kind::Space;
        if let Some(tab) = &mut self.tab {
            tab.advances.push(glyph.advance);
            tab.segment += glyph.advance;
            tab.decimal_closed |= glyph.ch == '.';
            if !tab.decimal_closed {
                tab.decimal += glyph.advance;
            }
            if inked {
                tab.ink = Some((tab.advances.len(), tab.segment, glyph.spacing));
            }
        } else {
            self.pen += glyph.advance;
            if inked {
                (self.ink, self.spacing) = (self.pen, glyph.spacing);
            }
        }
    }

    fn full_width(&self) -> f32 {
        self.tab.as_ref().map_or(self.pen, |tab| {
            tab.pen_after(tab.advances.len(), tab.segment)
        })
    }

    fn ink(&self) -> (f32, f32) {
        self.tab
            .as_ref()
            .and_then(|tab| {
                tab.ink
                    .map(|(count, segment, spacing)| (tab.pen_after(count, segment), spacing))
            })
            .unwrap_or((self.ink, self.spacing))
    }
}

pub(crate) struct Head<'a> {
    pub line: Line<'a>,
    pub width: f32,
    pub auto_indent: bool,
}

impl<'a> Renderer<'a> {
    pub(crate) fn atoms(&mut self, para: &'a Paragraph) -> Vec<Atom<'a>> {
        let wide = self.doc.wchar_positions;
        let expected = para
            .runs
            .iter()
            .flat_map(|run| &run.items)
            .map(|item| match item {
                RunItem::Text(text) => text.len(),
                _ => 8,
            })
            .sum();
        let mut out: Vec<Atom<'a>> = Vec::with_capacity(expected);
        let mut source = 0u32;
        let pad = |out: &mut Vec<Atom<'a>>, width: usize, start: usize, char_pr: i32| {
            if wide {
                while out.len() - start < width {
                    out.push(Atom::filler(char_pr));
                }
            }
        };
        for run in &para.runs {
            let cp = run.char_pr_id;
            for item in &run.items {
                let start = out.len();
                match item {
                    RunItem::Text(text) => {
                        for ch in text.chars() {
                            let at = out.len();
                            out.push(Atom {
                                source: Some(source),
                                ..Atom::plain(ch, cp)
                            });
                            source += 1;
                            pad(&mut out, ch.len_utf16(), at, cp);
                        }
                    }
                    RunItem::Skip(count) => {
                        if wide {
                            for _ in 0..(*count).max(0) {
                                out.push(Atom::filler(cp));
                            }
                        }
                    }
                    RunItem::Tab => {
                        out.push(Atom::plain('\t', cp));
                        pad(&mut out, 8, start, cp);
                    }
                    RunItem::SizedTab(width) => {
                        out.push(Atom {
                            tab_width: Some(pt(*width)),
                            ..Atom::plain('\u{FFFC}', cp)
                        });
                        pad(&mut out, 8, start, cp);
                    }
                    RunItem::FormattedTab(tab) => {
                        let width = tab
                            .width
                            .filter(|width| width.is_finite() && *width > 0.0)
                            .map(pt);
                        out.push(Atom {
                            tab_width: width,
                            tab_leader: tab.leader.as_str(),
                            ..Atom::plain(if width.is_some() { '\u{FFFC}' } else { '\t' }, cp)
                        });
                        pad(&mut out, 8, start, cp);
                    }
                    RunItem::LineBreak => {
                        out.push(Atom {
                            source: Some(source),
                            ..Atom::plain('\n', cp)
                        });
                        source += 1;
                    }
                    RunItem::Table(_) | RunItem::Picture(_) | RunItem::Shape(_) => {
                        out.push(Atom {
                            object: Some(item),
                            ..Atom::plain('\u{FFFC}', cp)
                        });
                        for _ in 0..7 {
                            out.push(Atom::filler(cp));
                        }
                    }
                    RunItem::AutoNum(kind) => {
                        for ch in self.auto_number(kind).chars() {
                            out.push(Atom::plain(ch, cp));
                        }
                        pad(&mut out, 8, start, cp);
                    }
                    RunItem::Control(id) => {
                        if is_field_start(id) {
                            out.push(Atom::plain(FIELD_START, cp));
                        }
                        pad(&mut out, 8, start, cp);
                    }
                    RunItem::Compose(compose) => {
                        out.push(Atom {
                            compose: Some(compose),
                            ..Atom::plain(compose_frame(&compose.shape).unwrap_or('\u{25CB}'), cp)
                        });
                        pad(&mut out, 8, start, cp);
                    }
                    RunItem::Note(note) => {
                        for (index, ch) in note_number_text(note).chars().enumerate() {
                            out.push(Atom {
                                note_ref: true,
                                note: (index == 0).then_some(note),
                                ..Atom::plain(ch, cp)
                            });
                        }
                        pad(&mut out, 8, start, cp);
                    }
                    RunItem::Header { .. }
                    | RunItem::Footer { .. }
                    | RunItem::PageHiding { .. }
                    | RunItem::NewNum(_)
                    | RunItem::PageNum { .. } => {
                        out.push(Atom {
                            object: Some(item),
                            filler: true,
                            ..Atom::plain('\u{200B}', cp)
                        });
                        pad(&mut out, 8, start, cp);
                    }
                }
            }
        }
        if wide && !self.doc.track_markup_hidden {
            for mark in &para.tracks {
                let end = (mark.end as usize).min(out.len());
                for atom in out.iter_mut().take(end).skip(mark.start as usize) {
                    atom.track = Some(mark.insert);
                }
            }
        }
        out
    }

    fn auto_number(&mut self, kind: &str) -> String {
        match kind {
            "TOTAL_PAGE" => {
                if self.in_body && self.total_pages.is_none() {
                    self.saw_early_total = true;
                }
                let total = if self.in_body {
                    self.total_pages.unwrap_or(self.page_count())
                } else {
                    self.page_count()
                };
                total.to_string()
            }
            "FOOTNOTE" | "ENDNOTE" => self.current_note.clone().unwrap_or_default(),
            "PAGE" => self
                .page
                .map_or(1, |page| self.page_number(page))
                .to_string(),
            _ => String::new(),
        }
    }

    fn font_face(&self, lang: &str, id: i32) -> &'a FontFace {
        static DEFAULT: std::sync::OnceLock<FontFace> = std::sync::OnceLock::new();
        let doc = self.doc;
        doc.font_face(lang, id)
            .unwrap_or_else(|| DEFAULT.get_or_init(|| FontFace::new("함초롬돋움".to_string())))
    }

    pub(crate) fn style(&mut self, char_pr: i32, lang: Lang, note_ref: bool) -> Style {
        let key = (char_pr, lang, note_ref);
        if let Some((held, style)) = self.last_style
            && held == key
        {
            return style;
        }
        let cached = self
            .styles
            .get(&(char_pr, note_ref))
            .and_then(|langs| langs[lang as usize]);
        let style = match cached {
            Some(style) => style,
            None => {
                let style = self.resolve_style(char_pr, lang, note_ref);
                self.styles
                    .entry((char_pr, note_ref))
                    .or_insert([None; Lang::COUNT])[lang as usize] = Some(style);
                style
            }
        };
        self.last_style = Some((key, style));
        style
    }

    fn resolve_style(&mut self, char_pr: i32, lang: Lang, note_ref: bool) -> Style {
        let lang = lang.name();
        let cp = self.char_pr(char_pr);
        let id = cp
            .font_ref
            .get(lang)
            .or_else(|| cp.font_ref.get("hangul"))
            .copied()
            .unwrap_or(0);
        let face = self.font_face(lang, id);
        let height = if note_ref {
            cp.height * 0.75
        } else {
            cp.height
        };
        let relative = cp.rel_sz.get(lang).copied().unwrap_or(100.0) as f32;
        let size = (pt(height) * relative / 100.0).max(1.0)
            * if cp.supscript || cp.sub_script {
                SCRIPT_SCALE
            } else {
                1.0
            };
        let ratio = (cp.ratio.get(lang).copied().unwrap_or(100.0) as f32 / 100.0).max(0.2);
        let hft = (lang == "latin" && face.face_type == 2)
            .then(|| self.fonts.hft_latin(&face.name, cp.bold, cp.italic))
            .flatten();
        let direct = self
            .rules
            .direct_match(self.fonts, face, lang, cp.bold, cp.italic);
        let substituted = direct.is_none();
        let (profile, known_profile) = if substituted {
            if let Some(index) = self.rules.profile_for_style(face, lang, cp.bold, cp.italic) {
                (Some(index), true)
            } else if !self
                .rules
                .primary_fallback_installed(self.fonts, face, cp.bold, cp.italic)
            {
                (
                    self.rules
                        .fallback_profile_for_style(face, lang, cp.bold, cp.italic),
                    false,
                )
            } else {
                (None, false)
            }
        } else if lang == "latin" && face.face_type == 2 && hft.is_none() {
            let p = Profiles::builtin().index_styled(&face.name, lang, cp.bold, cp.italic);
            (p, p.is_some())
        } else {
            let (_, real_bold, real_italic) = direct.unwrap();
            let missing_bold = cp.bold && !real_bold;
            let missing_italic = cp.italic && !real_italic;
            if missing_bold || missing_italic {
                let p = self
                    .rules
                    .profile_for_style(face, lang, cp.bold, cp.italic)
                    .filter(|&index| {
                        let p = Profiles::builtin().get(index);
                        (missing_bold && p.weight >= 600) || (missing_italic && p.italic)
                    });
                (p, p.is_some())
            } else {
                (None, false)
            }
        };
        let bold = cp.bold
            || (known_profile
                && profile.is_some_and(|index| Profiles::builtin().get(index).bold()));
        let resolved = self
            .rules
            .resolve_styled(self.fonts, face, lang, bold, cp.italic);
        let mut metrics = resolved.map(|(id, _, _)| self.fonts.metrics(id));
        if let Some((ascent, descent, x_height)) =
            profile.and_then(|index| Profiles::builtin().get(index).vertical)
            && let Some(metrics) = metrics.as_mut()
        {
            metrics.ascent = ascent;
            metrics.descent = descent;
            metrics.x_height = x_height;
        }
        let ascii_scale = if known_profile
            && lang == "latin"
            && let Some(index) = profile
            && let Some(target_mean) = Profiles::builtin().get(index).ascii_mean()
            && let Some((id, _, _)) = resolved
            && let Some(fallback_mean) = self.fonts.ascii_mean(id)
            && fallback_mean > 0.0
            && target_mean < fallback_mean * 0.96
        {
            (((target_mean / fallback_mean).clamp(0.5, 1.0)) * 10000.0).round() / 10000.0
        } else {
            1.0
        };
        let full = (pt(cp.height) * relative / 100.0).max(1.0);
        let base = full
            * if cp.supscript || cp.sub_script {
                SCRIPT_SCALE
            } else {
                1.0
            };
        let offset = cp.offset.get(lang).copied().unwrap_or(0.0) as f32 / 100.0 * size;
        let dy = if note_ref {
            -0.85 * (base - size) + offset
        } else if cp.supscript {
            -0.44 * full + offset
        } else if cp.sub_script {
            0.12 * full + offset
        } else {
            offset
        };
        Style {
            face: resolved.map(|(id, _, _)| id),
            size,
            ratio,
            ascii_scale,
            bold_stroke: (bold && !resolved.is_some_and(|(_, is_bold, _)| is_bold))
                .then_some(size * 0.02),
            italic: cp.italic && !resolved.is_some_and(|(_, _, is_italic)| is_italic),
            ascent: metrics.map_or(0.85, |metrics| metrics.ascent) * size,
            descent: metrics.map_or(0.15, |metrics| metrics.descent) * size,
            x_height: metrics.map_or(0.5, |metrics| metrics.x_height) * size,
            hft,
            substituted,
            known_profile,
            profile: profile.map(|index| Profiles::builtin().get(index)),
            spacing_scale: 1.0 + cp.spacing.get(lang).copied().unwrap_or(0.0) as f32 / 100.0,
            dy,
        }
    }

    fn glyph_fallbacks(&mut self) -> Vec<FaceId> {
        if let Some(faces) = self.glyph_fallbacks.take() {
            return faces;
        }
        let rules = self.rules;
        let mut seen = HashSet::new();
        let mut faces: Vec<_> = rules
            .fallback_glyph
            .iter()
            .chain(&rules.fallback_gothic)
            .chain(&rules.fallback_serif)
            .filter_map(|name| self.fonts.find(name, false).map(|(id, _)| id))
            .collect();
        seen.extend(faces.iter().copied());
        faces.extend(self.fonts.embeddable_faces().filter(|id| seen.insert(*id)));
        faces
    }

    fn glyph_for(&mut self, face: Option<FaceId>, ch: char) -> Option<(FaceId, GlyphInfo)> {
        if let Some(found) = self.glyph_for_raw(face, ch) {
            return Some(found);
        }
        for alt in fallback_chars(ch) {
            if let Some(found) = self.glyph_for_raw(face, *alt) {
                return Some(found);
            }
        }
        None
    }

    fn glyph_for_raw(&mut self, face: Option<FaceId>, ch: char) -> Option<(FaceId, GlyphInfo)> {
        if let Some(face) = face
            && let Some(info) = self.fonts.glyph(face, ch).filter(|info| info.glyph != 0)
        {
            return Some((face, info));
        }
        if is_pua(ch) {
            return None;
        }
        if let Some(found) = self.fallback_glyphs.get(&(face, ch)) {
            return *found;
        }
        let fallbacks = self.glyph_fallbacks();
        let found = fallbacks.iter().find_map(|&fallback| {
            if !self.fonts.covers(fallback, ch) {
                return None;
            }
            self.fonts
                .glyph(fallback, ch)
                .filter(|info| info.glyph != 0)
                .map(|info| (fallback, info))
        });
        self.glyph_fallbacks = Some(fallbacks);
        self.fallback_glyphs.insert((face, ch), found);
        found
    }

    pub(crate) fn shape(
        &mut self,
        atoms: &[Atom<'a>],
        tab_pr: Option<&'a TabPr>,
        advances: Advances,
    ) -> Line<'a> {
        let mut glyphs: Vec<Glyph<'a>> = atoms
            .iter()
            .filter_map(|atom| self.glyph(atom, advances))
            .collect();
        self.place_tabs(&mut glyphs, tab_pr);
        let flags = glyphs.iter().fold(0, |flags, glyph| flags | glyph.flags());
        let mut line = Line {
            flags,
            glyphs,
            width: 0.0,
            full_width: 0.0,
            last_spacing: 0.0,
            objects: Vec::new(),
        };
        line.measure();
        line
    }

    fn glyph(&mut self, atom: &Atom<'a>, advances: Advances) -> Option<Glyph<'a>> {
        #[cfg(test)]
        {
            self.shaped_atoms += 1;
        }
        let control = atom.filler && atom.ch == '\u{200B}' && atom.object.is_some();
        if atom.filler && !control {
            return None;
        }
        let cp = self.char_pr(atom.char_pr);
        let blank = Glyph {
            kind: Kind::Text,
            ch: atom.ch,
            x: 0.0,
            advance: 0.0,
            spacing: 0.0,
            pdf_character_spacing: None,
            face: None,
            glyph: 0,
            size: pt(cp.height),
            scale_x: 1.0,
            substituted: false,
            italic: false,
            bold_stroke: None,
            dy: 0.0,
            ascent: pt(cp.height) * 0.85,
            descent: pt(cp.height) * 0.15,
            x_height: pt(cp.height) * 0.5,
            char_pr: cp,
            leader: atom.tab_leader,
            object: None,
            track: atom.track,
            compose: atom.compose,
            source: atom.source,
        };
        if control {
            return Some(blank);
        }
        if let Some(item) = atom.object {
            let (width, _) = self.object_size(item);
            let margins = super::object_margins(item);
            return Some(Glyph {
                kind: Kind::Object,
                advance: if object_pos(item).treat_as_char {
                    width + pt(margins.left + margins.right)
                } else {
                    0.0
                },
                object: Some(item),
                ..blank
            });
        }
        if atom.ch == FIELD_START {
            return Some(blank);
        }
        let fixed_tab = atom
            .tab_width
            .filter(|width| width.is_finite() && *width > 0.0);
        if fixed_tab.is_none() && (atom.ch == '\n' || (atom.ch != '\t' && invisible(atom.ch))) {
            return None;
        }
        let tab = fixed_tab.is_some() || atom.ch == '\t';
        let lang = Lang::of(if tab { LEADER_DOT } else { atom.ch });
        let style = self.style(atom.char_pr, lang, atom.note_ref);
        let size = style.size;
        let spacing_scale = style.spacing_scale;
        let dy = style.dy;
        let styled = Glyph {
            size,
            scale_x: style.ratio,
            substituted: style.substituted,
            italic: style.italic,
            bold_stroke: style.bold_stroke,
            dy,
            ascent: style.ascent,
            descent: style.descent,
            x_height: style.x_height,
            face: style.face,
            ..blank
        };
        if tab {
            let (face, glyph) = match self.glyph_for(style.face, LEADER_DOT) {
                Some((face, info)) => (Some(face), info.glyph),
                None => (style.face, 0),
            };
            return Some(Glyph {
                kind: if fixed_tab.is_some() {
                    Kind::FixedTab
                } else {
                    Kind::Tab
                },
                advance: fixed_tab.unwrap_or(0.0),
                face,
                glyph,
                ..styled
            });
        }
        Some(match atom.ch {
            ' ' | '\u{3000}' | '\u{00A0}' | FIXED_SPACE | NO_BREAK_SPACE => {
                let mut profiled = false;
                let em = match atom.ch {
                    FIXED_SPACE => 0.25,
                    ' ' | NO_BREAK_SPACE if !cp.use_font_space => 0.5,
                    ' ' | NO_BREAK_SPACE => {
                        if let Some(w) = style
                            .hft
                            .and_then(|table| self.fonts.hft_advance(table, ' '))
                        {
                            profiled = true;
                            w
                        } else if let Some(w) =
                            style.profile.and_then(|profile| profile.advance(' '))
                        {
                            profiled = true;
                            w
                        } else {
                            self.glyph_for(style.face, ' ')
                                .map_or(0.5, |(_, info)| info.advance)
                        }
                    }
                    '\u{00A0}' => {
                        if let Some(w) = style
                            .profile
                            .and_then(|p| p.advance('\u{00A0}').or_else(|| p.advance(' ')))
                        {
                            profiled = true;
                            w
                        } else {
                            self.glyph_for(style.face, '\u{00A0}')
                                .map_or(0.5, |(_, info)| info.advance)
                        }
                    }
                    '\u{3000}' => {
                        if let Some(w) = style
                            .profile
                            .and_then(|p| p.advance('\u{3000}').or_else(|| p.advance('漢')))
                        {
                            profiled = true;
                            w
                        } else {
                            self.glyph_for(style.face, '\u{3000}')
                                .map_or(1.0, |(_, info)| info.advance)
                        }
                    }
                    ch => self
                        .glyph_for(style.face, ch)
                        .map_or(0.5, |(_, info)| info.advance),
                };
                let spacing = if atom.ch == NO_BREAK_SPACE {
                    1.0
                } else {
                    spacing_scale
                };
                let size = if cp.supscript || cp.sub_script {
                    size / SCRIPT_SCALE
                } else {
                    size
                };
                Glyph {
                    kind: Kind::Space,
                    advance: em * size * style.ratio * spacing,
                    substituted: style.substituted && !(style.known_profile && profiled),
                    ..styled
                }
            }
            ch => {
                let raw = if is_pua(ch) && style.substituted && !fallback_chars(ch).is_empty() {
                    None
                } else {
                    self.glyph_for_raw(style.face, ch)
                };
                let (face, glyph, em, used_fallback_char) = match raw {
                    Some((face, info)) => (Some(face), info.glyph, info.advance, false),
                    None => {
                        let mut found = None;
                        for alt in fallback_chars(ch) {
                            if let Some((face, info)) = self.glyph_for_raw(style.face, *alt) {
                                found = Some((Some(face), info.glyph, info.advance, true));
                                break;
                            }
                        }
                        found.unwrap_or((style.face, 0, 0.5, false))
                    }
                };
                let hft_em = style
                    .hft
                    .and_then(|table| self.fonts.hft_advance(table, ch));
                let em = hft_em.unwrap_or(em);
                let target = if hft_em.is_some() {
                    None
                } else {
                    style
                        .profile
                        .and_then(|profile| profile.advance(ch))
                        .or_else(|| {
                            (used_fallback_char || (style.substituted && !ch.is_ascii()))
                                .then(|| self.rules.fallback_glyph_advance(ch))
                                .flatten()
                        })
                };
                let (em, draw_scale, pdf_character_spacing) = match target {
                    Some(target) if ch.is_ascii() => {
                        let draw_scale = style.ascii_scale;
                        let cs = ((target - em * draw_scale) * size).max(0.0);
                        (target, draw_scale, Some(cs))
                    }
                    Some(target) if em > 0.0 && glyph != 0 => {
                        (target, ((target / em) * 10000.0).round() / 10000.0, None)
                    }
                    Some(target) => (target, 1.0, None),
                    None => (em, 1.0, None),
                };
                let advance = em * size * style.ratio;
                let placed = match advances {
                    Advances::Exact => advance,
                    Advances::Hancom => hancom_advance(em * style.ratio, size),
                } * spacing_scale;
                Glyph {
                    face,
                    glyph,
                    advance: placed,
                    spacing: placed - advance,
                    pdf_character_spacing,
                    scale_x: style.ratio * draw_scale,
                    substituted: style.substituted
                        && !(style.known_profile && target.is_some())
                        && hft_em.is_none(),
                    ..styled
                }
            }
        })
    }

    fn tab_stops(&mut self, tab_pr: Option<&'a TabPr>) -> Arc<TabStops<'a>> {
        let held = tab_pr.map_or(0, |tab_pr| std::ptr::from_ref(tab_pr) as usize);
        self.tab_stops
            .entry((held, self.tab_interval.to_bits()))
            .or_insert_with(|| Arc::new(TabStops::new(tab_pr, self.tab_interval)))
            .clone()
    }

    fn place_tabs(&mut self, glyphs: &mut [Glyph<'a>], tab_pr: Option<&'a TabPr>) {
        if !glyphs.iter().any(|glyph| glyph.kind == Kind::Tab) {
            return;
        }
        let stops = self.tab_stops(tab_pr);
        let mut pen = 0.0f32;
        for index in 0..glyphs.len() {
            if glyphs[index].kind == Kind::Tab {
                let (target, kind, leader) = stops.after(pen);
                let following = glyphs[index + 1..]
                    .iter()
                    .take_while(|glyph| !matches!(glyph.kind, Kind::Tab | Kind::FixedTab));
                let segment: f32 = following.clone().map(|glyph| glyph.advance).sum();
                let decimal = following
                    .take_while(|glyph| glyph.ch != '.')
                    .map(|glyph| glyph.advance)
                    .sum::<f32>();
                let start = tab_start(kind, target, segment, decimal);
                let glyph = &mut glyphs[index];
                glyph.advance = (start - pen).max(0.0);
                if glyph.leader == "NONE" {
                    glyph.leader = leader;
                }
            }
            pen += glyphs[index].advance;
        }
    }

    pub(crate) fn emit(&mut self, line: &Line<'a>, x: f32, baseline: f32, right: f32) {
        if line.flags & HAS_BG_SHADE != 0 {
            for (color, glyphs) in groups(&line.glyphs, |glyph| {
                glyph
                    .char_pr
                    .shade_color
                    .filter(|_| glyph.kind != Kind::Object)
            }) {
                let (ascent, descent, left, right) = extent(glyphs);
                self.fill(
                    scene::Rect::new(x + left, baseline - ascent, right - left, ascent + descent),
                    color,
                    1.0,
                );
            }
        }
        if line.flags & HAS_CHAR_BORDER != 0 {
            self.char_borders(line, x, baseline);
        }
        if self.records_text {
            self.record_text(line_text(line));
        }
        if self.rec.on
            && let Some(page) = self.page
        {
            let sourced = || line.glyphs.iter().filter(|glyph| glyph.source.is_some());
            let ascent = sourced()
                .map(|glyph| glyph.ascent - glyph.dy)
                .fold(0.0, f32::max);
            let descent = sourced()
                .map(|glyph| glyph.descent + glyph.dy)
                .fold(0.0, f32::max);
            let boxes: Vec<(u32, scene::Rect)> = sourced()
                .filter_map(|glyph| {
                    let index = glyph.source?;
                    Some((
                        index,
                        scene::Rect::new(
                            x + glyph.x,
                            baseline - ascent,
                            glyph.advance.max(0.0),
                            ascent + descent,
                        ),
                    ))
                })
                .collect();
            self.rec.chars(page, &boxes);
        }
        let mut run: Option<GlyphRun> = None;
        for (position, glyph) in line.glyphs.iter().enumerate() {
            if glyph.kind != Kind::Text || glyph.glyph == 0 {
                if run
                    .as_ref()
                    .is_some_and(|run| run.pdf_character_spacing.is_some())
                    && let Some(done) = run.take()
                {
                    self.add(Item::Glyphs(Box::new(done)));
                }
                continue;
            }
            let Some(face) = glyph.face else {
                continue;
            };
            let color = glyph.color();
            let same = run
                .as_ref()
                .is_some_and(|run| continues(run, glyph, face, baseline));
            if !same && let Some(done) = run.take() {
                self.add(Item::Glyphs(Box::new(done)));
            }
            let run = run.get_or_insert_with(|| {
                let mut run = GlyphRun {
                    face,
                    size: glyph.size,
                    origin: (x, baseline + glyph.dy),
                    scale_x: glyph.scale_x,
                    pdf_character_spacing: glyph.pdf_character_spacing,
                    italic: glyph.italic,
                    bold_stroke: glyph.bold_stroke,
                    color,
                    glyphs: Vec::new(),
                    text: String::new(),
                    ranges: Vec::new(),
                };
                let (count, bytes) = run_size(&run, &line.glyphs[position..], baseline);
                run.glyphs.reserve_exact(count);
                run.text.reserve_exact(bytes);
                run.ranges.reserve_exact(count);
                run
            });
            if let (Some(spacing), Some(glyph_spacing)) =
                (&mut run.pdf_character_spacing, glyph.pdf_character_spacing)
            {
                *spacing = spacing.max(glyph_spacing);
            }
            let start = run.text.len();
            run.text.push(glyph.ch);
            run.ranges.push(start..run.text.len());
            run.glyphs.push((glyph.glyph, glyph.x));
        }
        if let Some(done) = run {
            self.add(Item::Glyphs(Box::new(done)));
        }
        if line.flags & HAS_COMPOSE != 0 {
            for glyph in &line.glyphs {
                if let Some(compose) = glyph.compose {
                    self.compose_overlay(glyph, compose, x, baseline);
                }
            }
        }
        if line.flags & HAS_UNDERLINE != 0 {
            self.underlines(line, x, baseline);
        }
        if line.flags & HAS_STRIKEOUT != 0 {
            self.strikeouts(line, x, baseline);
        }
        if line.flags & HAS_TRACK != 0 {
            self.track_marks(line, x, baseline);
        }
        if line.flags & HAS_TAB_LEADER != 0 {
            for glyph in &line.glyphs {
                if matches!(glyph.kind, Kind::Tab | Kind::FixedTab)
                    && glyph.leader != "NONE"
                    && glyph.advance > 0.0
                {
                    self.tab_leader(glyph, x, baseline, right);
                }
            }
        }
    }

    fn char_borders(&mut self, line: &Line<'a>, x: f32, baseline: f32) {
        for (id, glyphs) in groups(&line.glyphs, |glyph| {
            Some(glyph.char_pr.border_fill_id_ref)
                .filter(|&id| id != 0 && glyph.kind != Kind::Object)
        }) {
            let Some(fill) = self.visible_fill(id) else {
                continue;
            };
            let (ascent, descent, left, right) = extent(glyphs);
            let rect =
                scene::Rect::new(x + left, baseline - ascent, right - left, ascent + descent);
            self.box_fill(fill, rect, (Edge::Drawn, Edge::Drawn));
        }
    }

    fn underlines(&mut self, line: &Line<'a>, x: f32, baseline: f32) {
        let underline = |glyph: &Glyph<'a>| {
            (glyph.char_pr.underline != "NONE"
                && !glyph.char_pr.underline.is_empty()
                && glyph.kind != Kind::Object)
                .then(|| {
                    let shape = match glyph.char_pr.underline_shape.as_str() {
                        "" | "NONE" => "SOLID",
                        shape => shape,
                    };
                    (
                        glyph.char_pr.underline_color,
                        glyph.char_pr.underline == "TOP",
                        shape,
                    )
                })
        };
        let content = line
            .glyphs
            .iter()
            .rposition(|glyph| glyph.kind != Kind::Space)
            .map_or(0, |last| last + 1);
        for ((color, top, shape), glyphs) in groups(&line.glyphs[..content], underline) {
            let (ascent, descent, left, right) = extent(glyphs);
            let thickness = (ascent * 0.05).max(0.6);
            let y = if top {
                baseline - ascent - thickness
            } else {
                baseline + descent * 0.6
            };
            let width = right - left + DEVICE_UNIT;
            if shape == "SOLID" {
                self.fill(scene::Rect::new(x + left, y, width, thickness), color, 1.0);
                continue;
            }
            let scale = if multi_rail(shape) {
                MULTI_RAIL_UNDERLINE_SCALE
            } else {
                1.0
            };
            let border = Border {
                border_type: shape.to_string(),
                width: f64::from(thickness) * 25.4 / 72.0 * scale,
                color,
            };
            let center = y + thickness / 2.0;
            self.border_line(&border, (x + left, center), (x + left + width, center));
        }
    }

    fn strikeouts(&mut self, line: &Line<'a>, x: f32, baseline: f32) {
        let strike = |glyph: &Glyph<'a>| {
            (glyph.char_pr.strikeout && glyph.kind != Kind::Object)
                .then_some(glyph.char_pr.strikeout_color)
        };
        for (color, glyphs) in groups(&line.glyphs, strike) {
            let (ascent, _, left, right) = extent(glyphs);
            self.fill(
                scene::Rect::new(
                    x + left,
                    baseline - ascent * 0.3,
                    right - left,
                    (ascent * 0.05).max(0.6),
                ),
                color,
                1.0,
            );
        }
    }

    fn track_marks(&mut self, line: &Line<'a>, x: f32, baseline: f32) {
        let tracked = |glyph: &Glyph<'a>| glyph.track.filter(|_| glyph.kind != Kind::Object);
        for (insert, glyphs) in groups(&line.glyphs, tracked) {
            if glyphs.iter().all(|glyph| glyph.kind != Kind::Text) {
                continue;
            }
            let (_, _, left, right) = extent(glyphs);
            let size = glyphs.iter().map(|glyph| glyph.size).fold(0.0, f32::max);
            let y = if insert {
                baseline + 0.165 * size
            } else {
                baseline - 0.359 * size
            };
            self.fill(
                scene::Rect::new(x + left, y - TRACK_STROKE / 2.0, right - left, TRACK_STROKE),
                TRACK_COLOR,
                1.0,
            );
        }
    }

    fn compose_overlay(&mut self, frame: &Glyph<'a>, compose: &'a Compose, x: f32, baseline: f32) {
        let char_pr = frame.char_pr.id;
        let mut inner = Vec::new();
        for ch in compose.text.chars() {
            let style = self.style(char_pr, Lang::of(ch), false);
            let size = (style.size + compose.char_size as f32).max(1.0);
            let scale = size / style.size;
            let Some((face, info)) = self.glyph_for(style.face, ch) else {
                continue;
            };
            let hft_em = style
                .hft
                .and_then(|table| self.fonts.hft_advance(table, ch));
            let base_em = hft_em.unwrap_or(info.advance);
            let target = if hft_em.is_some() {
                None
            } else {
                style.profile.and_then(|profile| profile.advance(ch))
            };
            let (em, draw_scale) = match target {
                Some(t) if !ch.is_ascii() && base_em > 0.0 => {
                    (t, ((t / base_em) * 10000.0).round() / 10000.0)
                }
                Some(t) => (t, style.ascii_scale),
                None => (base_em, 1.0),
            };
            let middle = (style.ascent - style.descent) * scale / 2.0;
            inner.push((
                ch,
                face,
                info,
                size,
                style.ratio * draw_scale,
                em * size * style.ratio,
                middle,
            ));
        }
        let frame_width = if frame.glyph == 0 {
            frame.advance
        } else {
            (frame.advance - frame.spacing).max(0.0)
        };
        let width: f32 = if compose.overlap {
            inner.iter().map(|item| item.5).fold(0.0, f32::max)
        } else {
            inner.iter().map(|item| item.5).sum()
        };
        let frame_middle = (frame.ascent - frame.descent) / 2.0;
        let color = if compose.shape.contains("REVERSAL") {
            0xFF_FF_FF
        } else {
            frame.char_pr.text_color
        };
        let mut pen = x + frame.x + (frame_width - width) / 2.0;
        for (ch, face, info, size, ratio, advance, middle) in inner {
            let left = if compose.overlap {
                x + frame.x + (frame_width - advance) / 2.0
            } else {
                pen
            };
            pen += advance;
            let mut text = String::new();
            text.push(ch);
            self.add(Item::Glyphs(Box::new(GlyphRun {
                face,
                size,
                origin: (left, baseline + frame.dy - (frame_middle - middle)),
                scale_x: ratio,
                pdf_character_spacing: None,
                italic: frame.italic,
                bold_stroke: frame.bold_stroke,
                color,
                glyphs: vec![(info.glyph, 0.0)],
                ranges: std::iter::once(0..text.len()).collect(),
                text,
            })));
        }
    }

    fn tab_leader(&mut self, glyph: &Glyph<'a>, x: f32, baseline: f32, right: f32) {
        let page_width = self
            .page
            .and_then(|page| self.pages.get(page))
            .map_or(0.0, |page| page.width);
        let color = glyph.char_pr.text_color;
        let thickness = (glyph.size * 0.05).max(0.1);
        let y = baseline - glyph.x_height / 2.0;
        let left = (x + glyph.x).max(0.0);
        let width = (x + glyph.x + glyph.advance).min(right).min(page_width) - left;
        if width.is_nan() || width <= 0.0 {
            return;
        }
        if glyph.leader == "DOT"
            && glyph.glyph != 0
            && let Some(face) = glyph.face
        {
            let slots = (width / (glyph.size * LEADER_DOT_SLOT)).floor().min(4096.0);
            let step = width / slots;
            let count = (slots as usize).saturating_sub(2);
            let mut run = GlyphRun {
                face,
                size: glyph.size,
                origin: (left, baseline + glyph.dy),
                scale_x: glyph.scale_x,
                pdf_character_spacing: None,
                italic: glyph.italic,
                bold_stroke: glyph.bold_stroke,
                color,
                glyphs: Vec::with_capacity(count),
                text: String::with_capacity(count * LEADER_DOT.len_utf8()),
                ranges: Vec::with_capacity(count),
            };
            for index in 1..=count {
                let start = run.text.len();
                run.text.push(LEADER_DOT);
                run.ranges.push(start..run.text.len());
                run.glyphs.push((glyph.glyph, step * index as f32));
            }
            if count > 0 {
                self.add(Item::Glyphs(Box::new(run)));
            }
            return;
        }
        match glyph.leader {
            "DOT" | "CIRCLE" => {
                let step = glyph.size * 0.27 * glyph.scale_x.max(0.2);
                let diameter = if glyph.leader == "CIRCLE" {
                    thickness * 2.0
                } else {
                    thickness * 1.6
                };
                let count = ((width / step).floor() as usize).min(4096);
                let mut path = Vec::new();
                for index in 0..count {
                    let cx = left + step * (index as f32 + 0.5);
                    path.extend(ellipse(scene::Rect::new(
                        cx - diameter / 2.0,
                        y - diameter / 2.0,
                        diameter,
                        diameter,
                    )));
                }
                if !path.is_empty() {
                    self.add(Item::Fill {
                        path,
                        color,
                        alpha: 1.0,
                    });
                }
            }
            kind => {
                let border = hwp_model::Border {
                    border_type: kind.to_string(),
                    width: f64::from(thickness) * 25.4 / 72.0,
                    color,
                };
                self.border_line(&border, (left, y), (left + width, y));
            }
        }
    }

    pub(crate) fn paragraph_head(
        &mut self,
        para: &'a Paragraph,
        pp: &'a ParaPr,
        first_char_pr: i32,
    ) -> Option<Head<'a>> {
        let text = para.head_text.as_deref()?;
        if text.is_empty() || text == "\0" {
            return None;
        }
        let (char_pr, head) = match pp.heading_type.as_str() {
            "BULLET" => {
                let bullet = self.bullets.get(&pp.heading_id_ref)?;
                (bullet.char_pr_id, &bullet.para)
            }
            "NUMBER" | "OUTLINE" => {
                let outline_numbering_id = self
                    .page
                    .and_then(|page| self.pages.get(page))
                    .and_then(|page| self.doc.sections.get(page.section))
                    .and_then(|section| section.outline_numbering_id);
                let numbering = self
                    .numberings
                    .get(&pp.numbering_id(outline_numbering_id))?;
                let level = pp.heading_level.saturating_add(1).max(1);
                let head = numbering
                    .heads
                    .iter()
                    .find(|head| head.level == level)
                    .or(numbering.heads.first())?;
                (head.char_pr_id, &head.para)
            }
            _ => return None,
        };
        let char_pr = char_pr
            .filter(|id| self.char_prs.contains_key(id))
            .unwrap_or(first_char_pr);
        let size = pt(self.char_pr(char_pr).height);
        let atoms: Vec<Atom<'a>> = text.chars().map(|ch| Atom::plain(ch, char_pr)).collect();
        let line = self.shape(&atoms, None, Advances::Exact);
        let distance = if head.text_offset_percent {
            head.text_offset as f32 / 100.0 * size
        } else {
            pt(head.text_offset)
        };
        let text_width =
            if pp.heading_type == "BULLET" && text.chars().all(|ch| Lang::of(ch) == Lang::Latin) {
                text.chars().count() as f32 * size / 2.0
            } else {
                line.full_width
            };
        let width = (text_width + pt(head.width_adjust) + distance).max(0.0);
        Some(Head {
            line,
            width,
            auto_indent: head.auto_indent,
        })
    }

    pub(crate) fn flow_segs(
        &mut self,
        para: &'a Paragraph,
        width: f64,
        start: f64,
    ) -> Vec<LineSeg> {
        let atoms = self.atoms(para);
        self.flow_atoms(para, &atoms, width, start, 0)
    }

    pub(crate) fn flow_atoms(
        &mut self,
        para: &'a Paragraph,
        atoms: &[Atom<'a>],
        width: f64,
        start: f64,
        from: usize,
    ) -> Vec<LineSeg> {
        let pp = self.para_pr(para.para_pr_id);
        let tab_pr = self.tab_prs.get(&pp.tab_pr_id_ref).copied();
        let first_char_pr = atoms
            .iter()
            .find(|atom| !atom.filler)
            .map(|atom| atom.char_pr)
            .or_else(|| para.runs.first().map(|run| run.char_pr_id))
            .unwrap_or(0);
        let head = if pp.heading_type == "NONE" {
            None
        } else {
            self.paragraph_head(para, pp, first_char_pr)
        };
        let head_width = head
            .as_ref()
            .map_or(0.0, |head| f64::from(head.width) * 100.0);
        let auto_indent = head.as_ref().is_some_and(|head| head.auto_indent);
        let split_words = pp.break_non_latin_word == "KEEP_WORD";
        let bands: Vec<(f64, f64)> = atoms[from..]
            .iter()
            .filter_map(|atom| atom.object.filter(|_| !atom.filler))
            .filter(|item| !matches!(item, RunItem::Table(_)))
            .filter_map(|item| {
                let pos = object_pos(item);
                if pos.treat_as_char
                    || pos.vert_rel_to != "PARA"
                    || pos.text_wrap != "TOP_AND_BOTTOM"
                {
                    return None;
                }
                let (_, height) = self.object_size(item);
                let margins = super::object_margins(item);
                let top = start - pp.prev + pos.vert_offset;
                Some((
                    top,
                    top + f64::from(height) * 100.0 + margins.top + margins.bottom,
                ))
            })
            .collect();
        let squares: Vec<(f64, f64, f64, f64)> = atoms[from..]
            .iter()
            .filter_map(|atom| atom.object.filter(|_| !atom.filler))
            .filter(|item| !matches!(item, RunItem::Table(_)))
            .filter_map(|item| {
                let pos = object_pos(item);
                if pos.treat_as_char || pos.vert_rel_to != "PARA" || pos.text_wrap != "SQUARE" {
                    return None;
                }
                let (w, h) = self.object_size(item);
                let margins = super::object_margins(item);
                let ow = f64::from(w) * 100.0 + margins.left + margins.right;
                let oh = f64::from(h) * 100.0 + margins.top + margins.bottom;
                let f_left = match pos.horz_align.as_str() {
                    "CENTER" => (width - ow) / 2.0 + pos.horz_offset,
                    "RIGHT" => width - ow - pos.horz_offset,
                    _ => pos.horz_offset,
                };
                let f_right = f_left + ow;
                let f_top = start - pp.prev + pos.vert_offset;
                let f_bottom = f_top + oh;
                (ow > 0.0 && ow < width * 0.75).then_some((f_left, f_top, f_right, f_bottom))
            })
            .collect();
        let ink_end = atoms
            .iter()
            .rposition(|atom| !atom.filler && !atom.ch.is_whitespace())
            .map_or(0, |index| index + 1);
        let mut segs = Vec::new();
        let mut start_index = from;
        let mut vert = start;
        loop {
            let first = from == 0 && segs.is_empty();
            let mut left = pp.margin_left;
            let mut right_edge = (width - pp.margin_right).max(left + 100.0);
            let est_h = self.char_pr(first_char_pr).height.max(800.0);
            for &(f_left, f_top, f_right, f_bottom) in &squares {
                if vert < f_bottom && vert + est_h > f_top {
                    let room_left = (f_left - left).max(0.0);
                    let room_right = (right_edge - f_right).max(0.0);
                    if room_right >= room_left {
                        left = left.max(f_right);
                    } else {
                        right_edge = right_edge.min(f_left);
                    }
                }
            }
            let horzsize = (right_edge - left).max(100.0);
            let usable = horzsize
                - indent(pp, first)
                - if first || auto_indent {
                    head_width
                } else {
                    0.0
                };
            let end = if pp.line_wrap == "SQUEEZE" || self.cell_squeeze {
                atoms[start_index..]
                    .iter()
                    .position(|atom| !atom.filler && atom.ch == '\n')
                    .map_or(atoms.len(), |offset| start_index + offset + 1)
            } else {
                self.line_end(
                    atoms,
                    start_index,
                    ink_end,
                    usable / 100.0,
                    tab_pr,
                    split_words,
                )
            };
            let line = &atoms[start_index..end];
            let (textheight, object_height) = self.line_heights(line, first_char_pr);
            let vertsize = textheight.max(object_height);
            let spacing = match pp.line_spacing_type.as_str() {
                "FIXED" => (pp.line_spacing - vertsize).max(0.0),
                "BETWEEN_LINES" => pp.line_spacing,
                "AT_LEAST" => (pp.line_spacing - vertsize).max(0.0),
                _ => textheight * (pp.line_spacing - 100.0) / 100.0,
            };
            while let Some(&(_, bottom)) = bands
                .iter()
                .find(|(top, bottom)| vert < *bottom && vert + vertsize > *top)
            {
                vert = bottom;
            }
            segs.push(LineSeg {
                textpos: start_index as i32,
                vertpos: vert,
                vertsize,
                textheight,
                baseline: vertsize * 0.85,
                spacing,
                horzpos: left,
                horzsize,
                flags: 0,
            });
            vert += vertsize + spacing;
            if end >= atoms.len() {
                break;
            }
            start_index = end;
        }
        segs
    }

    fn line_heights(&mut self, atoms: &[Atom<'a>], fallback: i32) -> (f64, f64) {
        let mut text = 0.0f64;
        let mut object = 0.0f64;
        for atom in atoms {
            if let Some(item) = atom.object {
                if !atom.filler && object_pos(item).treat_as_char {
                    let (_, height) = self.object_size(item);
                    let margins = super::object_margins(item);
                    object = object.max(f64::from(height) * 100.0 + margins.top + margins.bottom);
                    let cp = self.char_pr(atom.char_pr);
                    text = text.max(cp.height);
                }
                continue;
            }
            if atom.filler {
                continue;
            }
            let cp = self.char_pr(atom.char_pr);
            let relative = cp.rel_sz.get(lang_of(atom.ch)).copied().unwrap_or(100.0);
            text = text.max(cp.height * relative / 100.0);
        }
        if text <= 0.0 {
            text = self.char_pr(fallback).height;
        }
        (text, object)
    }

    fn line_end(
        &mut self,
        atoms: &[Atom<'a>],
        start: usize,
        ink_end: usize,
        limit: f64,
        tab_pr: Option<&'a TabPr>,
        split_words: bool,
    ) -> usize {
        let mut end = start;
        let mut last_break: Option<usize> = None;
        let mut line = RunningLine::new(self.tab_stops(tab_pr));
        let mut has_content = false;
        let mut previous = None;
        while end < atoms.len() {
            let atom = &atoms[end];
            if !atom.filler && atom.ch == '\n' {
                return end + 1;
            }
            let next = end
                + 1
                + atoms[end + 1..]
                    .iter()
                    .take_while(|atom| atom.filler && atom.object.is_none())
                    .count();
            let prev_full = line.full_width();
            for added in &atoms[end..next] {
                if let Some(glyph) = self.glyph(added, Advances::Exact) {
                    line.push(&glyph);
                }
            }
            let next_real = atoms[next..].iter().find(|a| !a.filler);
            let mid_word =
                !atom.ch.is_whitespace() && next_real.is_some_and(|a| !a.ch.is_whitespace());
            let room = if mid_word { MID_WORD_ROOM } else { -0.01 };
            let (width, spacing) = line.ink();
            if f64::from(width - spacing.max(0.0)) > limit - room && has_content {
                if let Some(at) = last_break {
                    return at;
                }
                return end;
            }
            if !atom.filler
                && ((atom.ch == ' '
                    && f64::from(prev_full) > limit + 0.01
                    && previous == Some(' ')
                    && next < ink_end)
                    || (atom.ch == '\t'
                        && f64::from(line.full_width()) > limit + 0.01
                        && previous == Some('\t')))
            {
                return end;
            }
            let space = matches!(atom.ch, ' ' | '\t' | FIXED_SPACE);
            let inside_word = split_words
                && wide(atom.ch)
                && next_real.is_some_and(|after| {
                    !after.ch.is_whitespace()
                        && after.ch != FIXED_SPACE
                        && after.ch != NO_BREAK_SPACE
                        && !no_line_start(after.ch)
                });
            if !atom.filler && (space || inside_word) {
                last_break = Some(next);
            }
            if !atom.filler {
                has_content = true;
                previous = Some(atom.ch);
            }
            end = next;
        }
        atoms.len()
    }
}

const MID_WORD_ROOM: f64 = 0.75;

pub(crate) fn indent(pp: &ParaPr, first: bool) -> f64 {
    if first {
        pp.indent.max(0.0)
    } else {
        (-pp.indent).max(0.0)
    }
}

pub(crate) fn align(
    line: &mut Line,
    pp: &ParaPr,
    cell_squeeze: bool,
    x0: f32,
    avail: f32,
    last: bool,
) -> f32 {
    if line.width > avail + 0.5 && line.width > 0.0 {
        squeeze(line, avail, pp.line_wrap == "SQUEEZE" || cell_squeeze, last);
    }
    let extra = avail - line.width;
    let mut x = x0;
    if extra > 0.0 && line.width > 0.0 {
        match pp.align.as_str() {
            "JUSTIFY" if !last => spread(line, extra, true),
            "DISTRIBUTE" => spread(line, extra, false),
            "DISTRIBUTE_SPACE" => spread(line, extra, true),
            "CENTER" => x += (extra + line.last_spacing) / 2.0,
            "RIGHT" => x += extra + line.last_spacing,
            _ => {}
        }
    }
    x
}

const MIN_SUBSTITUTE_SCALE: f32 = 0.4;

fn squeeze(line: &mut Line, avail: f32, leading_spaces: bool, last_line: bool) {
    let Some(last) = line
        .glyphs
        .iter()
        .rposition(|glyph| !matches!(glyph.kind, Kind::Space | Kind::Tab))
    else {
        return;
    };
    let mut over = line.width - avail;
    let substituted: f32 = line.glyphs[..=last]
        .iter()
        .filter(|glyph| glyph.substituted && squeezable(glyph.kind))
        .map(|glyph| glyph.advance)
        .sum();
    if substituted > 0.0 {
        let factor = (1.0 - over / substituted).max(MIN_SUBSTITUTE_SCALE);
        for glyph in &mut line.glyphs[..=last] {
            if glyph.substituted && squeezable(glyph.kind) {
                glyph.advance *= factor;
                glyph.spacing *= factor;
                glyph.scale_x *= factor;
            }
        }
        over -= substituted * (1.0 - factor);
        if over <= 0.0 {
            line.measure();
            return;
        }
    }
    let space_sum = |first: usize| -> f32 {
        line.glyphs[first..last]
            .iter()
            .filter(|glyph| glyph.kind == Kind::Space)
            .map(|glyph| glyph.advance)
            .sum()
    };
    let mut first = if leading_spaces {
        0
    } else {
        line.glyphs
            .iter()
            .position(|glyph| glyph.kind != Kind::Space)
            .unwrap_or(0)
    };
    if last_line && over > space_sum(first) * 0.2 {
        first = 0;
    }
    let spaces = space_sum(first);
    if spaces > 0.0 {
        let cut = over.min(spaces * 0.2);
        let factor = 1.0 - cut / spaces;
        for glyph in &mut line.glyphs[first..last] {
            if glyph.kind == Kind::Space {
                glyph.advance *= factor;
            }
        }
        over -= cut;
    }
    let letters = line.glyphs[..=last]
        .iter()
        .filter(|glyph| squeezable(glyph.kind))
        .count();
    if over > 0.0 && letters > 0 {
        let cut = over / letters.saturating_sub(1).max(1) as f32;
        for glyph in &mut line.glyphs[..=last] {
            if squeezable(glyph.kind) {
                let cut = cut.min(glyph.advance);
                glyph.advance -= cut;
                glyph.spacing -= cut;
            }
        }
    }
    line.measure();
}

fn squeezable(kind: Kind) -> bool {
    !matches!(
        kind,
        Kind::Space | Kind::Tab | Kind::FixedTab | Kind::Object
    )
}

fn spread(line: &mut Line, extra: f32, spaces_first: bool) {
    let Some(end) = line
        .glyphs
        .iter()
        .rposition(|glyph| !matches!(glyph.kind, Kind::Space | Kind::Tab))
    else {
        return;
    };
    let begin = line
        .glyphs
        .iter()
        .position(|glyph| glyph.kind != Kind::Space)
        .unwrap_or(0);
    let range = &mut line.glyphs[begin..end];
    let stretches = |glyph: &Glyph| glyph.kind == Kind::Space && glyph.ch != FIXED_SPACE;
    let spaces = range.iter().filter(|glyph| stretches(glyph)).count();
    let only_spaces = spaces_first && spaces > 0;
    let targets = if only_spaces { spaces } else { range.len() };
    if targets == 0 {
        return;
    }
    let each = extra / targets as f32;
    for glyph in range {
        if !only_spaces || stretches(glyph) {
            glyph.advance += each;
        }
    }
    line.measure();
}

impl Glyph<'_> {
    fn color(&self) -> u32 {
        self.track.map_or(self.char_pr.text_color, |_| TRACK_COLOR)
    }
}

fn continues(run: &GlyphRun, glyph: &Glyph, face: FaceId, baseline: f32) -> bool {
    run.face == face
        && run.size == glyph.size
        && run.pdf_character_spacing.is_some() == glyph.pdf_character_spacing.is_some()
        && run.scale_x == glyph.scale_x
        && run.italic == glyph.italic
        && run.bold_stroke == glyph.bold_stroke
        && run.color == glyph.color()
        && run.origin.1 == baseline + glyph.dy
}

fn run_size(run: &GlyphRun, glyphs: &[Glyph], baseline: f32) -> (usize, usize) {
    let (mut count, mut bytes) = (0, 0);
    for glyph in glyphs {
        if glyph.kind != Kind::Text || glyph.glyph == 0 {
            if run.pdf_character_spacing.is_some() {
                break;
            }
            continue;
        }
        let Some(face) = glyph.face else {
            continue;
        };
        if !continues(run, glyph, face, baseline) {
            break;
        }
        count += 1;
        bytes += glyph.ch.len_utf8();
    }
    (count, bytes)
}

fn groups<'g, 'a, K: PartialEq + Copy>(
    glyphs: &'g [Glyph<'a>],
    key: impl Fn(&Glyph<'a>) -> Option<K>,
) -> Vec<(K, &'g [Glyph<'a>])> {
    let mut out = Vec::new();
    let mut start = 0;
    while start < glyphs.len() {
        let Some(value) = key(&glyphs[start]) else {
            start += 1;
            continue;
        };
        let mut end = start + 1;
        while end < glyphs.len() && key(&glyphs[end]) == Some(value) {
            end += 1;
        }
        out.push((value, &glyphs[start..end]));
        start = end;
    }
    out
}

fn extent(glyphs: &[Glyph]) -> (f32, f32, f32, f32) {
    let ascent = glyphs.iter().map(|glyph| glyph.ascent).fold(0.0, f32::max);
    let descent = glyphs.iter().map(|glyph| glyph.descent).fold(0.0, f32::max);
    let left = glyphs.first().map_or(0.0, |glyph| glyph.x);
    let right = glyphs.last().map_or(0.0, |glyph| glyph.x + glyph.advance);
    (ascent, descent, left, right)
}

pub(crate) fn ellipse(rect: scene::Rect) -> Vec<PathOp> {
    const K: f32 = 0.552_284_8;
    let (cx, cy) = (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
    let (rx, ry) = (rect.width / 2.0, rect.height / 2.0);
    vec![
        PathOp::Move(cx + rx, cy),
        PathOp::Cubic(cx + rx, cy + ry * K, cx + rx * K, cy + ry, cx, cy + ry),
        PathOp::Cubic(cx - rx * K, cy + ry, cx - rx, cy + ry * K, cx - rx, cy),
        PathOp::Cubic(cx - rx, cy - ry * K, cx - rx * K, cy - ry, cx, cy - ry),
        PathOp::Cubic(cx + rx * K, cy - ry, cx + rx, cy - ry * K, cx + rx, cy),
        PathOp::Close,
    ]
}

pub(crate) fn note_number_text(note: &Note) -> String {
    let format = u8::try_from(note.format)
        .ok()
        .and_then(hwp_model::num::format_name)
        .filter(|name| !matches!(*name, "SYMBOL" | "USER_CHAR"))
        .unwrap_or("DIGIT");
    format!(
        "{}{}{}",
        note.prefix,
        hwp_model::num::format_number(i64::from(note.number), format),
        note.suffix
    )
}

fn compose_frame(shape: &str) -> Option<char> {
    Some(match shape {
        "SHAPE_CIRCLE" => '\u{25CB}',
        "SHAPE_REVERSAL_CIRCLE" => '\u{25CF}',
        "SHAPE_RECTANGLE" => '\u{25A1}',
        "SHAPE_REVERSAL_RECTANGLE" => '\u{25A0}',
        "SHAPE_TRIANGLE" => '\u{25B3}',
        "SHAPE_REVERSAL_TRIANGLE" => '\u{25B2}',
        "SHAPE_LIGHT" => '\u{263C}',
        "SHAPE_RHOMBUS" => '\u{25C7}',
        "SHAPE_REVERSAL_RHOMBUS" => '\u{25C6}',
        "SHAPE_ROUNDED_RECT" => '\u{25A2}',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        Advances, Atom, MID_WORD_ROOM, Renderer, hancom_advance, no_line_start, note_number_text,
        wide,
    };
    use crate::fonts::FontBook;
    use hwp_model::{
        CharPr, Document, FIXED_SPACE, NO_BREAK_SPACE, Note, Paragraph, Picture, Pos, Run, RunItem,
        TabPr, TabStop,
    };

    impl<'a> Renderer<'a> {
        fn line_end_reshaping(
            &mut self,
            atoms: &[Atom<'a>],
            start: usize,
            limit: f64,
            tab_pr: Option<&'a TabPr>,
            split_words: bool,
        ) -> usize {
            let mut end = start;
            let mut last_break: Option<usize> = None;
            let mut prev_full = 0.0f32;
            while end < atoms.len() {
                let atom = &atoms[end];
                if !atom.filler && atom.ch == '\n' {
                    return end + 1;
                }
                let next = end
                    + 1
                    + atoms[end + 1..]
                        .iter()
                        .take_while(|atom| atom.filler && atom.object.is_none())
                        .count();
                let line = self.shape(&atoms[start..next], tab_pr, Advances::Exact);
                let mid_word = !atom.ch.is_whitespace()
                    && atoms[next..]
                        .iter()
                        .find(|a| !a.filler)
                        .is_some_and(|a| !a.ch.is_whitespace());
                let room = if mid_word { MID_WORD_ROOM } else { -0.01 };
                if f64::from(line.width - line.last_spacing.max(0.0)) > limit - room
                    && atoms[start..end].iter().any(|atom| !atom.filler)
                {
                    return last_break.unwrap_or(end);
                }
                let prev_ch = atoms[start..end]
                    .iter()
                    .rev()
                    .find(|a| !a.filler)
                    .map(|a| a.ch);
                if !atom.filler
                    && ((atom.ch == ' '
                        && f64::from(prev_full) > limit + 0.01
                        && prev_ch == Some(' ')
                        && atoms[next..]
                            .iter()
                            .any(|a| !a.filler && !a.ch.is_whitespace()))
                        || (atom.ch == '\t'
                            && f64::from(line.full_width) > limit + 0.01
                            && prev_ch == Some('\t')))
                {
                    return end;
                }
                prev_full = line.full_width;
                let space = matches!(atom.ch, ' ' | '\t' | FIXED_SPACE);
                let next_real = atoms[next..].iter().find(|a| !a.filler);
                let inside_word = split_words
                    && wide(atom.ch)
                    && next_real.is_some_and(|after| {
                        !after.ch.is_whitespace()
                            && after.ch != FIXED_SPACE
                            && after.ch != NO_BREAK_SPACE
                            && !no_line_start(after.ch)
                    });
                if !atom.filler && (space || inside_word) {
                    last_break = Some(next);
                }
                end = next;
            }
            atoms.len()
        }
    }

    fn fonts() -> FontBook {
        FontBook::scan(&["../assets/fonts".into()])
    }

    fn mixed_char_prs() -> Vec<CharPr> {
        let spread = |value: f64| {
            ["hangul", "latin", "symbol", "other"]
                .into_iter()
                .map(|lang| (lang.to_string(), value))
                .collect()
        };
        vec![
            CharPr::default(),
            CharPr {
                id: 1,
                height: 1800.0,
                ratio: spread(70.0),
                spacing: spread(-40.0),
                bold: true,
                ..CharPr::default()
            },
            CharPr {
                id: 2,
                height: 700.0,
                spacing: spread(-180.0),
                use_font_space: true,
                ..CharPr::default()
            },
        ]
    }

    fn tab_pr() -> TabPr {
        TabPr {
            stops: [
                (4000.0, "LEFT"),
                (9000.0, "RIGHT"),
                (15000.0, "CENTER"),
                (22000.0, "DECIMAL"),
                (30000.0, "RIGHT"),
            ]
            .map(|(position, kind)| TabStop {
                position,
                kind: kind.into(),
                ..TabStop::default()
            })
            .to_vec(),
            ..TabPr::default()
        }
    }

    fn mixed_paragraph(mut seed: u64) -> Paragraph {
        let picture = |treat_as_char| {
            RunItem::Picture(Box::new(Picture {
                width: 3000.0,
                height: 1000.0,
                pos: Pos {
                    treat_as_char,
                    ..Pos::default()
                },
                ..Picture::default()
            }))
        };
        let text = |value: &str| RunItem::Text(value.into());
        let pieces = [
            text("a"),
            text("word"),
            text("unbreakableunbreakableunbreakable"),
            text(" "),
            text("      "),
            text("\u{D55C}\u{AE00}\u{BB38}\u{C7A5}"),
            text("."),
            text("12.5"),
            text("\u{2005}\u{2007}\u{3000}\u{200B}"),
            RunItem::Tab,
            RunItem::SizedTab(2500.0),
            RunItem::LineBreak,
            RunItem::NewNum(3),
            picture(true),
            picture(false),
        ];
        let runs = (0..40)
            .map(|_| {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                Run {
                    char_pr_id: (seed >> 40) as i32 % 3,
                    items: vec![pieces[(seed >> 16) as usize % pieces.len()].clone()],
                    ..Run::default()
                }
            })
            .collect();
        Paragraph {
            runs,
            ..Paragraph::default()
        }
    }

    #[test]
    fn running_line_end_breaks_where_reshaping_does() {
        let doc = Document {
            char_prs: mixed_char_prs(),
            wchar_positions: true,
            ..Document::default()
        };
        let tab_pr = tab_pr();
        let far_right = TabPr {
            stops: vec![TabStop {
                position: 300_000.0,
                kind: "RIGHT".into(),
                ..TabStop::default()
            }],
            ..TabPr::default()
        };
        let long_segment = Paragraph {
            runs: vec![Run {
                items: vec![RunItem::Tab, RunItem::Text("ab ".repeat(150))],
                ..Run::default()
            }],
            ..Paragraph::default()
        };
        let paragraphs: Vec<Paragraph> =
            (0..16).map(mixed_paragraph).chain([long_segment]).collect();
        let mut fonts = fonts();
        let mut renderer = Renderer::new(&doc, &mut fonts);
        for (seed, para) in paragraphs.iter().enumerate() {
            let atoms = renderer.atoms(para);
            let ink_end = atoms
                .iter()
                .rposition(|atom| !atom.filler && !atom.ch.is_whitespace())
                .map_or(0, |index| index + 1);
            for limit in [1.0, 90.01, 150.0, 425.2, 3000.5] {
                for split_words in [false, true] {
                    for tabs in [None, Some(&tab_pr), Some(&far_right)] {
                        let mut start = 0;
                        while start < atoms.len() {
                            let expected = renderer.line_end_reshaping(
                                &atoms,
                                start,
                                limit,
                                tabs,
                                split_words,
                            );
                            let actual =
                                renderer.line_end(&atoms, start, ink_end, limit, tabs, split_words);
                            assert_eq!(actual, expected, "seed {seed} start {start} {limit}");
                            start = expected.max(start + 1);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_million_spaces_are_shaped_once() {
        let doc = Document::default();
        let para = Paragraph {
            runs: vec![Run {
                items: vec![RunItem::Text(" ".repeat(1_000_000))],
                ..Run::default()
            }],
            ..Paragraph::default()
        };
        let mut fonts = fonts();
        let mut renderer = Renderer::new(&doc, &mut fonts);
        assert_eq!(renderer.flow_segs(&para, 42_520.0, 0.0).len(), 1);
        assert_eq!(renderer.shaped_atoms, 1_000_000);
    }

    #[test]
    fn note_number_uses_the_shared_number_formats() {
        let number = |format, number| {
            note_number_text(&Note {
                format,
                number,
                suffix: ")".into(),
                ..Note::default()
            })
        };
        assert_eq!(number(13, 3), "\u{4E09})");
        assert_eq!(number(1, 21), "\u{3251})");
        for undrawable in [-1, 0x80, 0x81, 999] {
            assert_eq!(number(undrawable, 4), "4)", "{undrawable}");
        }
    }

    #[test]
    fn hangul_advance_matches_hancom_at_each_size() {
        for (size, expected) in [
            (9.0, 8.72),
            (10.0, 9.72),
            (10.3, 9.96),
            (10.5, 10.16),
            (11.0, 10.68),
            (12.0, 11.64),
            (13.0, 12.60),
            (14.0, 13.60),
            (15.0, 14.56),
        ] {
            let advance = hancom_advance(0.97, size);
            assert!(
                (advance - expected).abs() < 0.001,
                "{size}pt: {advance} vs {expected}"
            );
        }
    }

    #[test]
    fn line_text_omits_invisible_control_placeholders() {
        let mut doc = Document::default();
        let mut section = hwp_model::Section::default();
        let mut shape = hwp_model::Shape::default();
        shape.pos.treat_as_char = false;
        let para = Paragraph {
            runs: vec![Run {
                items: vec![
                    RunItem::Shape(Box::new(shape)),
                    RunItem::Text("\u{FFF9}hello\u{200B} world".into()),
                ],
                ..Run::default()
            }],
            ..Paragraph::default()
        };
        section.paragraphs.push(para);
        doc.sections.push(section);
        let mut fonts = FontBook::default();
        let text = crate::render_with_text(&doc, &mut fonts).text;
        let joined: String = text.into_iter().flatten().collect();
        assert_eq!(joined, "hello world");
    }
}

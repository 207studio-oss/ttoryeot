#![forbid(unsafe_code)]

mod omml;
mod theme;
mod xml;

use cfb::CompoundFile;
use hwp_hwpx::zip::MiniZip;
use hwp_model::info::{DocumentInfo, Metadata, non_empty};
use hwp_model::model::{
    Blob, BlobKind, Border, BorderFill, Cell, CharPr, ColumnDef, Document, Equation, FontFace,
    Margins, Note, Page, PageBorderFill, ParaPr, Paragraph, Picture, Pos, Run, RunItem, Section,
    Shape, Style, TabPr, TabStop, Table,
};
use hwp_model::report::{Fatal, Warning};
use hwp_model::{ParseOptions, Parsed};
use std::collections::BTreeMap;
use std::io::Cursor;
use std::sync::Arc;
use theme::{Theme, parse_hex6};
use xml::{Node, parse_xml};

const TWIP_TO_HWPUNIT: f64 = 5.0;
const EMU_TO_HWPUNIT: f64 = 1.0 / 127.0;
const MAX_BIN_TOTAL: usize = 64 * 1024 * 1024;
const LANGS: [&str; 7] = [
    "hangul", "latin", "hanja", "japanese", "other", "symbol", "user",
];

pub fn is_docx_zip(bytes: &[u8]) -> bool {
    MiniZip::new(bytes).is_some_and(|zip| {
        zip.entries().iter().any(|entry| {
            entry.name.eq_ignore_ascii_case("word/document.xml")
                || entry.name.eq_ignore_ascii_case("word/document2.xml")
        })
    })
}

pub fn is_encrypted_ooxml_cfb(bytes: &[u8]) -> bool {
    let Ok(file) = CompoundFile::open(Cursor::new(bytes)) else {
        return false;
    };
    file.exists("/EncryptionInfo") && file.exists("/EncryptedPackage")
}

pub fn parse_encrypted(bytes: &[u8], _options: &ParseOptions) -> Result<Parsed, Fatal> {
    if is_encrypted_ooxml_cfb(bytes) {
        return Err(Fatal::PasswordProtected);
    }
    Err(Fatal::NotHwp)
}

#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
struct ResolvedChar {
    font_east: Option<String>,
    font_latin: Option<String>,
    half_pt: Option<i32>,
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    strike: Option<bool>,
    caps: Option<bool>,
    ratio: Option<i32>,
    spacing: Option<i32>,
    color: Option<u32>,
    shade: Option<u32>,
    sup: Option<bool>,
    sub: Option<bool>,
}

impl ResolvedChar {
    fn merge(&mut self, over: &ResolvedChar) {
        if over.font_east.is_some() {
            self.font_east = over.font_east.clone();
        }
        if over.font_latin.is_some() {
            self.font_latin = over.font_latin.clone();
        }
        if over.half_pt.is_some() {
            self.half_pt = over.half_pt;
        }
        if over.bold.is_some() {
            self.bold = over.bold;
        }
        if over.italic.is_some() {
            self.italic = over.italic;
        }
        if over.underline.is_some() {
            self.underline = over.underline;
        }
        if over.strike.is_some() {
            self.strike = over.strike;
        }
        if over.caps.is_some() {
            self.caps = over.caps;
        }
        if over.ratio.is_some() {
            self.ratio = over.ratio;
        }
        if over.spacing.is_some() {
            self.spacing = over.spacing;
        }
        if over.color.is_some() {
            self.color = over.color;
        }
        if over.shade.is_some() {
            self.shade = over.shade;
        }
        if over.sup.is_some() {
            self.sup = over.sup;
        }
        if over.sub.is_some() {
            self.sub = over.sub;
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
struct TabSpec {
    pos_twips: i32,
    kind: String,
    leader: String,
}

#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
struct ResolvedPara {
    align: Option<String>,
    left: Option<i32>,
    right: Option<i32>,
    indent: Option<i32>,
    before: Option<i32>,
    after: Option<i32>,
    line: Option<i32>,
    line_rule: Option<String>,
    page_break_before: Option<bool>,
    keep_next: Option<bool>,
    keep_lines: Option<bool>,
    outline_lvl: Option<i32>,
    contextual_spacing: Option<bool>,
    snap_to_grid: Option<bool>,
    num_id: Option<i32>,
    ilvl: Option<i32>,
    shade: Option<u32>,
    borders: Option<BorderSpec>,
    tabs: Vec<TabSpec>,
}

impl ResolvedPara {
    fn merge(&mut self, over: &ResolvedPara) {
        if over.align.is_some() {
            self.align = over.align.clone();
        }
        if over.left.is_some() {
            self.left = over.left;
        }
        if over.right.is_some() {
            self.right = over.right;
        }
        if over.indent.is_some() {
            self.indent = over.indent;
        }
        if over.before.is_some() {
            self.before = over.before;
        }
        if over.after.is_some() {
            self.after = over.after;
        }
        if over.line.is_some() {
            self.line = over.line;
        }
        if over.line_rule.is_some() {
            self.line_rule = over.line_rule.clone();
        }
        if over.page_break_before.is_some() {
            self.page_break_before = over.page_break_before;
        }
        if over.keep_next.is_some() {
            self.keep_next = over.keep_next;
        }
        if over.keep_lines.is_some() {
            self.keep_lines = over.keep_lines;
        }
        if over.outline_lvl.is_some() {
            self.outline_lvl = over.outline_lvl;
        }
        if over.contextual_spacing.is_some() {
            self.contextual_spacing = over.contextual_spacing;
        }
        if over.snap_to_grid.is_some() {
            self.snap_to_grid = over.snap_to_grid;
        }
        if over.num_id.is_some() {
            self.num_id = over.num_id;
        }
        if over.ilvl.is_some() {
            self.ilvl = over.ilvl;
        }
        if over.shade.is_some() {
            self.shade = over.shade;
        }
        if over.borders.is_some() {
            self.borders = over.borders.clone();
        }
        if !over.tabs.is_empty() {
            self.tabs = over.tabs.clone();
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
struct BorderEdge {
    kind: String,
    width_eighths: u32,
    color: u32,
    space_pt: u32,
}

#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
struct BorderSpec {
    left: BorderEdge,
    right: BorderEdge,
    top: BorderEdge,
    bottom: BorderEdge,
    inside_h: Option<BorderEdge>,
    inside_v: Option<BorderEdge>,
}

#[derive(Clone, Default)]
struct TableCondStyle {
    para: ResolvedPara,
    ch: ResolvedChar,
    borders: Option<BorderSpec>,
    shade: Option<u32>,
}

#[derive(Clone, Default)]
struct StyleDef {
    based_on: Option<String>,
    para: ResolvedPara,
    ch: ResolvedChar,
    tbl_borders: Option<BorderSpec>,
    tbl_margins: Option<Margins>,
    tbl_shade: Option<u32>,
    tbl_cond: BTreeMap<String, TableCondStyle>,
}

#[derive(Clone, Default)]
struct NumLevel {
    start: i32,
    fmt: String,
    lvl_text: String,
    para: ResolvedPara,
    ch: ResolvedChar,
}

struct Context<'a> {
    zip: &'a MiniZip<'a>,
    document: Document,
    warnings: Vec<Warning>,
    theme: Theme,
    default_char: ResolvedChar,
    default_para: ResolvedPara,
    default_para_style_id: Option<String>,
    default_table_style_id: Option<String>,
    styles: BTreeMap<String, StyleDef>,
    style_ids: BTreeMap<String, i32>,
    abstract_nums: BTreeMap<i32, BTreeMap<i32, NumLevel>>,
    num_to_abstract: BTreeMap<i32, i32>,
    num_counters: BTreeMap<(i32, i32), i32>,
    font_map: BTreeMap<String, i32>,
    char_map: BTreeMap<ResolvedChar, i32>,
    para_map: BTreeMap<(ResolvedPara, i32, i32, i32), i32>,
    contextual_prs: std::collections::BTreeSet<i32>,
    tab_map: BTreeMap<Vec<TabSpec>, i32>,
    border_map: BTreeMap<(BorderEdge, BorderEdge, BorderEdge, BorderEdge, Option<u32>), i32>,
    media_map: BTreeMap<String, String>,
    bin_budget: usize,
    footnotes: BTreeMap<i32, Vec<Paragraph>>,
    endnotes: BTreeMap<i32, Vec<Paragraph>>,
    note_seq: i32,
    max_depth: usize,
    active_page: Page,
    active_line_pitch: f64,
    active_grid_explicit: bool,
    east_asian_layout: bool,
    adjust_line_height_in_table: bool,
    in_table: bool,
}

impl<'a> Context<'a> {
    fn new(zip: &'a MiniZip<'a>, max_depth: usize) -> Self {
        let mut document = Document::default();
        document.border_fills.push(BorderFill {
            id: 1,
            ..BorderFill::default()
        });
        document.tab_prs.push(TabPr::default());
        let mut ctx = Self {
            zip,
            document,
            warnings: Vec::new(),
            theme: Theme::default(),
            default_char: ResolvedChar {
                font_east: Some("맑은 고딕".to_string()),
                font_latin: Some("Calibri".to_string()),
                half_pt: Some(20),
                ..ResolvedChar::default()
            },
            default_para: ResolvedPara::default(),
            default_para_style_id: None,
            default_table_style_id: None,
            styles: BTreeMap::new(),
            style_ids: BTreeMap::new(),
            abstract_nums: BTreeMap::new(),
            num_to_abstract: BTreeMap::new(),
            num_counters: BTreeMap::new(),
            font_map: BTreeMap::new(),
            char_map: BTreeMap::new(),
            para_map: BTreeMap::new(),
            contextual_prs: std::collections::BTreeSet::new(),
            tab_map: BTreeMap::new(),
            border_map: BTreeMap::new(),
            media_map: BTreeMap::new(),
            bin_budget: MAX_BIN_TOTAL,
            footnotes: BTreeMap::new(),
            endnotes: BTreeMap::new(),
            note_seq: 0,
            max_depth,
            active_page: docx_default_page(),
            active_line_pitch: 0.0,
            active_grid_explicit: false,
            east_asian_layout: false,
            adjust_line_height_in_table: false,
            in_table: false,
        };
        ctx.intern_font("맑은 고딕");
        ctx.intern_font("Calibri");
        ctx.intern_char(&ctx.default_char.clone());
        ctx.intern_para(&ctx.default_para.clone(), 20);
        ctx
    }

    fn load_settings(&mut self) {
        let Some(bytes) = self.read_part("word/settings.xml") else {
            return;
        };
        let Some(root) = parse_xml(&bytes) else {
            return;
        };
        let has_ea_theme = root
            .first("themeFontLang")
            .and_then(|n| n.attr("eastAsia"))
            .is_some_and(|v| !v.is_empty());
        let compat = root.first("compat");
        let has_fe_layout = compat.and_then(|c| c.first("useFELayout")).is_some();
        let has_adj_tbl = compat
            .and_then(|c| c.first("adjustLineHeightInTable"))
            .is_some();
        self.east_asian_layout = has_ea_theme || has_fe_layout || has_adj_tbl;
        self.adjust_line_height_in_table = has_adj_tbl;
    }

    fn load_theme(&mut self, doc_rels: &BTreeMap<String, String>) {
        let theme_path = doc_rels
            .values()
            .find(|p| p.to_ascii_lowercase().contains("theme/theme"))
            .cloned()
            .unwrap_or_else(|| "word/theme/theme1.xml".to_string());
        if let Some(bytes) = self.read_part(&theme_path)
            && let Some(root) = parse_xml(&bytes)
        {
            self.theme = Theme::parse(&root);
            if let Some(lat) = self.theme.minor_latin.clone() {
                self.default_char.font_latin = Some(lat);
            }
            if let Some(ea) = self.theme.minor_ea.clone() {
                self.default_char.font_east = Some(ea);
            }
        }
    }

    fn read_part(&self, path: &str) -> Option<Vec<u8>> {
        let normalized = path.trim_start_matches('/');
        if let Some(data) = self.zip.read(normalized) {
            return Some(data);
        }
        self.zip
            .entries()
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(normalized))
            .and_then(|e| self.zip.read_entry(e).ok())
    }

    fn read_rels(&self, part_path: &str) -> BTreeMap<String, String> {
        let rels_path = rels_path_for(part_path);
        let mut map = BTreeMap::new();
        let Some(bytes) = self.read_part(&rels_path) else {
            return map;
        };
        let Some(root) = parse_xml(&bytes) else {
            return map;
        };
        for rel in root.all("Relationship") {
            let Some(id) = rel.attr("Id") else {
                continue;
            };
            let Some(target) = rel.attr("Target") else {
                continue;
            };
            if rel.attr("TargetMode") == Some("External") {
                continue;
            }
            map.insert(id.to_string(), resolve_rel_target(part_path, target));
        }
        map
    }

    fn intern_font(&mut self, name: &str) -> i32 {
        let key = if name.trim().is_empty() {
            "맑은 고딕"
        } else {
            name.trim()
        };
        if let Some(&id) = self.font_map.get(key) {
            return id;
        }
        let id = self.font_map.len() as i32;
        self.font_map.insert(key.to_string(), id);
        for lang in LANGS {
            let mut face = FontFace::new(key);
            face.id = id;
            self.document
                .font_faces
                .entry(lang.to_string())
                .or_default()
                .push(face);
        }
        id
    }

    fn intern_border_fill(
        &mut self,
        left: BorderEdge,
        right: BorderEdge,
        top: BorderEdge,
        bottom: BorderEdge,
        fill_color: Option<u32>,
    ) -> i32 {
        let key = (left, right, top, bottom, fill_color);
        if let Some(&id) = self.border_map.get(&key) {
            return id;
        }
        let id = (self.document.border_fills.len() + 1) as i32;
        self.document.border_fills.push(BorderFill {
            id,
            left: to_model_border(&key.0),
            right: to_model_border(&key.1),
            top: to_model_border(&key.2),
            bottom: to_model_border(&key.3),
            fill_color: key.4,
            ..BorderFill::default()
        });
        self.border_map.insert(key, id);
        id
    }

    fn intern_char(&mut self, spec: &ResolvedChar) -> i32 {
        if let Some(&id) = self.char_map.get(spec) {
            return id;
        }
        let east_id = self.intern_font(
            spec.font_east
                .as_deref()
                .or(spec.font_latin.as_deref())
                .unwrap_or("맑은 고딕"),
        );
        let latin_id = self.intern_font(
            spec.font_latin
                .as_deref()
                .or(spec.font_east.as_deref())
                .unwrap_or("Calibri"),
        );
        let id = self.document.char_prs.len() as i32;
        let mut font_ref = BTreeMap::new();
        for lang in LANGS {
            let fid = if lang == "latin" { latin_id } else { east_id };
            font_ref.insert(lang.to_string(), fid);
        }
        let half_pt = spec.half_pt.unwrap_or(20).clamp(6, 400);
        let text_color = spec.color.unwrap_or(0);
        let mut ratio = BTreeMap::new();
        if let Some(r) = spec.ratio {
            let clamped = f64::from(r.clamp(50, 200));
            for lang in LANGS {
                ratio.insert(lang.to_string(), clamped);
            }
        }
        let mut spacing = BTreeMap::new();
        if let Some(sp) = spec.spacing
            && sp != 0
        {
            let pct = (f64::from(sp) * 100.0 / f64::from(half_pt * 10)).clamp(-50.0, 50.0);
            for lang in LANGS {
                spacing.insert(lang.to_string(), pct);
            }
        }
        let pr = CharPr {
            id,
            height: f64::from(half_pt) * 50.0,
            text_color,
            shade_color: spec.shade,
            font_ref,
            ratio,
            spacing,
            bold: spec.bold.unwrap_or(false),
            italic: spec.italic.unwrap_or(false),
            underline: if spec.underline.unwrap_or(false) {
                "BOTTOM".to_string()
            } else {
                "NONE".to_string()
            },
            underline_color: text_color,
            strikeout: spec.strike.unwrap_or(false),
            strikeout_color: text_color,
            supscript: spec.sup.unwrap_or(false),
            sub_script: spec.sub.unwrap_or(false),
            ..CharPr::default()
        };
        self.document.char_prs.push(pr);
        self.char_map.insert(spec.clone(), id);
        id
    }

    fn intern_tabs(&mut self, tabs: &[TabSpec]) -> i32 {
        if tabs.is_empty() {
            return 0;
        }
        let mut key = tabs.to_vec();
        key.sort();
        if let Some(&id) = self.tab_map.get(&key) {
            return id;
        }
        let id = self.document.tab_prs.len() as i32;
        let stops = key
            .iter()
            .filter(|t| t.pos_twips > 0)
            .map(|t| TabStop {
                position: f64::from(t.pos_twips) * TWIP_TO_HWPUNIT,
                kind: t.kind.clone(),
                leader: t.leader.clone(),
            })
            .collect();
        self.document.tab_prs.push(TabPr {
            id,
            auto_left: false,
            auto_right: false,
            stops,
        });
        self.tab_map.insert(key, id);
        id
    }

    fn intern_para(&mut self, spec: &ResolvedPara, max_half_pt: i32) -> i32 {
        let bf_id = if spec.shade.is_some() || spec.borders.is_some() {
            let b = spec.borders.clone().unwrap_or_default();
            self.intern_border_fill(b.left, b.right, b.top, b.bottom, spec.shade)
        } else {
            0
        };
        let tab_pr_id = self.intern_tabs(&spec.tabs);
        let max_font_h = f64::from(max_half_pt.clamp(6, 400)) * 50.0;
        let grid_active = self.active_line_pitch > 0.0
            && (self.active_grid_explicit || self.east_asian_layout)
            && spec.snap_to_grid != Some(false)
            && (!self.in_table || self.adjust_line_height_in_table)
            && max_font_h * 1.2 <= self.active_line_pitch * 1.05;
        let pitch_key = if grid_active {
            self.active_line_pitch.round() as i32
        } else if self.in_table {
            -max_half_pt.clamp(6, 400)
        } else {
            0
        };
        let key = (spec.clone(), bf_id, tab_pr_id, pitch_key);
        if let Some(&id) = self.para_map.get(&key) {
            return id;
        }
        let id = self.document.para_prs.len() as i32;
        let align = spec.align.as_deref().unwrap_or("LEFT").to_string();
        let (spacing_type, spacing_val) = match (spec.line, spec.line_rule.as_deref()) {
            (Some(v), Some("exact")) if v > 0 => {
                ("FIXED".to_string(), f64::from(v) * TWIP_TO_HWPUNIT)
            }
            (Some(v), Some("atLeast")) if v > 0 => {
                ("AT_LEAST".to_string(), f64::from(v) * TWIP_TO_HWPUNIT)
            }
            (v_opt, _) => {
                let mult = v_opt
                    .filter(|&v| v > 0)
                    .map_or(1.15, |v| (f64::from(v) / 240.0).clamp(0.75, 5.0));
                if grid_active {
                    (
                        "AT_LEAST".to_string(),
                        (self.active_line_pitch * mult).clamp(800.0, 12000.0),
                    )
                } else if self.in_table {
                    (
                        "AT_LEAST".to_string(),
                        (max_font_h * 1.2 * mult).clamp(800.0, 12000.0),
                    )
                } else {
                    ("PERCENT".to_string(), (mult * 120.0).clamp(90.0, 600.0))
                }
            }
        };
        let (heading_type, heading_level) = match spec.outline_lvl {
            Some(lvl) if (0..=8).contains(&lvl) => ("OUTLINE".to_string(), lvl),
            _ => ("NONE".to_string(), 0),
        };
        let border_offsets = spec.borders.as_ref().map_or_else(Margins::default, |b| {
            let offset = |e: &BorderEdge| {
                if e.kind.is_empty() || e.kind == "NONE" {
                    0.0
                } else {
                    f64::from(e.space_pt.min(72)) * 100.0
                }
            };
            Margins {
                left: offset(&b.left),
                right: offset(&b.right),
                top: offset(&b.top),
                bottom: offset(&b.bottom),
            }
        });
        let pr = ParaPr {
            id,
            align,
            margin_left: (f64::from(spec.left.unwrap_or(0).max(0)) * TWIP_TO_HWPUNIT).min(30000.0),
            margin_right: (f64::from(spec.right.unwrap_or(0).max(0)) * TWIP_TO_HWPUNIT)
                .min(30000.0),
            indent: (f64::from(spec.indent.unwrap_or(0)) * TWIP_TO_HWPUNIT)
                .clamp(-20000.0, 20000.0),
            prev: (f64::from(spec.before.unwrap_or(0).max(0)) * TWIP_TO_HWPUNIT).min(10000.0),
            next: (f64::from(spec.after.unwrap_or(0).max(0)) * TWIP_TO_HWPUNIT).min(10000.0),
            line_spacing_type: spacing_type,
            line_spacing: spacing_val,
            heading_type,
            heading_level,
            tab_pr_id_ref: tab_pr_id,
            border_fill_id_ref: bf_id,
            border_offsets,
            keep_with_next: spec.keep_next.unwrap_or(false),
            keep_lines: spec.keep_lines.unwrap_or(false),
            page_break_before: spec.page_break_before.unwrap_or(false),
            ..ParaPr::default()
        };
        self.document.para_prs.push(pr);
        self.para_map.insert(key, id);
        if spec.contextual_spacing == Some(true) {
            self.contextual_prs.insert(id);
        }
        id
    }

    fn apply_contextual_spacing(&mut self, paras: &mut [Paragraph]) {
        if self.contextual_prs.is_empty() || paras.len() < 2 {
            return;
        }
        let mut zero_after_cache: BTreeMap<i32, i32> = BTreeMap::new();
        for i in 0..(paras.len() - 1) {
            let same_style = paras[i].style_id == paras[i + 1].style_id;
            if same_style
                && self.contextual_prs.contains(&paras[i].para_pr_id)
                && self.contextual_prs.contains(&paras[i + 1].para_pr_id)
            {
                let old_id = paras[i].para_pr_id;
                let new_id = *zero_after_cache.entry(old_id).or_insert_with(|| {
                    let mut cloned = self
                        .document
                        .para_prs
                        .get(old_id as usize)
                        .cloned()
                        .unwrap_or_default();
                    let next_id = self.document.para_prs.len() as i32;
                    cloned.id = next_id;
                    cloned.next = 0.0;
                    self.document.para_prs.push(cloned);
                    next_id
                });
                paras[i].para_pr_id = new_id;
            }
        }
    }

    fn load_media(&mut self, target_path: &str) -> Option<String> {
        if let Some(id) = self.media_map.get(target_path) {
            return Some(id.clone());
        }
        let raw = self.read_part(target_path)?;
        if raw.is_empty() || raw.len() > self.bin_budget {
            return None;
        }
        self.bin_budget -= raw.len();
        let id = format!("docx_img_{}", self.document.bins.len() + 1);
        let data = hwp_model::wmf::picture_data(raw, target_path, &id, &mut self.warnings);
        self.document.bins.push(Blob {
            id: id.clone(),
            kind: BlobKind::Picture,
            data: Arc::new(data),
        });
        self.media_map.insert(target_path.to_string(), id.clone());
        Some(id)
    }

    fn resolve_style_chain(&self, style_id: &str) -> (ResolvedPara, ResolvedChar) {
        let mut chain = Vec::new();
        let mut cur = Some(style_id);
        while let Some(id) = cur {
            if chain.len() >= 16 || chain.contains(&id) {
                break;
            }
            if let Some(def) = self.styles.get(id) {
                chain.push(id);
                cur = def.based_on.as_deref();
            } else {
                break;
            }
        }
        let mut para = self.default_para.clone();
        let mut ch = self.default_char.clone();
        for id in chain.into_iter().rev() {
            if let Some(def) = self.styles.get(id) {
                para.merge(&def.para);
                ch.merge(&def.ch);
            }
        }
        (para, ch)
    }

    fn resolve_table_style(&self, style_id: &str) -> StyleDef {
        let mut chain = Vec::new();
        let mut cur = Some(style_id);
        while let Some(id) = cur {
            if chain.len() >= 16 || chain.contains(&id) {
                break;
            }
            if let Some(def) = self.styles.get(id) {
                chain.push(id);
                cur = def.based_on.as_deref();
            } else {
                break;
            }
        }
        let mut out = StyleDef::default();
        for id in chain.into_iter().rev() {
            if let Some(def) = self.styles.get(id) {
                out.para.merge(&def.para);
                out.ch.merge(&def.ch);
                if let Some(b) = &def.tbl_borders {
                    let base = out.tbl_borders.get_or_insert_with(BorderSpec::default);
                    merge_borders(base, b);
                }
                if def.tbl_margins.is_some() {
                    out.tbl_margins = def.tbl_margins.clone();
                }
                if def.tbl_shade.is_some() {
                    out.tbl_shade = def.tbl_shade;
                }
                for (k, cond) in &def.tbl_cond {
                    let entry = out.tbl_cond.entry(k.clone()).or_default();
                    entry.para.merge(&cond.para);
                    entry.ch.merge(&cond.ch);
                    if let Some(b) = &cond.borders {
                        let base = entry.borders.get_or_insert_with(BorderSpec::default);
                        merge_borders(base, b);
                    }
                    if cond.shade.is_some() {
                        entry.shade = cond.shade;
                    }
                }
            }
        }
        out
    }

    fn load_styles(&mut self) {
        let Some(bytes) = self.read_part("word/styles.xml") else {
            return;
        };
        let Some(root) = parse_xml(&bytes) else {
            return;
        };
        if let Some(defaults) = root.first("docDefaults") {
            if let Some(rpr) = defaults.first("rPrDefault").and_then(|n| n.first("rPr")) {
                self.default_char.merge(&parse_rpr(rpr, &self.theme));
            }
            if let Some(ppr) = defaults.first("pPrDefault").and_then(|n| n.first("pPr")) {
                self.default_para.merge(&parse_ppr(ppr, &self.theme));
            }
        }
        for node in root.all("style") {
            let Some(style_id) = node.attr("styleId") else {
                continue;
            };
            let is_default = matches!(node.attr("default"), Some("1" | "true"));
            if is_default {
                match node.attr("type") {
                    Some("paragraph") => self.default_para_style_id = Some(style_id.to_string()),
                    Some("table") => self.default_table_style_id = Some(style_id.to_string()),
                    _ => {}
                }
            }
            let name = node
                .first("name")
                .and_then(|n| n.attr("val"))
                .unwrap_or(style_id)
                .to_string();
            let based_on = node
                .first("basedOn")
                .and_then(|n| n.attr("val"))
                .map(str::to_string);
            let mut para = node
                .first("pPr")
                .map(|n| parse_ppr(n, &self.theme))
                .unwrap_or_default();
            if para.outline_lvl.is_none()
                && let Some(lvl) =
                    heading_level_from_name(&name).or_else(|| heading_level_from_name(style_id))
            {
                para.outline_lvl = Some(lvl);
            }
            let ch = node
                .first("rPr")
                .map(|n| parse_rpr(n, &self.theme))
                .unwrap_or_default();
            let tbl_pr = node.first("tblPr");
            let tbl_borders = tbl_pr
                .and_then(|n| n.first("tblBorders"))
                .map(|n| parse_borders(n, &self.theme));
            let tbl_margins = tbl_pr
                .and_then(|n| n.first("tblCellMar"))
                .map(parse_cell_margins);
            let tbl_shade = tbl_pr
                .and_then(|n| n.first("shd"))
                .and_then(|n| parse_shade(n, &self.theme));
            let mut tbl_cond = BTreeMap::new();
            for tsp in node.all("tblStylePr") {
                let Some(kind) = tsp.attr("type") else {
                    continue;
                };
                let c_para = tsp
                    .first("pPr")
                    .map(|n| parse_ppr(n, &self.theme))
                    .unwrap_or_default();
                let c_ch = tsp
                    .first("rPr")
                    .map(|n| parse_rpr(n, &self.theme))
                    .unwrap_or_default();
                let tc_pr = tsp.first("tcPr");
                let c_borders = tc_pr
                    .and_then(|n| n.first("tcBorders"))
                    .map(|n| parse_borders(n, &self.theme));
                let c_shade = tc_pr
                    .and_then(|n| n.first("shd"))
                    .and_then(|n| parse_shade(n, &self.theme));
                tbl_cond.insert(
                    kind.to_string(),
                    TableCondStyle {
                        para: c_para,
                        ch: c_ch,
                        borders: c_borders,
                        shade: c_shade,
                    },
                );
            }
            let idx = self.document.styles.len() as i32;
            self.style_ids.insert(style_id.to_string(), idx);
            self.document.styles.push(Style {
                id: idx,
                para_pr_id: 0,
                char_pr_id: 0,
                eng_name: name,
            });
            self.styles.insert(
                style_id.to_string(),
                StyleDef {
                    based_on,
                    para,
                    ch,
                    tbl_borders,
                    tbl_margins,
                    tbl_shade,
                    tbl_cond,
                },
            );
        }
    }

    fn load_numbering(&mut self) {
        let Some(bytes) = self.read_part("word/numbering.xml") else {
            return;
        };
        let Some(root) = parse_xml(&bytes) else {
            return;
        };
        for abs in root.all("abstractNum") {
            let Some(abs_id) = abs
                .attr("abstractNumId")
                .and_then(|v| v.parse::<i32>().ok())
            else {
                continue;
            };
            let mut levels = BTreeMap::new();
            for lvl in abs.all("lvl") {
                let Some(ilvl) = lvl.attr("ilvl").and_then(|v| v.parse::<i32>().ok()) else {
                    continue;
                };
                let start = lvl
                    .first("start")
                    .and_then(|n| n.attr("val"))
                    .and_then(|v| v.parse::<i32>().ok())
                    .unwrap_or(1);
                let fmt = lvl
                    .first("numFmt")
                    .and_then(|n| n.attr("val"))
                    .unwrap_or("decimal")
                    .to_string();
                let lvl_text = lvl
                    .first("lvlText")
                    .and_then(|n| n.attr("val"))
                    .unwrap_or("")
                    .to_string();
                let para = lvl
                    .first("pPr")
                    .map(|n| parse_ppr(n, &self.theme))
                    .unwrap_or_default();
                let ch = lvl
                    .first("rPr")
                    .map(|n| parse_rpr(n, &self.theme))
                    .unwrap_or_default();
                levels.insert(
                    ilvl,
                    NumLevel {
                        start,
                        fmt,
                        lvl_text,
                        para,
                        ch,
                    },
                );
            }
            self.abstract_nums.insert(abs_id, levels);
        }
        for num in root.all("num") {
            let Some(num_id) = num.attr("numId").and_then(|v| v.parse::<i32>().ok()) else {
                continue;
            };
            if let Some(abs_id) = num
                .first("abstractNumId")
                .and_then(|n| n.attr("val"))
                .and_then(|v| v.parse::<i32>().ok())
            {
                self.num_to_abstract.insert(num_id, abs_id);
            }
        }
    }

    fn next_list_label(
        &mut self,
        num_id: i32,
        ilvl: i32,
    ) -> Option<(String, ResolvedPara, ResolvedChar)> {
        let abs_id = *self.num_to_abstract.get(&num_id)?;
        let lvl = self.abstract_nums.get(&abs_id)?.get(&ilvl)?.clone();
        if lvl.fmt == "none" {
            return None;
        }
        if lvl.fmt == "bullet" {
            let bullet = match lvl.lvl_text.as_str() {
                "" | "\u{F0B7}" => "•".to_string(),
                "\u{F0A7}" => "▪".to_string(),
                "\u{F0D8}" => "▸".to_string(),
                "o" => "◦".to_string(),
                other => other.to_string(),
            };
            return Some((bullet, lvl.para, lvl.ch));
        }
        for deeper in (ilvl + 1)..9 {
            self.num_counters.remove(&(num_id, deeper));
        }
        let counter = self
            .num_counters
            .entry((num_id, ilvl))
            .and_modify(|c| *c += 1)
            .or_insert(lvl.start);
        let formatted = format_num(*counter, &lvl.fmt);
        let token = format!("%{}", ilvl + 1);
        let label = if lvl.lvl_text.contains(&token) {
            lvl.lvl_text.replace(&token, &formatted)
        } else if lvl.lvl_text.is_empty() {
            format!("{formatted}.")
        } else {
            lvl.lvl_text
        };
        Some((label, lvl.para, lvl.ch))
    }

    fn load_notes(&mut self, path: &str, endnote: bool) {
        let Some(bytes) = self.read_part(path) else {
            return;
        };
        let Some(root) = parse_xml(&bytes) else {
            return;
        };
        let rels = self.read_rels(path);
        let tag = if endnote { "endnote" } else { "footnote" };
        for note in root.all(tag) {
            let Some(id) = note.attr("id").and_then(|v| v.parse::<i32>().ok()) else {
                continue;
            };
            if id <= 0 {
                continue;
            }
            let paras = self.parse_container_blocks(note, &rels, 48000.0, 1);
            if endnote {
                self.endnotes.insert(id, paras);
            } else {
                self.footnotes.insert(id, paras);
            }
        }
    }

    fn parse_header_footer(&mut self, part_path: &str) -> Vec<Paragraph> {
        let Some(bytes) = self.read_part(part_path) else {
            return Vec::new();
        };
        let Some(root) = parse_xml(&bytes) else {
            return Vec::new();
        };
        let rels = self.read_rels(part_path);
        self.parse_container_blocks(&root, &rels, 45000.0, 1)
    }

    fn parse_container_blocks(
        &mut self,
        node: &Node,
        rels: &BTreeMap<String, String>,
        avail_w: f64,
        depth: usize,
    ) -> Vec<Paragraph> {
        self.parse_container_blocks_styled(node, rels, avail_w, depth, None, None)
    }

    fn parse_container_blocks_styled(
        &mut self,
        node: &Node,
        rels: &BTreeMap<String, String>,
        avail_w: f64,
        depth: usize,
        extra_para: Option<&ResolvedPara>,
        extra_char: Option<&ResolvedChar>,
    ) -> Vec<Paragraph> {
        if depth > self.max_depth {
            return Vec::new();
        }
        let mut out = Vec::new();
        for child in &node.children {
            match child.name.as_str() {
                "p" => {
                    let (para, _) =
                        self.parse_paragraph(child, rels, avail_w, depth, extra_para, extra_char);
                    out.push(para);
                }
                "tbl" => {
                    if let Some(table) = self.parse_table(child, rels, avail_w, depth + 1) {
                        out.push(Paragraph {
                            para_pr_id: 0,
                            runs: vec![Run {
                                char_pr_id: 0,
                                items: vec![RunItem::Table(Box::new(table))],
                                supscript: false,
                            }],
                            ..Paragraph::default()
                        });
                    }
                }
                "sdt" => {
                    if let Some(content) = child.first("sdtContent") {
                        out.extend(self.parse_container_blocks_styled(
                            content,
                            rels,
                            avail_w,
                            depth + 1,
                            extra_para,
                            extra_char,
                        ));
                    }
                }
                _ => {}
            }
        }
        self.apply_contextual_spacing(&mut out);
        out
    }

    fn parse_paragraph(
        &mut self,
        p: &Node,
        rels: &BTreeMap<String, String>,
        avail_w: f64,
        depth: usize,
        extra_para: Option<&ResolvedPara>,
        extra_char: Option<&ResolvedChar>,
    ) -> (Paragraph, Option<SectionProps>) {
        let ppr = p.first("pPr");
        let style_id_owned = ppr
            .and_then(|n| n.first("pStyle"))
            .and_then(|n| n.attr("val"))
            .map(str::to_string)
            .or_else(|| self.default_para_style_id.clone());
        let (mut para_spec, mut para_char) = style_id_owned
            .as_deref()
            .map(|id| self.resolve_style_chain(id))
            .unwrap_or_else(|| (self.default_para.clone(), self.default_char.clone()));
        if let Some(ep) = extra_para {
            para_spec.merge(ep);
        }
        if let Some(ec) = extra_char {
            para_char.merge(ec);
        }
        let mut mark_char = para_char.clone();
        let mut has_ppr_rpr = false;
        if let Some(ppr_node) = ppr {
            para_spec.merge(&parse_ppr(ppr_node, &self.theme));
            if let Some(rpr) = ppr_node.first("rPr") {
                mark_char.merge(&parse_rpr(rpr, &self.theme));
                has_ppr_rpr = true;
            }
        }
        let sect_props = ppr
            .and_then(|n| n.first("sectPr"))
            .map(|sp| parse_sect_pr(sp, rels, &self.theme));
        let mut styled_bullet: Option<(String, ResolvedChar)> = None;
        if let (Some(nid), ilvl) = (para_spec.num_id, para_spec.ilvl)
            && nid > 0
            && let Some((label, lvl_para, lvl_ch)) = self.next_list_label(nid, ilvl.unwrap_or(0))
        {
            if para_spec.left.is_none() && lvl_para.left.is_some() {
                para_spec.left = lvl_para.left;
            }
            if para_spec.indent.is_none() && lvl_para.indent.is_some() {
                para_spec.indent = lvl_para.indent;
            }
            let mut bch = mark_char.clone();
            bch.merge(&lvl_ch);
            styled_bullet = Some((label, bch));
        }
        let style_id = style_id_owned
            .as_deref()
            .and_then(|s| self.style_ids.get(s).copied())
            .unwrap_or(0);
        let mut page_break = para_spec.page_break_before.unwrap_or(false);
        let mut runs = Vec::new();
        if let Some((label, bch)) = styled_bullet {
            let bcid = self.intern_char(&bch);
            push_run_item(&mut runs, bcid, RunItem::Text(format!("{label} ")));
        }
        let mut field_stack: Vec<FieldState> = Vec::new();
        for child in &p.children {
            self.collect_para_child(
                child,
                &para_char,
                rels,
                avail_w,
                depth,
                &mut runs,
                &mut page_break,
                &mut field_stack,
            );
        }
        if runs.is_empty() && has_ppr_rpr {
            let cid = self.intern_char(&mark_char);
            runs.push(Run {
                char_pr_id: cid,
                items: Vec::new(),
                ..Run::default()
            });
        }
        let mut max_half_pt = if runs.is_empty() {
            mark_char.half_pt.unwrap_or(20)
        } else {
            para_char.half_pt.unwrap_or(20)
        };
        for r in &runs {
            if let Some(cp) = self.document.char_prs.get(r.char_pr_id as usize) {
                let hp = (cp.height / 50.0).round() as i32;
                max_half_pt = max_half_pt.max(hp);
            }
        }
        let para_pr_id = self.intern_para(&para_spec, max_half_pt);
        (
            Paragraph {
                para_pr_id,
                style_id,
                runs,
                page_break,
                ..Paragraph::default()
            },
            sect_props,
        )
    }

    #[expect(clippy::too_many_arguments)]
    fn collect_para_child(
        &mut self,
        node: &Node,
        base_char: &ResolvedChar,
        rels: &BTreeMap<String, String>,
        avail_w: f64,
        depth: usize,
        runs: &mut Vec<Run>,
        page_break: &mut bool,
        field_stack: &mut Vec<FieldState>,
    ) {
        if depth > self.max_depth {
            return;
        }
        match node.name.as_str() {
            "r" => self.parse_run(
                node,
                base_char,
                rels,
                avail_w,
                depth,
                runs,
                page_break,
                field_stack,
            ),
            "fldSimple" => {
                if let Some(kind) = node.attr("instr").and_then(field_auto_num) {
                    let cid = self.intern_char(base_char);
                    push_run_item(runs, cid, RunItem::AutoNum(kind.to_string()));
                    return;
                }
                for child in &node.children {
                    self.collect_para_child(
                        child,
                        base_char,
                        rels,
                        avail_w,
                        depth + 1,
                        runs,
                        page_break,
                        field_stack,
                    );
                }
            }
            "hyperlink" | "ins" | "smartTag" => {
                for child in &node.children {
                    self.collect_para_child(
                        child,
                        base_char,
                        rels,
                        avail_w,
                        depth + 1,
                        runs,
                        page_break,
                        field_stack,
                    );
                }
            }
            "sdt" => {
                if let Some(content) = node.first("sdtContent") {
                    for child in &content.children {
                        self.collect_para_child(
                            child,
                            base_char,
                            rels,
                            avail_w,
                            depth + 1,
                            runs,
                            page_break,
                            field_stack,
                        );
                    }
                }
            }
            "AlternateContent" => {
                let branch = node.first("Choice").or_else(|| node.first("Fallback"));
                if let Some(b) = branch {
                    for child in &b.children {
                        self.collect_para_child(
                            child,
                            base_char,
                            rels,
                            avail_w,
                            depth + 1,
                            runs,
                            page_break,
                            field_stack,
                        );
                    }
                }
            }
            "oMath" | "oMathPara" => {
                let script = omml::omml_to_script(node);
                if !script.is_empty() {
                    let cid = self.intern_char(base_char);
                    let half_pt = base_char.half_pt.unwrap_or(20).clamp(8, 200);
                    let eq = Equation {
                        script,
                        size: f64::from(half_pt) * 50.0,
                        color: base_char.color.unwrap_or(0),
                        baseline: 0.0,
                        font: String::new(),
                    };
                    push_run_item(
                        runs,
                        cid,
                        RunItem::Shape(Box::new(Shape {
                            kind: "equation".to_string(),
                            width: 0.0,
                            height: 0.0,
                            pos: Pos {
                                treat_as_char: true,
                                ..Pos::default()
                            },
                            line_type: "NONE".to_string(),
                            text_vert_align: "TOP".to_string(),
                            equation: Some(eq),
                            ..Shape::default()
                        })),
                    );
                }
            }
            _ => {}
        }
    }

    #[expect(clippy::too_many_arguments)]
    fn parse_run(
        &mut self,
        r: &Node,
        base_char: &ResolvedChar,
        rels: &BTreeMap<String, String>,
        avail_w: f64,
        depth: usize,
        runs: &mut Vec<Run>,
        page_break: &mut bool,
        field_stack: &mut Vec<FieldState>,
    ) {
        let mut ch = base_char.clone();
        if let Some(rpr) = r.first("rPr") {
            if let Some(rstyle) = rpr.first("rStyle").and_then(|n| n.attr("val")) {
                let (_, style_ch) = self.resolve_style_chain(rstyle);
                ch.merge(&style_ch);
            }
            ch.merge(&parse_rpr(rpr, &self.theme));
        }
        let cid = self.intern_char(&ch);
        let all_caps = ch.caps.unwrap_or(false);
        for child in &r.children {
            match child.name.as_str() {
                "fldChar" => match child.attr("fldCharType") {
                    Some("begin") => field_stack.push(FieldState::default()),
                    Some("separate") => {
                        if let Some(last) = field_stack.last_mut() {
                            last.in_result = true;
                            if !last.emitted_auto
                                && let Some(kind) = field_auto_num(&last.instr)
                            {
                                push_run_item(runs, cid, RunItem::AutoNum(kind.to_string()));
                                last.emitted_auto = true;
                            }
                        }
                    }
                    Some("end") => {
                        if let Some(popped) = field_stack.pop()
                            && !popped.emitted_auto
                            && let Some(kind) = field_auto_num(&popped.instr)
                        {
                            push_run_item(runs, cid, RunItem::AutoNum(kind.to_string()));
                        }
                    }
                    _ => {}
                },
                "instrText" => {
                    if let Some(last) = field_stack.last_mut()
                        && !last.in_result
                        && last.instr.len() < 512
                    {
                        last.instr.push_str(&child.all_text());
                    }
                }
                _ if field_stack
                    .last()
                    .is_some_and(|f| !f.in_result || f.emitted_auto) => {}
                "t" => {
                    let mut txt = child.all_text();
                    if !txt.is_empty() {
                        if all_caps {
                            txt = txt.to_uppercase();
                        }
                        push_run_item(runs, cid, RunItem::Text(txt));
                    }
                }
                "tab" => push_run_item(runs, cid, RunItem::Tab),
                "br" => {
                    if child.attr("type") == Some("page") {
                        *page_break = true;
                    } else {
                        push_run_item(runs, cid, RunItem::LineBreak);
                    }
                }
                "cr" => push_run_item(runs, cid, RunItem::LineBreak),
                "noBreakHyphen" => push_run_item(runs, cid, RunItem::Text("\u{2011}".to_string())),
                "sym" => {
                    if let Some(hex) = child.attr("char")
                        && let Ok(code) = u32::from_str_radix(hex, 16)
                        && let Some(sym) = char::from_u32(code)
                    {
                        push_run_item(runs, cid, RunItem::Text(sym.to_string()));
                    }
                }
                "drawing" => {
                    for item in self.parse_drawing(child, rels, avail_w, depth + 1) {
                        push_run_item(runs, cid, item);
                    }
                }
                "pict" => {
                    if let Some(item) = self.parse_vml_pict(child, rels, avail_w, depth + 1) {
                        push_run_item(runs, cid, item);
                    }
                }
                "AlternateContent" => {
                    let mut emitted = false;
                    if let Some(choice) = child.first("Choice") {
                        for sub in &choice.children {
                            if sub.name == "drawing" {
                                let items = self.parse_drawing(sub, rels, avail_w, depth + 1);
                                if !items.is_empty() {
                                    emitted = true;
                                    for item in items {
                                        push_run_item(runs, cid, item);
                                    }
                                }
                            } else if sub.name == "pict"
                                && let Some(item) =
                                    self.parse_vml_pict(sub, rels, avail_w, depth + 1)
                            {
                                emitted = true;
                                push_run_item(runs, cid, item);
                            }
                        }
                    }
                    if !emitted && let Some(fb) = child.first("Fallback") {
                        for sub in &fb.children {
                            if sub.name == "drawing" {
                                for item in self.parse_drawing(sub, rels, avail_w, depth + 1) {
                                    push_run_item(runs, cid, item);
                                }
                            } else if sub.name == "pict"
                                && let Some(item) =
                                    self.parse_vml_pict(sub, rels, avail_w, depth + 1)
                            {
                                push_run_item(runs, cid, item);
                            }
                        }
                    }
                }
                "footnoteReference" => {
                    if let Some(id) = child.attr("id").and_then(|v| v.parse::<i32>().ok())
                        && let Some(paras) = self.footnotes.get(&id).cloned()
                    {
                        self.note_seq += 1;
                        push_run_item(
                            runs,
                            cid,
                            RunItem::Note(Box::new(Note {
                                endnote: false,
                                number: self.note_seq,
                                seq: self.note_seq,
                                paragraphs: paras,
                                ..Note::default()
                            })),
                        );
                    }
                }
                "endnoteReference" => {
                    if let Some(id) = child.attr("id").and_then(|v| v.parse::<i32>().ok())
                        && let Some(paras) = self.endnotes.get(&id).cloned()
                    {
                        self.note_seq += 1;
                        push_run_item(
                            runs,
                            cid,
                            RunItem::Note(Box::new(Note {
                                endnote: true,
                                number: self.note_seq,
                                seq: self.note_seq,
                                paragraphs: paras,
                                ..Note::default()
                            })),
                        );
                    }
                }
                _ => {}
            }
        }
    }

    fn parse_drawing(
        &mut self,
        drawing: &Node,
        rels: &BTreeMap<String, String>,
        avail_w: f64,
        depth: usize,
    ) -> Vec<RunItem> {
        let anchor = drawing.first("anchor");
        let container = anchor
            .or_else(|| drawing.first("inline"))
            .unwrap_or(drawing);
        let extent = container.first("extent").or_else(|| drawing.find("extent"));
        let mut w = extent
            .and_then(|e| e.attr("cx"))
            .and_then(|v| v.parse::<f64>().ok())
            .map_or(15000.0, |v| v * EMU_TO_HWPUNIT);
        let mut h = extent
            .and_then(|e| e.attr("cy"))
            .and_then(|v| v.parse::<f64>().ok())
            .map_or(10000.0, |v| v * EMU_TO_HWPUNIT);
        if let Some(a) = anchor {
            let p = &self.active_page;
            let body_w = body_width(p);
            let body_h =
                (p.height - p.margin_top - p.header - p.margin_bottom - p.footer).max(10000.0);
            if let Some(srh) = a.first("sizeRelH")
                && let Some(pct) = srh
                    .first("pctWidth")
                    .and_then(|n| n.all_text().trim().parse::<f64>().ok())
                && pct > 0.0
            {
                let base = match srh.attr("relativeFrom") {
                    Some("page") => p.width,
                    Some("leftMargin") => p.margin_left,
                    Some("rightMargin") => p.margin_right,
                    _ => body_w,
                };
                w = base * (pct / 100_000.0);
            }
            if let Some(srv) = a.first("sizeRelV")
                && let Some(pct) = srv
                    .first("pctHeight")
                    .and_then(|n| n.all_text().trim().parse::<f64>().ok())
                && pct > 0.0
            {
                let base = match srv.attr("relativeFrom") {
                    Some("page") => p.height,
                    Some("topMargin") => p.margin_top,
                    Some("bottomMargin") => p.margin_bottom,
                    _ => body_h,
                };
                h = base * (pct / 100_000.0);
            }
        }
        if anchor.is_none() && w > avail_w && avail_w > 1000.0 {
            let scale = avail_w / w;
            w *= scale;
            h *= scale;
        }
        let (pos, out_margins) = match anchor {
            Some(a) => parse_anchor_pos(a, &self.active_page),
            None => (
                Pos {
                    treat_as_char: true,
                    ..Pos::default()
                },
                Margins::default(),
            ),
        };
        if let Some(wgp) = drawing.find("wgp") {
            let mut items = Vec::new();
            self.collect_wpg_shapes(
                wgp,
                rels,
                &pos,
                &out_margins,
                0.0,
                0.0,
                w,
                h,
                depth + 1,
                &mut items,
            );
            if !items.is_empty() {
                return items;
            }
        }
        if let Some(wsp) = drawing.find("wsp")
            && let Some(shape) =
                self.parse_wsp_shape(wsp, rels, w, h, pos.clone(), out_margins.clone(), depth + 1)
        {
            return vec![RunItem::Shape(Box::new(shape))];
        }
        if let Some(txbx) = drawing.find("txbxContent") {
            let paras = self.parse_container_blocks(txbx, rels, w.max(2000.0), depth + 1);
            if !paras.is_empty() {
                return vec![RunItem::Shape(Box::new(Shape {
                    kind: "rect".to_string(),
                    width: w.max(1000.0),
                    height: h.max(1000.0),
                    pos,
                    out_margins,
                    line_type: "NONE".to_string(),
                    line_width: 0.0,
                    paragraphs: paras,
                    ..Shape::default()
                }))];
            }
        }
        let Some(blip) = drawing.find("blip") else {
            return Vec::new();
        };
        let Some(rid) = blip.attr("embed").or_else(|| blip.attr("link")) else {
            return Vec::new();
        };
        let Some(target) = rels.get(rid).cloned() else {
            return Vec::new();
        };
        let Some(bin_id) = self.load_media(&target) else {
            return Vec::new();
        };
        let mut pic = Picture {
            width: w.clamp(100.0, 58000.0),
            height: h.clamp(100.0, 80000.0),
            pos,
            out_margins,
            binary_id: bin_id,
            ..Picture::default()
        };
        if let Some(src_rect) = drawing
            .find("blipFill")
            .and_then(|bf| bf.first("srcRect"))
            .or_else(|| drawing.find("srcRect"))
        {
            let attr_pct = |k: &str| {
                src_rect
                    .attr(k)
                    .and_then(|v| v.parse::<f64>().ok())
                    .unwrap_or(0.0)
                    .clamp(0.0, 95_000.0)
            };
            let l = attr_pct("l");
            let r = attr_pct("r");
            let t = attr_pct("t");
            let b = attr_pct("b");
            if l + r < 99_000.0 && t + b < 99_000.0 && l + r + t + b > 0.0 {
                pic.orig_width = 100_000.0;
                pic.orig_height = 100_000.0;
                pic.crop_left = l;
                pic.crop_right = r;
                pic.crop_top = t;
                pic.crop_bottom = b;
            }
        }
        vec![RunItem::Picture(Box::new(pic))]
    }

    #[expect(clippy::too_many_arguments)]
    fn collect_wpg_shapes(
        &mut self,
        wgp: &Node,
        rels: &BTreeMap<String, String>,
        base_pos: &Pos,
        out_margins: &Margins,
        origin_x: f64,
        origin_y: f64,
        group_w: f64,
        group_h: f64,
        depth: usize,
        out: &mut Vec<RunItem>,
    ) {
        if depth > self.max_depth {
            return;
        }
        let xfrm = wgp.first("grpSpPr").and_then(|g| g.first("xfrm"));
        let ch_off_x = xfrm
            .and_then(|x| x.first("chOff"))
            .and_then(|n| n.attr("x"))
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0);
        let ch_off_y = xfrm
            .and_then(|x| x.first("chOff"))
            .and_then(|n| n.attr("y"))
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0);
        let ch_ext_w = xfrm
            .and_then(|x| x.first("chExt"))
            .and_then(|n| n.attr("cx"))
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|&v| v > 0.0)
            .unwrap_or(group_w / EMU_TO_HWPUNIT);
        let ch_ext_h = xfrm
            .and_then(|x| x.first("chExt"))
            .and_then(|n| n.attr("cy"))
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|&v| v > 0.0)
            .unwrap_or(group_h / EMU_TO_HWPUNIT);
        let sx = group_w / ch_ext_w;
        let sy = group_h / ch_ext_h;

        for child in &wgp.children {
            match child.name.as_str() {
                "wsp" | "cxnSp" => {
                    let sp_xfrm = child.first("spPr").and_then(|s| s.first("xfrm"));
                    let ox = sp_xfrm
                        .and_then(|x| x.first("off"))
                        .and_then(|n| n.attr("x"))
                        .and_then(|v| v.parse::<f64>().ok())
                        .unwrap_or(ch_off_x);
                    let oy = sp_xfrm
                        .and_then(|x| x.first("off"))
                        .and_then(|n| n.attr("y"))
                        .and_then(|v| v.parse::<f64>().ok())
                        .unwrap_or(ch_off_y);
                    let cx = sp_xfrm
                        .and_then(|x| x.first("ext"))
                        .and_then(|n| n.attr("cx"))
                        .and_then(|v| v.parse::<f64>().ok())
                        .unwrap_or(0.0);
                    let cy = sp_xfrm
                        .and_then(|x| x.first("ext"))
                        .and_then(|n| n.attr("cy"))
                        .and_then(|v| v.parse::<f64>().ok())
                        .unwrap_or(0.0);
                    let rel_x = origin_x + (ox - ch_off_x) * sx;
                    let rel_y = origin_y + (oy - ch_off_y) * sy;
                    let sw = (cx * sx).max(0.0);
                    let sh = (cy * sy).max(0.0);
                    let mut child_pos = base_pos.clone();
                    child_pos.horz_offset += rel_x;
                    child_pos.vert_offset += rel_y;
                    child_pos.allow_overlap = true;
                    if let Some(shape) = self.parse_wsp_shape(
                        child,
                        rels,
                        sw,
                        sh,
                        child_pos,
                        out_margins.clone(),
                        depth + 1,
                    ) {
                        out.push(RunItem::Shape(Box::new(shape)));
                    }
                }
                "wgp" => {
                    let sub_xfrm = child.first("grpSpPr").and_then(|g| g.first("xfrm"));
                    let ox = sub_xfrm
                        .and_then(|x| x.first("off"))
                        .and_then(|n| n.attr("x"))
                        .and_then(|v| v.parse::<f64>().ok())
                        .unwrap_or(ch_off_x);
                    let oy = sub_xfrm
                        .and_then(|x| x.first("off"))
                        .and_then(|n| n.attr("y"))
                        .and_then(|v| v.parse::<f64>().ok())
                        .unwrap_or(ch_off_y);
                    let cx = sub_xfrm
                        .and_then(|x| x.first("ext"))
                        .and_then(|n| n.attr("cx"))
                        .and_then(|v| v.parse::<f64>().ok())
                        .unwrap_or(ch_ext_w);
                    let cy = sub_xfrm
                        .and_then(|x| x.first("ext"))
                        .and_then(|n| n.attr("cy"))
                        .and_then(|v| v.parse::<f64>().ok())
                        .unwrap_or(ch_ext_h);
                    self.collect_wpg_shapes(
                        child,
                        rels,
                        base_pos,
                        out_margins,
                        origin_x + (ox - ch_off_x) * sx,
                        origin_y + (oy - ch_off_y) * sy,
                        cx * sx,
                        cy * sy,
                        depth + 1,
                        out,
                    );
                }
                _ => {}
            }
        }
    }

    #[expect(clippy::too_many_arguments)]
    fn parse_wsp_shape(
        &mut self,
        wsp: &Node,
        rels: &BTreeMap<String, String>,
        w: f64,
        h: f64,
        pos: Pos,
        out_margins: Margins,
        depth: usize,
    ) -> Option<Shape> {
        let sp_pr = wsp.first("spPr");
        let prst = sp_pr
            .and_then(|s| s.first("prstGeom"))
            .and_then(|g| g.attr("prst"))
            .unwrap_or("rect");
        let is_line = wsp.name == "cxnSp" || prst == "line" || prst == "straightConnector1";
        let fill_color = sp_pr.and_then(|s| self.theme.resolve_drawing_fill(s));
        let (line_type, line_width, line_color) = parse_drawing_ln(
            sp_pr.and_then(|s| s.first("ln")),
            wsp.first("style"),
            &self.theme,
            is_line,
        );
        let txbx = wsp.find("txbxContent");
        let paras = txbx
            .map(|t| self.parse_container_blocks(t, rels, w.max(1500.0), depth + 1))
            .unwrap_or_default();
        if is_line {
            let sw = w.max(line_width * 283.46).max(50.0);
            let sh = h.max(line_width * 283.46).max(50.0);
            return Some(Shape {
                kind: "line".to_string(),
                width: sw,
                height: sh,
                pos,
                out_margins,
                line_type,
                line_width: line_width.max(0.15),
                line_color,
                points: vec![[0.0, 0.0], [w, h]],
                ..Shape::default()
            });
        }
        if paras.is_empty() && fill_color.is_none() && line_type == "NONE" {
            return None;
        }
        let body_pr = wsp.first("bodyPr");
        let inset = |attr: &str, default: f64| {
            body_pr
                .and_then(|b| b.attr(attr))
                .and_then(|v| v.parse::<f64>().ok())
                .map_or(default, |v| (v * EMU_TO_HWPUNIT).max(0.0))
        };
        let text_margins = Margins {
            left: inset("lIns", 0.0),
            right: inset("rIns", 0.0),
            top: inset("tIns", 0.0),
            bottom: inset("bIns", 0.0),
        };
        let vert_align = match body_pr.and_then(|b| b.attr("anchor")) {
            Some("ctr") => "CENTER",
            Some("b") => "BOTTOM",
            _ => "TOP",
        }
        .to_string();
        let kind = match prst {
            "ellipse" => "ellipse",
            _ => "rect",
        }
        .to_string();
        Some(Shape {
            kind,
            width: w.max(200.0),
            height: h.max(200.0),
            pos,
            out_margins,
            line_type,
            line_width,
            line_color,
            fill_color,
            text_margins,
            text_vert_align: vert_align,
            paragraphs: paras,
            ..Shape::default()
        })
    }

    fn parse_vml_pict(
        &mut self,
        pict: &Node,
        rels: &BTreeMap<String, String>,
        avail_w: f64,
        depth: usize,
    ) -> Option<RunItem> {
        if let Some(txbx) = pict.find("txbxContent") {
            let paras = self.parse_container_blocks(txbx, rels, avail_w.min(30000.0), depth + 1);
            if !paras.is_empty() {
                return Some(RunItem::Shape(Box::new(Shape {
                    kind: "rect".to_string(),
                    width: avail_w.min(30000.0),
                    height: 3000.0,
                    pos: Pos {
                        treat_as_char: true,
                        ..Pos::default()
                    },
                    paragraphs: paras,
                    ..Shape::default()
                })));
            }
        }
        let img = pict.find("imagedata")?;
        let rid = img.attr("id").or_else(|| img.attr("relid"))?;
        let target = rels.get(rid)?.clone();
        let bin_id = self.load_media(&target)?;
        Some(RunItem::Picture(Box::new(Picture {
            width: avail_w.min(24000.0),
            height: 15000.0,
            pos: Pos {
                treat_as_char: true,
                ..Pos::default()
            },
            binary_id: bin_id,
            ..Picture::default()
        })))
    }

    fn parse_table(
        &mut self,
        tbl: &Node,
        rels: &BTreeMap<String, String>,
        avail_w: f64,
        depth: usize,
    ) -> Option<Table> {
        if depth > self.max_depth {
            return None;
        }
        let tbl_pr = tbl.first("tblPr");
        let style_id = tbl_pr
            .and_then(|p| p.first("tblStyle"))
            .and_then(|s| s.attr("val"))
            .or(self.default_table_style_id.as_deref());
        let tbl_style = style_id
            .map(|id| self.resolve_table_style(id))
            .unwrap_or_default();
        let mut tbl_borders = tbl_style.tbl_borders.clone().unwrap_or_default();
        if let Some(direct) = tbl_pr.and_then(|p| p.first("tblBorders")) {
            merge_borders(&mut tbl_borders, &parse_borders(direct, &self.theme));
        }
        let default_margins = tbl_pr
            .and_then(|p| p.first("tblCellMar"))
            .map(parse_cell_margins)
            .or_else(|| tbl_style.tbl_margins.clone())
            .unwrap_or(Margins {
                left: 540.0,
                right: 540.0,
                top: 0.0,
                bottom: 0.0,
            });
        let tbl_shade = tbl_pr
            .and_then(|p| p.first("shd"))
            .and_then(|n| parse_shade(n, &self.theme))
            .or(tbl_style.tbl_shade);
        let look = tbl_pr.and_then(|p| p.first("tblLook"));
        let look_flag = |attr: &str, mask: u32, default: bool| {
            look.and_then(|l| l.attr(attr))
                .map(|v| v == "1" || v == "true")
                .or_else(|| {
                    look.and_then(|l| l.attr("val"))
                        .and_then(|h| u32::from_str_radix(h, 16).ok())
                        .map(|bits| bits & mask != 0)
                })
                .unwrap_or(default)
        };
        let use_first_row = look_flag("firstRow", 0x0020, true);
        let use_last_row = look_flag("lastRow", 0x0040, false);
        let use_first_col = look_flag("firstColumn", 0x0080, true);
        let use_last_col = look_flag("lastColumn", 0x0100, false);
        let use_hband = !look_flag("noHBand", 0x0200, false);
        let mut cell_base_para = tbl_style.para.clone();
        if cell_base_para.after.is_none() {
            cell_base_para.after = Some(0);
        }
        let cell_base_char = tbl_style.ch.clone();

        let mut grid_cols: Vec<f64> = tbl
            .first("tblGrid")
            .map(|g| {
                g.all("gridCol")
                    .map(|c| {
                        c.attr("w")
                            .and_then(|v| v.parse::<f64>().ok())
                            .map_or(2000.0, |v| (v * TWIP_TO_HWPUNIT).max(400.0))
                    })
                    .collect()
            })
            .unwrap_or_default();

        let tr_nodes: Vec<&Node> = tbl.all("tr").collect();
        if tr_nodes.is_empty() {
            return None;
        }

        let mut inferred_cols = grid_cols.len();
        for tr in &tr_nodes {
            let mut row_cols = 0usize;
            for tc in tr.all("tc") {
                let span = tc
                    .first("tcPr")
                    .and_then(|p| p.first("gridSpan"))
                    .and_then(|g| g.attr("val"))
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(1)
                    .max(1);
                row_cols += span;
            }
            inferred_cols = inferred_cols.max(row_cols);
        }
        let num_cols = inferred_cols.max(1);
        if grid_cols.len() < num_cols {
            let fill = (avail_w / num_cols as f64).max(1000.0);
            grid_cols.resize(num_cols, fill);
        }
        let tbl_ind_twips = tbl_pr
            .and_then(|p| p.first("tblInd"))
            .filter(|n| n.attr("type").is_none_or(|t| t == "dxa"))
            .and_then(|n| n.attr("w"))
            .and_then(|v| v.parse::<i32>().ok())
            .unwrap_or(0);
        let max_tbl_w = if tbl_ind_twips < 0 {
            (avail_w - f64::from(tbl_ind_twips) * TWIP_TO_HWPUNIT * 2.0)
                .min(self.active_page.width - 1000.0)
                .max(avail_w)
        } else {
            avail_w
        };
        let sum_w: f64 = grid_cols.iter().sum();
        if sum_w > max_tbl_w && max_tbl_w > 1000.0 {
            let scale = max_tbl_w / sum_w;
            for w in &mut grid_cols {
                *w = (*w * scale).max(300.0);
            }
        }
        if num_cols >= 2 {
            let min_g = grid_cols.iter().copied().fold(f64::INFINITY, f64::min);
            let max_g = grid_cols.iter().copied().fold(0.0f64, f64::max);
            if min_g > 0.0 && max_g / min_g < 1.15 {
                let mut tc_dxa = vec![0.0f64; num_cols];
                for tr in &tr_nodes {
                    let mut ci = 0usize;
                    for tc in tr.all("tc") {
                        if ci >= num_cols {
                            break;
                        }
                        let tc_pr = tc.first("tcPr");
                        let span = tc_pr
                            .and_then(|p| p.first("gridSpan"))
                            .and_then(|g| g.attr("val"))
                            .and_then(|v| v.parse::<usize>().ok())
                            .unwrap_or(1)
                            .max(1);
                        if span == 1
                            && let Some(w_node) = tc_pr.and_then(|p| p.first("tcW"))
                            && w_node.attr("type").is_none_or(|t| t == "dxa")
                            && let Some(w) = w_node.attr("w").and_then(|v| v.parse::<f64>().ok())
                            && w > 0.0
                        {
                            tc_dxa[ci] = tc_dxa[ci].max(w * TWIP_TO_HWPUNIT);
                        }
                        ci += span;
                    }
                }
                if tc_dxa.iter().all(|&w| w > 0.0) {
                    let min_tc = tc_dxa.iter().copied().fold(f64::INFINITY, f64::min);
                    let max_tc = tc_dxa.iter().copied().fold(0.0f64, f64::max);
                    if max_tc / min_tc >= 1.15 {
                        grid_cols = tc_dxa;
                        let tc_sum: f64 = grid_cols.iter().sum();
                        if tc_sum > max_tbl_w && max_tbl_w > 1000.0 {
                            let scale = max_tbl_w / tc_sum;
                            for w in &mut grid_cols {
                                *w = (*w * scale).max(300.0);
                            }
                        }
                    }
                }
            }
        }
        let tbl_w_node = tbl_pr.and_then(|p| p.first("tblW"));
        let is_auto_w =
            tbl_w_node.is_none_or(|n| n.attr("type") == Some("auto") || n.attr("w") == Some("0"));
        let is_fixed_layout = tbl_pr
            .and_then(|p| p.first("tblLayout"))
            .and_then(|n| n.attr("type"))
            == Some("fixed");
        if is_auto_w && !is_fixed_layout && num_cols >= 2 {
            let min_g = grid_cols.iter().copied().fold(f64::INFINITY, f64::min);
            let max_g = grid_cols.iter().copied().fold(0.0f64, f64::max);
            if min_g > 0.0 && max_g / min_g < 1.15 {
                let mut col_max = vec![0.0f64; num_cols];
                let mut col_word = vec![0.0f64; num_cols];
                for tr in &tr_nodes {
                    let mut ci = 0usize;
                    for tc in tr.all("tc") {
                        if ci >= num_cols {
                            break;
                        }
                        let span = tc
                            .first("tcPr")
                            .and_then(|p| p.first("gridSpan"))
                            .and_then(|g| g.attr("val"))
                            .and_then(|v| v.parse::<usize>().ok())
                            .unwrap_or(1)
                            .max(1);
                        if span == 1 {
                            let mut text_nodes = Vec::new();
                            tc.find_all("t", &mut text_nodes);
                            let mut units = 0.0f64;
                            let mut word_max = 0.0f64;
                            let mut cur_word = 0.0f64;
                            for tn in text_nodes {
                                for ch in tn.all_text().chars() {
                                    let cw = if ch.is_ascii() { 0.55 } else { 1.0 };
                                    units += cw;
                                    if ch.is_whitespace() {
                                        word_max = word_max.max(cur_word);
                                        cur_word = 0.0;
                                    } else {
                                        cur_word += cw;
                                    }
                                }
                            }
                            word_max = word_max.max(cur_word);
                            col_max[ci] = col_max[ci].max(units);
                            col_word[ci] = col_word[ci].max(word_max);
                        }
                        ci += span;
                    }
                }
                let lo = col_max
                    .iter()
                    .copied()
                    .fold(f64::INFINITY, f64::min)
                    .max(1.0);
                let hi = col_max.iter().copied().fold(0.0f64, f64::max);
                if hi / lo >= 2.5 {
                    let target_total: f64 = grid_cols.iter().sum::<f64>().min(avail_w);
                    let pad = default_margins.left + default_margins.right + 800.0;
                    let desired: Vec<f64> = col_max
                        .iter()
                        .zip(&col_word)
                        .map(|(&u, &w)| (u.max(w).max(2.0) * 1050.0 + pad).max(2200.0))
                        .collect();
                    let min_req: Vec<f64> = col_word
                        .iter()
                        .zip(&col_max)
                        .map(|(&w, &u)| {
                            let base = if u <= 8.0 { u } else { w.min(8.0) };
                            let floor = if num_cols == 2 {
                                target_total * 0.22
                            } else {
                                2200.0
                            };
                            (base.max(2.0) * 1050.0 + pad).max(floor)
                        })
                        .collect();
                    let sum_des: f64 = desired.iter().sum();
                    if sum_des > target_total {
                        let sum_min: f64 = min_req.iter().sum();
                        if sum_min < target_total {
                            let extra_avail = target_total - sum_min;
                            let extra_want: f64 = desired
                                .iter()
                                .zip(&min_req)
                                .map(|(d, m)| (d - m).max(0.0))
                                .sum();
                            for c in 0..num_cols {
                                let share = if extra_want > 0.0 {
                                    extra_avail * ((desired[c] - min_req[c]).max(0.0) / extra_want)
                                } else {
                                    0.0
                                };
                                grid_cols[c] = (min_req[c] + share).max(1200.0);
                            }
                        }
                    } else if sum_des > 0.0 {
                        let scale = target_total / sum_des;
                        for c in 0..num_cols {
                            grid_cols[c] = (desired[c] * scale).max(1200.0);
                        }
                    }
                }
            }
        }
        let total_w: f64 = grid_cols.iter().sum();
        let num_rows = tr_nodes.len();

        struct PendingCell {
            row: usize,
            col: usize,
            col_span: usize,
            row_span: usize,
            width: f64,
            height: f64,
            border_fill_id: i32,
            margins: Margins,
            vert_align: String,
            header: bool,
            paragraphs: Vec<Paragraph>,
        }

        let mut pending: Vec<PendingCell> = Vec::new();
        let mut active_vmerge: Vec<Option<usize>> = vec![None; num_cols];
        let mut repeat_header = false;

        for (r_idx, tr) in tr_nodes.iter().enumerate() {
            let tr_pr = tr.first("trPr");
            let is_header = tr_pr.and_then(|p| p.first("tblHeader")).is_some();
            if is_header && r_idx == 0 {
                repeat_header = true;
            }
            let row_h = tr_pr
                .and_then(|p| p.first("trHeight"))
                .and_then(|h| h.attr("val"))
                .and_then(|v| v.parse::<f64>().ok())
                .map_or(1500.0, |v| (v * TWIP_TO_HWPUNIT).clamp(600.0, 40000.0));

            let mut c_idx = 0usize;
            for tc in tr.all("tc") {
                if c_idx >= num_cols {
                    break;
                }
                let tc_pr = tc.first("tcPr");
                let col_span = tc_pr
                    .and_then(|p| p.first("gridSpan"))
                    .and_then(|g| g.attr("val"))
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(1)
                    .max(1)
                    .min(num_cols - c_idx);
                let vmerge = tc_pr.and_then(|p| p.first("vMerge"));
                let is_vmerge_cont = vmerge.is_some_and(|vm| vm.attr("val") != Some("restart"));
                if is_vmerge_cont {
                    if let Some(owner_idx) = active_vmerge[c_idx] {
                        pending[owner_idx].row_span += 1;
                        pending[owner_idx].height += row_h;
                    }
                    c_idx += col_span;
                    continue;
                }

                let cell_w: f64 = grid_cols[c_idx..c_idx + col_span].iter().sum();
                let mut left = if c_idx == 0 {
                    tbl_borders.left.clone()
                } else {
                    tbl_borders
                        .inside_v
                        .clone()
                        .unwrap_or_else(|| tbl_borders.left.clone())
                };
                let mut right = if c_idx + col_span >= num_cols {
                    tbl_borders.right.clone()
                } else {
                    tbl_borders
                        .inside_v
                        .clone()
                        .unwrap_or_else(|| tbl_borders.right.clone())
                };
                let mut top = if r_idx == 0 {
                    tbl_borders.top.clone()
                } else {
                    tbl_borders
                        .inside_h
                        .clone()
                        .unwrap_or_else(|| tbl_borders.top.clone())
                };
                let mut bottom = if r_idx + 1 >= num_rows {
                    tbl_borders.bottom.clone()
                } else {
                    tbl_borders
                        .inside_h
                        .clone()
                        .unwrap_or_else(|| tbl_borders.bottom.clone())
                };
                let mut cell_para = cell_base_para.clone();
                let mut cell_char = cell_base_char.clone();
                let mut cond_shade = None;
                let mut cond_borders: Option<BorderSpec> = None;
                let mut apply_cond = |key: &str| {
                    if let Some(c) = tbl_style.tbl_cond.get(key) {
                        cell_para.merge(&c.para);
                        cell_char.merge(&c.ch);
                        if c.shade.is_some() {
                            cond_shade = c.shade;
                        }
                        if let Some(b) = &c.borders {
                            let target = cond_borders.get_or_insert_with(BorderSpec::default);
                            merge_borders(target, b);
                        }
                    }
                };
                if use_hband && r_idx > 0 {
                    if r_idx % 2 == 1 {
                        apply_cond("band1Horz");
                    } else {
                        apply_cond("band2Horz");
                    }
                }
                if use_first_col && c_idx == 0 {
                    apply_cond("firstCol");
                }
                if use_last_col && c_idx + col_span >= num_cols {
                    apply_cond("lastCol");
                }
                if use_last_row && r_idx + 1 >= num_rows {
                    apply_cond("lastRow");
                }
                if use_first_row && r_idx == 0 {
                    apply_cond("firstRow");
                }
                if let Some(cb) = cond_borders {
                    if !cb.left.kind.is_empty() {
                        left = cb.left;
                    }
                    if !cb.right.kind.is_empty() {
                        right = cb.right;
                    }
                    if !cb.top.kind.is_empty() {
                        top = cb.top;
                    }
                    if !cb.bottom.kind.is_empty() {
                        bottom = cb.bottom;
                    }
                }
                if let Some(cb) = tc_pr.and_then(|p| p.first("tcBorders")) {
                    let parsed = parse_borders(cb, &self.theme);
                    if cb.first("left").is_some() || cb.first("start").is_some() {
                        left = parsed.left;
                    }
                    if cb.first("right").is_some() || cb.first("end").is_some() {
                        right = parsed.right;
                    }
                    if cb.first("top").is_some() {
                        top = parsed.top;
                    }
                    if cb.first("bottom").is_some() {
                        bottom = parsed.bottom;
                    }
                }
                let shade = tc_pr
                    .and_then(|p| p.first("shd"))
                    .and_then(|n| parse_shade(n, &self.theme))
                    .or(cond_shade)
                    .or(tbl_shade);
                let bf_id = self.intern_border_fill(left, right, top, bottom, shade);
                let margins = tc_pr
                    .and_then(|p| p.first("tcMar"))
                    .map(parse_cell_margins)
                    .unwrap_or_else(|| default_margins.clone());
                let vert_align = tc_pr
                    .and_then(|p| p.first("vAlign"))
                    .and_then(|v| v.attr("val"))
                    .map(|v| match v {
                        "center" => "CENTER",
                        "bottom" => "BOTTOM",
                        _ => "TOP",
                    })
                    .unwrap_or("TOP")
                    .to_string();

                let inner_w = (cell_w - margins.left - margins.right).max(500.0);
                let prev_in_table = self.in_table;
                self.in_table = true;
                let paragraphs = self.parse_container_blocks_styled(
                    tc,
                    rels,
                    inner_w,
                    depth + 1,
                    Some(&cell_para),
                    Some(&cell_char),
                );
                self.in_table = prev_in_table;
                let idx = pending.len();
                pending.push(PendingCell {
                    row: r_idx,
                    col: c_idx,
                    col_span,
                    row_span: 1,
                    width: cell_w,
                    height: row_h,
                    border_fill_id: bf_id,
                    margins,
                    vert_align,
                    header: is_header,
                    paragraphs,
                });
                let starts_vmerge = vmerge.is_some_and(|vm| vm.attr("val") == Some("restart"));
                for slot in active_vmerge.iter_mut().take(c_idx + col_span).skip(c_idx) {
                    *slot = starts_vmerge.then_some(idx);
                }
                c_idx += col_span;
            }
        }

        let total_h: f64 = pending
            .iter()
            .filter(|c| c.col == 0)
            .map(|c| c.height)
            .sum::<f64>()
            .max(num_rows as f64 * 1200.0);
        let cells = pending
            .into_iter()
            .map(|c| Cell {
                col: c.col as i32,
                row: c.row as i32,
                col_span: c.col_span as i32,
                row_span: c.row_span as i32,
                width: c.width,
                height: c.height,
                border_fill_id: c.border_fill_id,
                margins: c.margins,
                vert_align: c.vert_align,
                has_margin: true,
                header: c.header,
                paragraphs: c.paragraphs,
                ..Cell::default()
            })
            .collect();

        let left_shift = f64::from(tbl_ind_twips) * TWIP_TO_HWPUNIT;
        let out_margins = if left_shift != 0.0 {
            Margins {
                left: left_shift,
                right: -left_shift.min(0.0),
                ..Margins::default()
            }
        } else {
            Margins::default()
        };
        Some(Table {
            rows: num_rows as i32,
            cols: num_cols as i32,
            width: total_w,
            height: total_h,
            pos: Pos {
                treat_as_char: true,
                ..Pos::default()
            },
            out_margins,
            border_fill_id: 1,
            cells,
            repeat_header,
            ..Table::default()
        })
    }
}

#[derive(Default)]
struct FieldState {
    in_result: bool,
    instr: String,
    emitted_auto: bool,
}

fn field_auto_num(instr: &str) -> Option<&'static str> {
    let head = instr.split_whitespace().next()?;
    if head.eq_ignore_ascii_case("PAGE") {
        Some("PAGE")
    } else if head.eq_ignore_ascii_case("NUMPAGES") || head.eq_ignore_ascii_case("SECTIONPAGES") {
        Some("TOTAL_PAGE")
    } else {
        None
    }
}

struct PageBorderSpec {
    borders: BorderSpec,
    text_border: &'static str,
}

struct SectionProps {
    page: Page,
    columns: i32,
    column_gap: f64,
    header_target: Option<String>,
    footer_target: Option<String>,
    hide_first_header: bool,
    hide_first_footer: bool,
    doc_grid_pitch: f64,
    doc_grid_explicit: bool,
    page_border: Option<PageBorderSpec>,
}

impl Default for SectionProps {
    fn default() -> Self {
        Self {
            page: docx_default_page(),
            columns: 1,
            column_gap: 1134.0,
            header_target: None,
            footer_target: None,
            hide_first_header: false,
            hide_first_footer: false,
            doc_grid_pitch: 0.0,
            doc_grid_explicit: false,
            page_border: None,
        }
    }
}

fn docx_default_page() -> Page {
    Page {
        width: 12240.0 * TWIP_TO_HWPUNIT,
        height: 15840.0 * TWIP_TO_HWPUNIT,
        margin_left: 1440.0 * TWIP_TO_HWPUNIT,
        margin_right: 1440.0 * TWIP_TO_HWPUNIT,
        margin_top: 1440.0 * TWIP_TO_HWPUNIT,
        margin_bottom: 1440.0 * TWIP_TO_HWPUNIT,
        header: 0.0,
        footer: 0.0,
        gutter: 0.0,
        landscape: false,
    }
}

pub fn parse(bytes: &[u8], options: &ParseOptions) -> Result<Parsed, Fatal> {
    if is_encrypted_ooxml_cfb(bytes) {
        return Err(Fatal::PasswordProtected);
    }
    let zip = MiniZip::new(bytes).ok_or(Fatal::NotHwp)?;
    let doc_path = if zip.read("word/document.xml").is_some() {
        "word/document.xml"
    } else if zip.read("word/document2.xml").is_some() {
        "word/document2.xml"
    } else {
        return Err(Fatal::NotHwp);
    };
    let doc_bytes = zip.read(doc_path).ok_or(Fatal::NotHwp)?;
    let root = parse_xml(&doc_bytes)
        .ok_or_else(|| Fatal::CorruptDocument("Invalid DOCX word/document.xml".into()))?;
    let body = root.first("body").ok_or(Fatal::NoReadableSection)?;

    let mut ctx = Context::new(&zip, usize::from(options.max_depth).min(32));
    let rels = ctx.read_rels(doc_path);
    ctx.load_settings();
    ctx.load_theme(&rels);
    ctx.load_styles();
    ctx.load_numbering();
    ctx.load_notes("word/footnotes.xml", false);
    ctx.load_notes("word/endnotes.xml", true);

    let final_sect = body
        .first("sectPr")
        .map(|sp| parse_sect_pr(sp, &rels, &ctx.theme))
        .unwrap_or_default();
    ctx.active_page = final_sect.page.clone();
    ctx.active_line_pitch = final_sect.doc_grid_pitch;
    ctx.active_grid_explicit = final_sect.doc_grid_explicit;
    let default_avail_w = body_width(&final_sect.page);

    let mut sections: Vec<(Vec<Paragraph>, SectionProps)> = Vec::new();
    let mut cur_paras: Vec<Paragraph> = Vec::new();

    for child in &body.children {
        match child.name.as_str() {
            "p" => {
                let (para, sect_break) =
                    ctx.parse_paragraph(child, &rels, default_avail_w, 0, None, None);
                cur_paras.push(para);
                if let Some(sp) = sect_break {
                    ctx.active_page = sp.page.clone();
                    ctx.active_line_pitch = sp.doc_grid_pitch;
                    ctx.active_grid_explicit = sp.doc_grid_explicit;
                    sections.push((std::mem::take(&mut cur_paras), sp));
                }
            }
            "tbl" => {
                if let Some(table) = ctx.parse_table(child, &rels, default_avail_w, 1) {
                    cur_paras.push(Paragraph {
                        para_pr_id: 0,
                        runs: vec![Run {
                            char_pr_id: 0,
                            items: vec![RunItem::Table(Box::new(table))],
                            supscript: false,
                        }],
                        ..Paragraph::default()
                    });
                }
            }
            "sdt" => {
                if let Some(content) = child.first("sdtContent") {
                    let blocks = ctx.parse_container_blocks(content, &rels, default_avail_w, 1);
                    cur_paras.extend(blocks);
                }
            }
            _ => {}
        }
    }
    if !cur_paras.is_empty() || sections.is_empty() {
        sections.push((cur_paras, final_sect));
    }

    for (mut paragraphs, sp) in sections {
        let header = sp
            .header_target
            .as_deref()
            .map(|p| ctx.parse_header_footer(p))
            .unwrap_or_default();
        let footer = sp
            .footer_target
            .as_deref()
            .map(|p| ctx.parse_header_footer(p))
            .unwrap_or_default();
        if paragraphs.is_empty() {
            paragraphs.push(Paragraph::default());
        }
        ctx.apply_contextual_spacing(&mut paragraphs);
        if (sp.hide_first_header || sp.hide_first_footer)
            && let Some(first) = paragraphs.first_mut()
        {
            first.runs.insert(
                0,
                Run {
                    char_pr_id: 0,
                    items: vec![RunItem::PageHiding {
                        header: sp.hide_first_header,
                        footer: sp.hide_first_footer,
                        page_num: false,
                    }],
                    supscript: false,
                },
            );
        }
        let col_def = (sp.columns > 1).then(|| ColumnDef {
            count: sp.columns,
            gap: sp.column_gap,
            ..ColumnDef::default()
        });
        if let Some(cols) = col_def
            && let Some(first) = paragraphs.first_mut()
        {
            first.columns = Some(cols);
        }
        let mut page_border_fills = Vec::new();
        if let Some(pb) = sp.page_border {
            let bf_id = ctx.intern_border_fill(
                pb.borders.left.clone(),
                pb.borders.right.clone(),
                pb.borders.top.clone(),
                pb.borders.bottom.clone(),
                None,
            );
            page_border_fills.push(PageBorderFill {
                kind: "BOTH".to_string(),
                border_fill_id: bf_id,
                text_border: pb.text_border.to_string(),
                header_inside: false,
                footer_inside: false,
                fill_area: "BORDER".to_string(),
                offsets: Margins {
                    left: f64::from(pb.borders.left.space_pt) * 100.0,
                    right: f64::from(pb.borders.right.space_pt) * 100.0,
                    top: f64::from(pb.borders.top.space_pt) * 100.0,
                    bottom: f64::from(pb.borders.bottom.space_pt) * 100.0,
                },
            });
        }
        ctx.document.sections.push(Section {
            page: sp.page,
            paragraphs,
            header,
            footer,
            columns: sp.columns,
            column_gap: sp.column_gap,
            page_border_fills,
            ..Section::default()
        });
    }

    ctx.document.sanitize_non_finite();
    let metadata = parse_core_props(&ctx);
    Ok(Parsed {
        document: ctx.document,
        warnings: ctx.warnings,
        info: DocumentInfo {
            version: Some("OOXML".to_string()),
            encrypted: false,
            distribution: false,
            metadata,
        },
    })
}

fn parse_core_props(ctx: &Context<'_>) -> Metadata {
    let Some(bytes) = ctx.read_part("docProps/core.xml") else {
        return Metadata::default();
    };
    let Some(root) = parse_xml(&bytes) else {
        return Metadata::default();
    };
    let get = |name: &str| root.first(name).and_then(|n| non_empty(&n.all_text()));
    Metadata {
        title: get("title"),
        subject: get("subject"),
        author: get("creator"),
        keywords: get("keywords"),
        comments: get("description"),
        last_author: get("lastModifiedBy"),
        created: get("created"),
        modified: get("modified"),
    }
}

fn parse_sect_pr(sp: &Node, rels: &BTreeMap<String, String>, theme: &Theme) -> SectionProps {
    let mut page = docx_default_page();
    let title_pg = sp.first("titlePg").is_some();
    let pick_ref = |tag: &str| -> (Option<String>, bool) {
        let mut first_ref = None;
        let mut default_ref = None;
        let mut fallback = None;
        for node in sp.all(tag) {
            let Some(rid) = node.attr("id") else {
                continue;
            };
            let Some(target) = rels.get(rid) else {
                continue;
            };
            match node.attr("type") {
                Some("first") => first_ref = Some(target.clone()),
                Some("default") => default_ref = Some(target.clone()),
                _ => {
                    if fallback.is_none() {
                        fallback = Some(target.clone());
                    }
                }
            }
        }
        if title_pg {
            if first_ref.is_some() {
                (first_ref, false)
            } else {
                (default_ref.or(fallback), true)
            }
        } else {
            (default_ref.or(fallback).or(first_ref), false)
        }
    };
    let (header_target, hide_first_header) = pick_ref("headerReference");
    let (footer_target, hide_first_footer) = pick_ref("footerReference");
    if let Some(sz) = sp.first("pgSz") {
        if let Some(w) = sz.attr("w").and_then(|v| v.parse::<f64>().ok())
            && w >= 1000.0
        {
            page.width = w * TWIP_TO_HWPUNIT;
        }
        if let Some(h) = sz.attr("h").and_then(|v| v.parse::<f64>().ok())
            && h >= 1000.0
        {
            page.height = h * TWIP_TO_HWPUNIT;
        }
        page.landscape = sz.attr("orient") == Some("landscape");
        if page.landscape && page.width < page.height {
            std::mem::swap(&mut page.width, &mut page.height);
        }
    }
    if let Some(mar) = sp.first("pgMar") {
        let twip = |k: &str| {
            mar.attr(k)
                .and_then(|v| v.parse::<f64>().ok())
                .map(|v| (v.max(0.0)) * TWIP_TO_HWPUNIT)
        };
        if let Some(v) = twip("left") {
            page.margin_left = v;
        }
        if let Some(v) = twip("right") {
            page.margin_right = v;
        }
        if let Some(v) = twip("top") {
            page.margin_top = v;
        }
        if let Some(v) = twip("bottom") {
            page.margin_bottom = v;
        }
        if header_target.is_some()
            && let Some(v) = twip("header")
        {
            let orig_top = page.margin_top;
            page.margin_top = v.min(orig_top);
            page.header = (orig_top - page.margin_top).max(0.0);
        }
        if footer_target.is_some()
            && let Some(v) = twip("footer")
        {
            let orig_bot = page.margin_bottom;
            page.margin_bottom = v.min(orig_bot);
            page.footer = (orig_bot - page.margin_bottom).max(0.0);
        }
        if let Some(v) = twip("gutter") {
            page.gutter = v;
        }
    }
    let mut columns = 1i32;
    let mut column_gap = 1134.0;
    if let Some(cols) = sp.first("cols") {
        if let Some(n) = cols.attr("num").and_then(|v| v.parse::<i32>().ok()) {
            columns = n.clamp(1, 8);
        }
        if let Some(space) = cols.attr("space").and_then(|v| v.parse::<f64>().ok()) {
            column_gap = (space * TWIP_TO_HWPUNIT).clamp(0.0, 10000.0);
        }
    }
    let doc_grid = sp.first("docGrid");
    let doc_grid_pitch = doc_grid
        .and_then(|g| g.attr("linePitch"))
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|&v| v > 0.0)
        .map_or(0.0, |v| (v * TWIP_TO_HWPUNIT).clamp(600.0, 6000.0));
    let doc_grid_explicit = matches!(
        doc_grid.and_then(|g| g.attr("type")),
        Some("lines" | "linesAndChars")
    );
    let page_border = sp.first("pgBorders").and_then(|pg_bdr| {
        let borders = parse_borders(pg_bdr, theme);
        let visible = |e: &BorderEdge| !e.kind.is_empty() && e.kind != "NONE";
        if !(visible(&borders.left)
            || visible(&borders.right)
            || visible(&borders.top)
            || visible(&borders.bottom))
        {
            return None;
        }
        let text_border = if pg_bdr.attr("offsetFrom") == Some("page") {
            "PAPER"
        } else {
            "CONTENT"
        };
        Some(PageBorderSpec {
            borders,
            text_border,
        })
    });
    SectionProps {
        page,
        columns,
        column_gap,
        header_target,
        footer_target,
        hide_first_header,
        hide_first_footer,
        doc_grid_pitch,
        doc_grid_explicit,
        page_border,
    }
}

fn body_width(page: &Page) -> f64 {
    (page.width - page.margin_left - page.margin_right - page.gutter).max(10000.0)
}

fn parse_anchor_pos(anchor: &Node, page: &Page) -> (Pos, Margins) {
    let emu = |attr: &str| {
        anchor
            .attr(attr)
            .and_then(|v| v.parse::<f64>().ok())
            .map_or(0.0, |v| (v * EMU_TO_HWPUNIT).max(0.0))
    };
    let out_margins = Margins {
        left: emu("distL"),
        right: emu("distR"),
        top: emu("distT"),
        bottom: emu("distB"),
    };
    let behind = anchor.attr("behindDoc") == Some("1");
    let allow_overlap = anchor.attr("allowOverlap") != Some("0");
    let text_wrap = if anchor.first("wrapTopAndBottom").is_some() {
        "TOP_AND_BOTTOM"
    } else if anchor.first("wrapSquare").is_some()
        || anchor.first("wrapTight").is_some()
        || anchor.first("wrapThrough").is_some()
    {
        "SQUARE"
    } else if behind {
        "BEHIND_TEXT"
    } else {
        "IN_FRONT_OF_TEXT"
    }
    .to_string();
    let out_margins = if matches!(text_wrap.as_str(), "BEHIND_TEXT" | "IN_FRONT_OF_TEXT") {
        Margins::default()
    } else {
        out_margins
    };

    let find_pos_node = |tag: &str| -> Option<&Node> {
        if let Some(direct) = anchor.first(tag) {
            return Some(direct);
        }
        for ac in anchor.all("AlternateContent") {
            if let Some(fb) = ac.first("Fallback").and_then(|f| f.first(tag)) {
                return Some(fb);
            }
            if let Some(ch) = ac.first("Choice").and_then(|c| c.first(tag)) {
                return Some(ch);
            }
        }
        None
    };

    let mut horz_rel_to = "COLUMN".to_string();
    let mut horz_align = "LEFT".to_string();
    let mut horz_offset = 0.0;
    if let Some(ph) = find_pos_node("positionH") {
        horz_rel_to = match ph.attr("relativeFrom") {
            Some("page") => "PAPER",
            Some("margin") => "PAGE",
            Some("column" | "character") => "COLUMN",
            _ => "COLUMN",
        }
        .to_string();
        if let Some(off) = ph
            .first("posOffset")
            .and_then(|n| n.all_text().trim().parse::<f64>().ok())
        {
            horz_offset = off * EMU_TO_HWPUNIT;
        } else if let Some(pct) = ph
            .first("pctPosHOffset")
            .and_then(|n| n.all_text().trim().parse::<f64>().ok())
        {
            horz_offset = page.width * (pct / 100_000.0);
        } else if let Some(al) = ph.first("align").map(|n| n.all_text()) {
            horz_align = match al.trim() {
                "center" => "CENTER",
                "right" => "RIGHT",
                _ => "LEFT",
            }
            .to_string();
        }
    }

    let mut vert_rel_to = "PARA".to_string();
    let mut vert_align = "TOP".to_string();
    let mut vert_offset = 0.0;
    if let Some(pv) = find_pos_node("positionV") {
        vert_rel_to = match pv.attr("relativeFrom") {
            Some("page") => "PAPER",
            Some("margin" | "topMargin") => "PAGE",
            _ => "PARA",
        }
        .to_string();
        if let Some(off) = pv
            .first("posOffset")
            .and_then(|n| n.all_text().trim().parse::<f64>().ok())
        {
            vert_offset = off * EMU_TO_HWPUNIT;
        } else if let Some(pct) = pv
            .first("pctPosVOffset")
            .and_then(|n| n.all_text().trim().parse::<f64>().ok())
        {
            vert_offset = page.height * (pct / 100_000.0);
        } else if let Some(al) = pv.first("align").map(|n| n.all_text()) {
            vert_align = match al.trim() {
                "center" => "CENTER",
                "bottom" => "BOTTOM",
                _ => "TOP",
            }
            .to_string();
        }
    }

    (
        Pos {
            treat_as_char: false,
            vert_rel_to,
            horz_rel_to,
            vert_align,
            horz_align,
            vert_offset,
            horz_offset,
            flow_with_text: true,
            allow_overlap,
            text_wrap,
            ..Pos::default()
        },
        out_margins,
    )
}

fn parse_drawing_ln(
    ln: Option<&Node>,
    style: Option<&Node>,
    theme: &Theme,
    is_line: bool,
) -> (String, f64, u32) {
    if let Some(ln) = ln {
        if ln.first("noFill").is_some() {
            return ("NONE".to_string(), 0.0, 0);
        }
        let width_mm = ln
            .attr("w")
            .and_then(|v| v.parse::<f64>().ok())
            .map_or(0.25, |emu| (emu / 36_000.0).clamp(0.1, 10.0));
        let color = ln
            .first("solidFill")
            .and_then(|sf| theme.resolve_a_color(sf))
            .or_else(|| {
                style
                    .and_then(|s| s.first("lnRef"))
                    .and_then(|lr| theme.resolve_a_color(lr))
            });
        if let Some(c) = color {
            let kind = match ln.first("prstDash").and_then(|d| d.attr("val")) {
                Some("dot" | "sysDot") => "DOT",
                Some("dash" | "lgDash" | "sysDash") => "DASH",
                _ => "SOLID",
            };
            return (kind.to_string(), width_mm, c);
        }
        if is_line {
            return ("SOLID".to_string(), width_mm, 0);
        }
        return ("NONE".to_string(), 0.0, 0);
    }
    if is_line
        && let Some(lr) = style.and_then(|s| s.first("lnRef"))
        && lr.attr("idx") != Some("0")
    {
        let c = theme.resolve_a_color(lr).unwrap_or(0);
        return ("SOLID".to_string(), 0.25, c);
    }
    ("NONE".to_string(), 0.0, 0)
}

fn parse_rpr(rpr: &Node, theme: &Theme) -> ResolvedChar {
    let mut out = ResolvedChar::default();
    if let Some(fonts) = rpr.first("rFonts") {
        if let Some(ea) = fonts.attr("eastAsia").filter(|s| !s.is_empty()) {
            out.font_east = Some(ea.to_string());
        } else if let Some(th) = fonts
            .attr("eastAsiaTheme")
            .and_then(|k| theme.resolve_theme_font(k))
        {
            out.font_east = Some(th);
        }
        if let Some(lat) = fonts
            .attr("ascii")
            .or_else(|| fonts.attr("hAnsi"))
            .filter(|s| !s.is_empty())
        {
            out.font_latin = Some(lat.to_string());
        } else if let Some(th) = fonts
            .attr("asciiTheme")
            .or_else(|| fonts.attr("hAnsiTheme"))
            .and_then(|k| theme.resolve_theme_font(k))
        {
            out.font_latin = Some(th);
        }
    }
    if let Some(sz) = rpr
        .first("sz")
        .and_then(|n| n.attr("val"))
        .and_then(|v| v.parse::<i32>().ok())
    {
        out.half_pt = Some(sz);
    }
    if let Some(b) = rpr.first("b") {
        out.bold = Some(toggle_val(b));
    }
    if let Some(i) = rpr.first("i") {
        out.italic = Some(toggle_val(i));
    }
    if let Some(u) = rpr.first("u") {
        out.underline = Some(u.attr("val").is_none_or(|v| v != "none"));
    }
    if let Some(s) = rpr.first("strike").or_else(|| rpr.first("dstrike")) {
        out.strike = Some(toggle_val(s));
    }
    if let Some(c) = rpr.first("caps") {
        out.caps = Some(toggle_val(c));
    }
    if let Some(w) = rpr
        .first("w")
        .and_then(|n| n.attr("val"))
        .and_then(|v| v.parse::<i32>().ok())
    {
        out.ratio = Some(w);
    }
    if let Some(sp) = rpr
        .first("spacing")
        .and_then(|n| n.attr("val"))
        .and_then(|v| v.parse::<i32>().ok())
    {
        out.spacing = Some(sp);
    }
    if let Some(color_node) = rpr.first("color")
        && let Some(color) =
            theme.resolve_w_color(color_node, "val", "themeColor", "themeTint", "themeShade")
    {
        out.color = Some(color);
    }
    if let Some(hl) = rpr
        .first("highlight")
        .and_then(|n| n.attr("val"))
        .and_then(highlight_color)
    {
        out.shade = Some(hl);
    } else if let Some(shd) = rpr.first("shd").and_then(|n| parse_shade(n, theme)) {
        out.shade = Some(shd);
    }
    if let Some(va) = rpr.first("vertAlign").and_then(|n| n.attr("val")) {
        match va {
            "superscript" => {
                out.sup = Some(true);
                out.sub = Some(false);
            }
            "subscript" => {
                out.sub = Some(true);
                out.sup = Some(false);
            }
            _ => {
                out.sup = Some(false);
                out.sub = Some(false);
            }
        }
    }
    out
}

fn parse_ppr(ppr: &Node, theme: &Theme) -> ResolvedPara {
    let mut out = ResolvedPara::default();
    if let Some(jc) = ppr.first("jc").and_then(|n| n.attr("val")) {
        out.align = Some(
            match jc {
                "center" => "CENTER",
                "right" | "end" => "RIGHT",
                "both" | "distribute" => "JUSTIFY",
                _ => "LEFT",
            }
            .to_string(),
        );
    }
    if let Some(ind) = ppr.first("ind") {
        if let Some(v) = ind
            .attr("left")
            .or_else(|| ind.attr("start"))
            .and_then(|s| s.parse::<i32>().ok())
        {
            out.left = Some(v);
        }
        if let Some(v) = ind
            .attr("right")
            .or_else(|| ind.attr("end"))
            .and_then(|s| s.parse::<i32>().ok())
        {
            out.right = Some(v);
        }
        if let Some(v) = ind.attr("firstLine").and_then(|s| s.parse::<i32>().ok()) {
            out.indent = Some(v);
        } else if let Some(v) = ind.attr("hanging").and_then(|s| s.parse::<i32>().ok()) {
            out.indent = Some(-v);
        }
    }
    if let Some(sp) = ppr.first("spacing") {
        if let Some(v) = sp.attr("before").and_then(|s| s.parse::<i32>().ok()) {
            out.before = Some(v);
        }
        if let Some(v) = sp.attr("after").and_then(|s| s.parse::<i32>().ok()) {
            out.after = Some(v);
        }
        if let Some(v) = sp.attr("line").and_then(|s| s.parse::<i32>().ok()) {
            out.line = Some(v);
        }
        if let Some(r) = sp.attr("lineRule") {
            out.line_rule = Some(r.to_string());
        }
    }
    if let Some(tabs) = ppr.first("tabs") {
        for tab in tabs.all("tab") {
            let val = tab.attr("val").unwrap_or("left");
            if val == "clear" {
                continue;
            }
            let Some(pos) = tab.attr("pos").and_then(|v| v.parse::<i32>().ok()) else {
                continue;
            };
            let kind = match val {
                "center" => "CENTER",
                "right" => "RIGHT",
                "decimal" => "DECIMAL",
                _ => "LEFT",
            };
            let leader = match tab.attr("leader") {
                Some("dot") => "DOT",
                Some("hyphen") => "DASH",
                Some("underscore") => "SOLID",
                _ => "NONE",
            };
            out.tabs.push(TabSpec {
                pos_twips: pos,
                kind: kind.to_string(),
                leader: leader.to_string(),
            });
        }
    }
    if let Some(pb) = ppr.first("pageBreakBefore") {
        out.page_break_before = Some(toggle_val(pb));
    }
    if let Some(kn) = ppr.first("keepNext") {
        out.keep_next = Some(toggle_val(kn));
    }
    if let Some(kl) = ppr.first("keepLines") {
        out.keep_lines = Some(toggle_val(kl));
    }
    if let Some(lvl) = ppr
        .first("outlineLvl")
        .and_then(|n| n.attr("val"))
        .and_then(|v| v.parse::<i32>().ok())
    {
        out.outline_lvl = Some(lvl);
    }
    if let Some(cs) = ppr.first("contextualSpacing") {
        out.contextual_spacing = Some(toggle_val(cs));
    }
    if let Some(sg) = ppr.first("snapToGrid") {
        out.snap_to_grid = Some(toggle_val(sg));
    }
    if let Some(np) = ppr.first("numPr") {
        out.num_id = np
            .first("numId")
            .and_then(|n| n.attr("val"))
            .and_then(|v| v.parse::<i32>().ok());
        out.ilvl = np
            .first("ilvl")
            .and_then(|n| n.attr("val"))
            .and_then(|v| v.parse::<i32>().ok());
    }
    if let Some(shd) = ppr.first("shd").and_then(|n| parse_shade(n, theme)) {
        out.shade = Some(shd);
    }
    if let Some(pbdr) = ppr.first("pBdr") {
        out.borders = Some(parse_borders(pbdr, theme));
    }
    out
}

fn toggle_val(node: &Node) -> bool {
    !matches!(node.attr("val"), Some("0" | "false" | "off"))
}

fn parse_shade(shd: &Node, theme: &Theme) -> Option<u32> {
    if matches!(shd.attr("val"), Some("nil")) {
        return None;
    }
    theme.resolve_w_color(shd, "fill", "themeFill", "themeFillTint", "themeFillShade")
}

fn highlight_color(name: &str) -> Option<u32> {
    match name {
        "yellow" => Some(0xFFFF00),
        "green" => Some(0x00FF00),
        "cyan" => Some(0x00FFFF),
        "magenta" => Some(0xFF00FF),
        "blue" => Some(0x0000FF),
        "red" => Some(0xFF0000),
        "darkBlue" => Some(0x000080),
        "darkCyan" => Some(0x008080),
        "darkGreen" => Some(0x008000),
        "darkMagenta" => Some(0x800080),
        "darkRed" => Some(0x800000),
        "darkYellow" => Some(0x808000),
        "darkGray" => Some(0x808080),
        "lightGray" => Some(0xC0C0C0),
        "black" => Some(0x000000),
        _ => None,
    }
}

fn parse_border_edge(node: Option<&Node>, theme: &Theme) -> BorderEdge {
    let Some(n) = node else {
        return BorderEdge {
            kind: String::new(),
            width_eighths: 0,
            color: 0,
            space_pt: 0,
        };
    };
    let val = n.attr("val").unwrap_or("none");
    let kind = match val {
        "none" | "nil" => "NONE",
        "dotted" => "DOT",
        "dashed" | "dashSmallGap" => "DASH",
        "double" => "DOUBLE_SLIM",
        _ => "SOLID",
    };
    let width_eighths = n
        .attr("sz")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(4);
    let color = theme
        .resolve_w_color(n, "color", "themeColor", "themeTint", "themeShade")
        .or_else(|| n.attr("color").and_then(parse_hex6))
        .unwrap_or(0);
    let space_pt = n
        .attr("space")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(0);
    BorderEdge {
        kind: kind.to_string(),
        width_eighths,
        color,
        space_pt,
    }
}

fn parse_borders(node: &Node, theme: &Theme) -> BorderSpec {
    BorderSpec {
        left: parse_border_edge(node.first("left").or_else(|| node.first("start")), theme),
        right: parse_border_edge(node.first("right").or_else(|| node.first("end")), theme),
        top: parse_border_edge(node.first("top"), theme),
        bottom: parse_border_edge(node.first("bottom"), theme),
        inside_h: node
            .first("insideH")
            .map(|n| parse_border_edge(Some(n), theme)),
        inside_v: node
            .first("insideV")
            .map(|n| parse_border_edge(Some(n), theme)),
    }
}

fn merge_borders(base: &mut BorderSpec, over: &BorderSpec) {
    if !over.left.kind.is_empty() {
        base.left = over.left.clone();
    }
    if !over.right.kind.is_empty() {
        base.right = over.right.clone();
    }
    if !over.top.kind.is_empty() {
        base.top = over.top.clone();
    }
    if !over.bottom.kind.is_empty() {
        base.bottom = over.bottom.clone();
    }
    if over.inside_h.is_some() {
        base.inside_h = over.inside_h.clone();
    }
    if over.inside_v.is_some() {
        base.inside_v = over.inside_v.clone();
    }
}

fn to_model_border(edge: &BorderEdge) -> Border {
    if edge.kind == "NONE" || edge.kind.is_empty() {
        return Border::default();
    }
    let pt = f64::from(edge.width_eighths.max(1)) / 8.0;
    let mm = (pt * 25.4 / 72.0).clamp(0.1, 5.0);
    Border {
        border_type: edge.kind.clone(),
        width: mm,
        color: edge.color,
    }
}

fn parse_cell_margins(node: &Node) -> Margins {
    let read = |a: &str, b: &str, default: f64| {
        node.first(a)
            .or_else(|| node.first(b))
            .and_then(|n| n.attr("w"))
            .and_then(|v| v.parse::<f64>().ok())
            .map_or(default, |v| (v.max(0.0) * TWIP_TO_HWPUNIT).min(3000.0))
    };
    Margins {
        left: read("left", "start", 540.0),
        right: read("right", "end", 540.0),
        top: read("top", "top", 100.0),
        bottom: read("bottom", "bottom", 100.0),
    }
}

fn heading_level_from_name(name: &str) -> Option<i32> {
    let lower = name.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("heading ")
        .or_else(|| lower.strip_prefix("heading"))
        .or_else(|| lower.strip_prefix("제목 "))?;
    let n = rest.trim().parse::<i32>().ok()?;
    (1..=9).contains(&n).then_some(n - 1)
}

fn format_num(n: i32, fmt: &str) -> String {
    match fmt {
        "lowerLetter" => letter_num(n, false),
        "upperLetter" => letter_num(n, true),
        "lowerRoman" => roman_num(n).to_ascii_lowercase(),
        "upperRoman" => roman_num(n),
        "ganada" | "chosung" => {
            const K: [char; 14] = [
                '가', '나', '다', '라', '마', '바', '사', '아', '자', '차', '카', '타', '파', '하',
            ];
            K.get((n.max(1) - 1) as usize % K.len())
                .map_or_else(|| n.to_string(), |c| c.to_string())
        }
        _ => n.to_string(),
    }
}

fn letter_num(n: i32, upper: bool) -> String {
    let idx = (n.max(1) - 1) as u32 % 26;
    let base = if upper { b'A' } else { b'a' };
    char::from(base + idx as u8).to_string()
}

fn roman_num(mut n: i32) -> String {
    if n <= 0 || n > 3999 {
        return n.to_string();
    }
    let mut out = String::new();
    for (val, sym) in [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ] {
        while n >= val {
            out.push_str(sym);
            n -= val;
        }
    }
    out
}

fn push_run_item(runs: &mut Vec<Run>, char_pr_id: i32, item: RunItem) {
    if let Some(last) = runs.last_mut().filter(|r| r.char_pr_id == char_pr_id) {
        if let (Some(RunItem::Text(prev)), RunItem::Text(next)) = (last.items.last_mut(), &item) {
            prev.push_str(next);
            return;
        }
        last.items.push(item);
        return;
    }
    runs.push(Run {
        char_pr_id,
        items: vec![item],
        supscript: false,
    });
}

fn rels_path_for(part_path: &str) -> String {
    match part_path.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part_path}.rels"),
    }
}

fn resolve_rel_target(part_path: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_string();
    }
    let mut parts: Vec<&str> = match part_path.rsplit_once('/') {
        Some((dir, _)) => dir.split('/').filter(|s| !s.is_empty()).collect(),
        None => Vec::new(),
    };
    for seg in target.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchor_wrap_none_clears_out_margins_and_reads_alternate_pos() {
        let xml = br#"<wp:anchor xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
            xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"
            xmlns:wp14="http://schemas.microsoft.com/office/word/2010/wordprocessingDrawing"
            distL="365760" distR="365760" behindDoc="1">
            <mc:AlternateContent>
                <mc:Choice Requires="wp14"><wp:positionH relativeFrom="page"><wp14:pctPosHOffset>34000</wp14:pctPosHOffset></wp:positionH></mc:Choice>
                <mc:Fallback><wp:positionH relativeFrom="page"><wp:posOffset>2642235</wp:posOffset></wp:positionH></mc:Fallback>
            </mc:AlternateContent>
            <wp:positionV relativeFrom="page"><wp:align>center</wp:align></wp:positionV>
            <wp:wrapNone/>
        </wp:anchor>"#;
        let node = parse_xml(xml).unwrap();
        let page = docx_default_page();
        let (pos, margins) = parse_anchor_pos(&node, &page);
        assert_eq!(pos.text_wrap, "BEHIND_TEXT");
        assert_eq!(pos.horz_rel_to, "PAPER");
        assert_eq!(pos.vert_align, "CENTER");
        assert!((pos.horz_offset - 2642235.0 * EMU_TO_HWPUNIT).abs() < 1.0);
        assert_eq!(margins.left, 0.0);
        assert_eq!(margins.right, 0.0);
    }

    #[test]
    fn sect_pr_parses_title_pg_and_doc_grid_pitch() {
        let xml = br#"<w:sectPr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
            <w:footerReference w:type="default" r:id="rId1"/>
            <w:pgSz w:w="12240" w:h="15840"/>
            <w:pgMar w:top="1440" w:bottom="1440" w:left="1440" w:right="1440" w:header="720" w:footer="720"/>
            <w:titlePg/>
            <w:docGrid w:linePitch="360"/>
        </w:sectPr>"#;
        let node = parse_xml(xml).unwrap();
        let mut rels = BTreeMap::new();
        rels.insert("rId1".to_string(), "word/footer1.xml".to_string());
        let sp = parse_sect_pr(&node, &rels, &Theme::default());
        assert!(sp.hide_first_footer);
        assert_eq!(sp.doc_grid_pitch, 1800.0);
        assert!(!sp.doc_grid_explicit);
    }

    fn stored_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for &(name, data) in entries {
            let offset = out.len() as u32;
            let nlen = name.len() as u16;
            let dlen = data.len() as u32;
            out.extend(0x0403_4b50u32.to_le_bytes());
            out.extend(20u16.to_le_bytes());
            out.extend(0u16.to_le_bytes());
            out.extend(0u16.to_le_bytes());
            out.extend(0u32.to_le_bytes());
            out.extend(0u32.to_le_bytes());
            out.extend(dlen.to_le_bytes());
            out.extend(dlen.to_le_bytes());
            out.extend(nlen.to_le_bytes());
            out.extend(0u16.to_le_bytes());
            out.extend(name.as_bytes());
            out.extend(data);

            central.extend(0x0201_4b50u32.to_le_bytes());
            central.extend(20u16.to_le_bytes());
            central.extend(20u16.to_le_bytes());
            central.extend(0u16.to_le_bytes());
            central.extend(0u16.to_le_bytes());
            central.extend(0u32.to_le_bytes());
            central.extend(0u32.to_le_bytes());
            central.extend(dlen.to_le_bytes());
            central.extend(dlen.to_le_bytes());
            central.extend(nlen.to_le_bytes());
            central.extend(0u16.to_le_bytes());
            central.extend(0u16.to_le_bytes());
            central.extend(0u16.to_le_bytes());
            central.extend(0u16.to_le_bytes());
            central.extend(0u32.to_le_bytes());
            central.extend(offset.to_le_bytes());
            central.extend(name.as_bytes());
        }
        let cd_off = out.len() as u32;
        let cd_len = central.len() as u32;
        out.extend(central);
        out.extend(0x0605_4b50u32.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out.extend((entries.len() as u16).to_le_bytes());
        out.extend((entries.len() as u16).to_le_bytes());
        out.extend(cd_len.to_le_bytes());
        out.extend(cd_off.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out
    }

    #[test]
    fn ppr_rpr_isolated_negative_tbl_ind_and_auto_table_widths() {
        let doc_xml = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:pPr><w:rPr><w:b/><w:color w:val="FF0000"/></w:rPr></w:pPr><w:r><w:t>Plain</w:t></w:r></w:p>
            <w:p><w:r><w:rPr><w:sz w:val="42"/></w:rPr><w:t>BigTitle</w:t></w:r></w:p>
            <w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:tblInd w:w="-289" w:type="dxa"/></w:tblPr>
                <w:tblGrid><w:gridCol w:w="4500"/><w:gridCol w:w="4500"/></w:tblGrid>
                <w:tr>
                    <w:tc><w:p><w:r><w:t>Key</w:t></w:r></w:p></w:tc>
                    <w:tc><w:p><w:r><w:t>A much longer description column value that should receive wider autofit share</w:t></w:r></w:p></w:tc>
                </w:tr>
            </w:tbl>
            <w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:bottom="1440" w:left="1440" w:right="1440"/><w:docGrid w:type="lines" w:linePitch="360"/></w:sectPr>
        </w:body></w:document>"#;
        let bytes = stored_zip(&[("word/document.xml", doc_xml)]);
        let parsed = parse(&bytes, &ParseOptions::default()).unwrap();
        let paras = &parsed.document.sections[0].paragraphs;
        let plain_cp = &parsed.document.char_prs[paras[0].runs[0].char_pr_id as usize];
        assert!(!plain_cp.bold);
        assert_ne!(plain_cp.text_color, 0xFF0000);
        let small_pp = &parsed.document.para_prs[paras[0].para_pr_id as usize];
        assert_eq!(small_pp.line_spacing_type, "AT_LEAST");
        let big_pp = &parsed.document.para_prs[paras[1].para_pr_id as usize];
        assert_eq!(big_pp.line_spacing_type, "PERCENT");
        let tbl = paras[2]
            .runs
            .iter()
            .flat_map(|r| &r.items)
            .find_map(|i| match i {
                RunItem::Table(t) => Some(t),
                _ => None,
            })
            .expect("table");
        assert!((tbl.out_margins.left + 289.0 * TWIP_TO_HWPUNIT).abs() < 1.0);
        assert!((tbl.out_margins.right - 289.0 * TWIP_TO_HWPUNIT).abs() < 1.0);
        assert!(tbl.cells[1].width > tbl.cells[0].width * 2.0);
    }

    #[test]
    fn p_bdr_space_sets_border_offsets_and_explicit_tc_w_overrides_equal_grid() {
        let doc_xml = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:pPr><w:pBdr><w:bottom w:val="single" w:sz="8" w:space="4" w:color="2E5E8C"/></w:pBdr></w:pPr><w:r><w:t>Rule</w:t></w:r></w:p>
            <w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr>
                <w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid>
                <w:tr>
                    <w:tc><w:tcPr><w:tcW w:w="1800" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc>
                    <w:tc><w:tcPr><w:tcW w:w="3600" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc>
                    <w:tc><w:tcPr><w:tcW w:w="3800" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>C</w:t></w:r></w:p></w:tc>
                </w:tr>
            </w:tbl>
            <w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:bottom="1440" w:left="1440" w:right="1440"/></w:sectPr>
        </w:body></w:document>"#;
        let bytes = stored_zip(&[("word/document.xml", doc_xml)]);
        let parsed = parse(&bytes, &ParseOptions::default()).unwrap();
        let paras = &parsed.document.sections[0].paragraphs;
        let pp = &parsed.document.para_prs[paras[0].para_pr_id as usize];
        assert_eq!(pp.border_offsets.bottom, 400.0);
        let tbl = paras[1]
            .runs
            .iter()
            .flat_map(|r| &r.items)
            .find_map(|i| match i {
                RunItem::Table(t) => Some(t),
                _ => None,
            })
            .expect("table");
        assert!(tbl.cells[0].width < tbl.cells[1].width);
        assert!(tbl.cells[1].width < tbl.cells[2].width);
        let cell_pp = &parsed.document.para_prs[tbl.cells[0].paragraphs[0].para_pr_id as usize];
        assert_eq!(cell_pp.line_spacing_type, "AT_LEAST");
    }

    #[test]
    fn parses_omml_equations_image_crop_page_borders_and_page_count_fields() {
        let png = [
            0x89u8, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x26, 0x93, 0x09, 0x29, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
            0x42, 0x60, 0x82,
        ];
        let rels_xml = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rIdImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/pic.png"/>
        </Relationships>"#;
        let doc_xml = r#"<w:document
            xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
            xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"
            xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
            xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
            xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">
          <w:body>
            <w:p>
              <m:oMath>
                <m:r><m:t>x=</m:t></m:r>
                <m:f>
                  <m:num><m:r><m:t>-b±</m:t></m:r><m:rad><m:e><m:sSup><m:e><m:r><m:t>b</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup><m:r><m:t>-4ac</m:t></m:r></m:e></m:rad></m:num>
                  <m:den><m:r><m:t>2a</m:t></m:r></m:den>
                </m:f>
              </m:oMath>
            </w:p>
            <w:p>
              <w:r><w:drawing><wp:inline><wp:extent cx="914400" cy="914400"/>
                <a:graphic><a:graphicData><pic:pic><pic:blipFill>
                  <a:blip r:embed="rIdImg"/>
                  <a:srcRect l="10000" t="20000" r="15000" b="5000"/>
                </pic:blipFill></pic:pic></a:graphicData></a:graphic>
              </wp:inline></w:drawing></w:r>
            </w:p>
            <w:p>
              <w:r><w:fldChar w:fldCharType="begin"/></w:r>
              <w:r><w:instrText> PAGE </w:instrText></w:r>
              <w:r><w:fldChar w:fldCharType="separate"/></w:r>
              <w:r><w:t>1</w:t></w:r>
              <w:r><w:fldChar w:fldCharType="end"/></w:r>
              <w:r><w:t> / </w:t></w:r>
              <w:fldSimple w:instr=" NUMPAGES "><w:r><w:t>5</w:t></w:r></w:fldSimple>
            </w:p>
            <w:sectPr>
              <w:pgSz w:w="11906" w:h="16838"/>
              <w:pgMar w:top="1440" w:bottom="1440" w:left="1440" w:right="1440"/>
              <w:pgBorders w:offsetFrom="page">
                <w:top w:val="single" w:sz="12" w:space="24" w:color="112233"/>
                <w:bottom w:val="double" w:sz="8" w:space="24" w:color="112233"/>
                <w:left w:val="single" w:sz="12" w:space="24" w:color="112233"/>
                <w:right w:val="single" w:sz="12" w:space="24" w:color="112233"/>
              </w:pgBorders>
            </w:sectPr>
          </w:body>
        </w:document>"#.as_bytes();
        let bytes = stored_zip(&[
            ("word/document.xml", doc_xml),
            ("word/_rels/document.xml.rels", rels_xml),
            ("word/media/pic.png", &png),
        ]);
        let parsed = parse(&bytes, &ParseOptions::default()).unwrap();
        let sec = &parsed.document.sections[0];

        let eq = sec.paragraphs[0]
            .runs
            .iter()
            .flat_map(|r| &r.items)
            .find_map(|i| match i {
                RunItem::Shape(s) => s.equation.as_ref(),
                _ => None,
            })
            .expect("omml equation");
        assert!(eq.script.contains("over"), "{}", eq.script);
        assert!(eq.script.contains("sqrt"), "{}", eq.script);
        assert!(eq.script.contains("pm"), "{}", eq.script);

        let pic = sec.paragraphs[1]
            .runs
            .iter()
            .flat_map(|r| &r.items)
            .find_map(|i| match i {
                RunItem::Picture(p) => Some(p),
                _ => None,
            })
            .expect("cropped picture");
        assert_eq!(pic.orig_width, 100_000.0);
        assert_eq!(pic.crop_left, 10_000.0);
        assert_eq!(pic.crop_top, 20_000.0);
        assert_eq!(pic.crop_right, 15_000.0);
        assert_eq!(pic.crop_bottom, 5_000.0);

        let field_items: Vec<&RunItem> = sec.paragraphs[2]
            .runs
            .iter()
            .flat_map(|r| &r.items)
            .collect();
        assert!(
            field_items
                .iter()
                .any(|i| matches!(i, RunItem::AutoNum(k) if k == "PAGE"))
        );
        assert!(
            field_items
                .iter()
                .any(|i| matches!(i, RunItem::AutoNum(k) if k == "TOTAL_PAGE"))
        );
        assert!(
            !field_items
                .iter()
                .any(|i| matches!(i, RunItem::Text(t) if t == "1" || t == "5"))
        );

        assert_eq!(sec.page_border_fills.len(), 1);
        let pbf = &sec.page_border_fills[0];
        assert_eq!(pbf.text_border, "PAPER");
        assert_eq!(pbf.offsets.top, 2400.0);
        let bf = parsed
            .document
            .border_fills
            .iter()
            .find(|b| b.id == pbf.border_fill_id)
            .expect("page border fill");
        assert_eq!(bf.top.border_type, "SOLID");
        assert_eq!(bf.top.color, 0x112233);
        assert_eq!(bf.bottom.border_type, "DOUBLE_SLIM");
    }
}

#![forbid(unsafe_code)]

use encoding_rs::{
    Encoding, BIG5, EUC_KR, GBK, SHIFT_JIS, UTF_8, WINDOWS_1250, WINDOWS_1251, WINDOWS_1252,
    WINDOWS_1253, WINDOWS_1254, WINDOWS_1255, WINDOWS_1256, WINDOWS_1257, WINDOWS_1258,
};
use hwp_model::info::{non_empty, DocumentInfo, Metadata};
use hwp_model::model::{
    Blob, BlobKind, Border, BorderFill, Cell, CharPr, Document, FontFace, Margins, Page, ParaPr,
    Paragraph, Picture, Pos, Run, RunItem, Section, TabPr, TabStop, Table,
};
use hwp_model::report::{Fatal, Warning};
use hwp_model::{ParseOptions, Parsed};
use std::collections::BTreeMap;
use std::sync::Arc;

const TWIP_TO_HWPUNIT: f64 = 5.0;
const MAX_RTF_BYTES: usize = 64 * 1024 * 1024;
const MAX_BIN_TOTAL: usize = 64 * 1024 * 1024;

pub fn has_signature(bytes: &[u8]) -> bool {
    let slice = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let trimmed = slice
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .map_or(&[][..], |idx| &slice[idx..]);
    trimmed.starts_with(b"{\\rtf")
}

#[derive(Clone, PartialEq, Eq)]
enum Dest {
    Body,
    Header,
    Footer,
    Skip,
    FontTbl,
    ColorTbl,
    Info,
    InfoField(InfoKind),
    Pict,
}

impl Dest {
    fn is_text(&self) -> bool {
        matches!(self, Self::Body | Self::Header | Self::Footer)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InfoKind {
    Title,
    Author,
    Subject,
    Keywords,
    Comments,
}

#[derive(Clone)]
struct State {
    dest: Dest,
    uc: usize,
    font_id: i32,
    font_size_half_pt: i32,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    color_idx: usize,
    bg_idx: usize,
    superscript: bool,
    subscript: bool,
    align: &'static str,
    left_indent: i32,
    right_indent: i32,
    first_indent: i32,
    space_before: i32,
    space_after: i32,
    line_spacing: i32,
    line_mult: bool,
    tabs: Vec<(i32, &'static str)>,
    next_tab_kind: &'static str,
    in_table: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            dest: Dest::Body,
            uc: 1,
            font_id: 0,
            font_size_half_pt: 24,
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            color_idx: 0,
            bg_idx: 0,
            superscript: false,
            subscript: false,
            align: "LEFT",
            left_indent: 0,
            right_indent: 0,
            first_indent: 0,
            space_before: 0,
            space_after: 0,
            line_spacing: 0,
            line_mult: false,
            tabs: Vec::new(),
            next_tab_kind: "LEFT",
            in_table: false,
        }
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct CharKey {
    font_id: i32,
    half_pt: i32,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    color: u32,
    bg: Option<u32>,
    sup: bool,
    sub: bool,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ParaKey {
    align: &'static str,
    left: i32,
    right: i32,
    first: i32,
    before: i32,
    after: i32,
    line: i32,
    line_mult: bool,
    tab_pr_id: i32,
}

#[derive(Default)]
struct PictState {
    kind: &'static str,
    width_twips: i32,
    height_twips: i32,
    goal_w: i32,
    goal_h: i32,
    scale_x: i32,
    scale_y: i32,
    hex: Vec<u8>,
    raw: Vec<u8>,
}

#[derive(Clone, Default)]
struct CellDef {
    right_twips: i32,
    h_merge_first: bool,
    h_merge_cont: bool,
    v_merge_first: bool,
    v_merge_cont: bool,
    bg_color_idx: usize,
}

struct TableBuilder {
    rows: Vec<RowData>,
    cur_row_defs: Vec<CellDef>,
    cur_row_cells: Vec<Vec<Paragraph>>,
    cur_cell_paras: Vec<Paragraph>,
}

struct RowData {
    defs: Vec<CellDef>,
    cells: Vec<Vec<Paragraph>>,
}

impl TableBuilder {
    fn new() -> Self {
        Self {
            rows: Vec::new(),
            cur_row_defs: Vec::new(),
            cur_row_cells: Vec::new(),
            cur_cell_paras: Vec::new(),
        }
    }

    fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.cur_row_cells.is_empty() && self.cur_cell_paras.is_empty()
    }
}

struct Parser<'a> {
    data: &'a [u8],
    pos: usize,
    stack: Vec<State>,
    state: State,
    default_cp: u32,
    default_font_id: i32,
    font_names: BTreeMap<i32, String>,
    font_charsets: BTreeMap<i32, u32>,
    colors: Vec<Option<u32>>,
    cur_color_r: Option<u8>,
    cur_color_g: Option<u8>,
    cur_color_b: Option<u8>,
    cur_font_id: Option<i32>,
    cur_font_charset: Option<u32>,
    cur_font_buf: Vec<u8>,
    page: Page,
    headery_twips: Option<i32>,
    footery_twips: Option<i32>,
    metadata: Metadata,
    info_buf: Vec<u8>,
    hex_buf: Vec<u8>,
    skip_chars: usize,
    pict: PictState,
    pending_page_break: bool,
    cur_runs: Vec<Run>,
    cur_text: String,
    cur_char_pr: i32,
    paragraphs: Vec<Paragraph>,
    header_paragraphs: Vec<Paragraph>,
    footer_paragraphs: Vec<Paragraph>,
    table: TableBuilder,
    cur_cell_def: CellDef,
    document: Document,
    char_map: BTreeMap<CharKey, i32>,
    para_map: BTreeMap<ParaKey, i32>,
    tab_map: BTreeMap<Vec<(i32, &'static str)>, i32>,
    border_map: BTreeMap<Option<u32>, i32>,
    bin_budget: usize,
    warnings: Vec<Warning>,
}

impl<'a> Parser<'a> {
    fn new(data: &'a [u8]) -> Self {
        let mut document = Document::default();
        document.border_fills.push(BorderFill {
            id: 1,
            left: solid_border(),
            right: solid_border(),
            top: solid_border(),
            bottom: solid_border(),
            ..BorderFill::default()
        });
        document.tab_prs.push(TabPr::default());
        let page = Page {
            width: 12240.0 * TWIP_TO_HWPUNIT,
            height: 15840.0 * TWIP_TO_HWPUNIT,
            margin_left: 1800.0 * TWIP_TO_HWPUNIT,
            margin_right: 1800.0 * TWIP_TO_HWPUNIT,
            margin_top: 1440.0 * TWIP_TO_HWPUNIT,
            margin_bottom: 1440.0 * TWIP_TO_HWPUNIT,
            header: 0.0,
            footer: 0.0,
            gutter: 0.0,
            landscape: false,
        };
        Self {
            data,
            pos: 0,
            stack: Vec::new(),
            state: State::default(),
            default_cp: 1252,
            default_font_id: 0,
            font_names: BTreeMap::new(),
            font_charsets: BTreeMap::new(),
            colors: vec![None],
            cur_color_r: None,
            cur_color_g: None,
            cur_color_b: None,
            cur_font_id: None,
            cur_font_charset: None,
            cur_font_buf: Vec::new(),
            page,
            headery_twips: None,
            footery_twips: None,
            metadata: Metadata::default(),
            info_buf: Vec::new(),
            hex_buf: Vec::new(),
            skip_chars: 0,
            pict: PictState::default(),
            pending_page_break: false,
            cur_runs: Vec::new(),
            cur_text: String::new(),
            cur_char_pr: 0,
            paragraphs: Vec::new(),
            header_paragraphs: Vec::new(),
            footer_paragraphs: Vec::new(),
            table: TableBuilder::new(),
            cur_cell_def: CellDef::default(),
            document,
            char_map: BTreeMap::new(),
            para_map: BTreeMap::new(),
            tab_map: BTreeMap::new(),
            border_map: BTreeMap::new(),
            bin_budget: MAX_BIN_TOTAL,
            warnings: Vec::new(),
        }
    }

    fn encoding(&self) -> &'static Encoding {
        if let Some(&charset) = self.font_charsets.get(&self.state.font_id) {
            if let Some(enc) = charset_encoding(charset) {
                return enc;
            }
        }
        codepage_encoding(self.default_cp)
    }

    fn flush_hex(&mut self) {
        if self.hex_buf.is_empty() {
            return;
        }
        let bytes = std::mem::take(&mut self.hex_buf);
        let (decoded, _, _) = self.encoding().decode(&bytes);
        match self.state.dest {
            Dest::Body | Dest::Header | Dest::Footer => self.push_str(&decoded),
            Dest::FontTbl => self.cur_font_buf.extend_from_slice(decoded.as_bytes()),
            Dest::InfoField(_) => self.info_buf.extend_from_slice(decoded.as_bytes()),
            _ => {}
        }
    }

    fn push_str(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let pr = self.intern_char();
        if pr != self.cur_char_pr {
            self.flush_run_text();
            self.cur_char_pr = pr;
        }
        self.cur_text.push_str(text);
    }

    fn flush_run_text(&mut self) {
        if self.cur_text.is_empty() {
            return;
        }
        let s = std::mem::take(&mut self.cur_text);
        if let Some(last) = self
            .cur_runs
            .last_mut()
            .filter(|r| r.char_pr_id == self.cur_char_pr)
        {
            if let Some(RunItem::Text(prev)) = last.items.last_mut() {
                prev.push_str(&s);
                return;
            }
            last.items.push(RunItem::Text(s));
            return;
        }
        self.cur_runs.push(Run {
            char_pr_id: self.cur_char_pr,
            items: vec![RunItem::Text(s)],
            supscript: false,
        });
    }

    fn push_item(&mut self, item: RunItem) {
        self.flush_hex();
        let pr = self.intern_char();
        if pr != self.cur_char_pr {
            self.flush_run_text();
            self.cur_char_pr = pr;
        } else {
            self.flush_run_text();
        }
        if let Some(last) = self.cur_runs.last_mut().filter(|r| r.char_pr_id == pr) {
            last.items.push(item);
        } else {
            self.cur_runs.push(Run {
                char_pr_id: pr,
                items: vec![item],
                supscript: false,
            });
        }
    }

    fn finish_paragraph(&mut self, force_even_empty: bool) {
        self.flush_hex();
        self.flush_run_text();
        let has_content = !self.cur_runs.is_empty();
        if !has_content && !force_even_empty && !self.pending_page_break {
            return;
        }
        let para_pr_id = self.intern_para();
        let para = Paragraph {
            para_pr_id,
            runs: std::mem::take(&mut self.cur_runs),
            page_break: if self.state.dest == Dest::Body {
                std::mem::take(&mut self.pending_page_break)
            } else {
                false
            },
            ..Paragraph::default()
        };
        match self.state.dest {
            Dest::Header => self.header_paragraphs.push(para),
            Dest::Footer => self.footer_paragraphs.push(para),
            _ if self.state.in_table => self.table.cur_cell_paras.push(para),
            _ => {
                self.flush_table();
                self.paragraphs.push(para);
            }
        }
    }

    fn flush_table(&mut self) {
        if self.table.is_empty() {
            return;
        }
        if !self.table.cur_cell_paras.is_empty() {
            let paras = std::mem::take(&mut self.table.cur_cell_paras);
            self.table.cur_row_cells.push(paras);
        }
        if !self.table.cur_row_cells.is_empty() {
            let defs = std::mem::take(&mut self.table.cur_row_defs);
            let cells = std::mem::take(&mut self.table.cur_row_cells);
            self.table.rows.push(RowData { defs, cells });
        }
        let rows = std::mem::take(&mut self.table.rows);
        if rows.is_empty() {
            return;
        }
        let max_cols = rows
            .iter()
            .map(|r| r.cells.len().max(r.defs.len()))
            .max()
            .unwrap_or(1)
            .max(1);
        let body_w =
            (self.page.width - self.page.margin_left - self.page.margin_right - self.page.gutter)
                .max(10000.0);
        let mut col_widths = vec![body_w / max_cols as f64; max_cols];
        if let Some(first) = rows.iter().find(|r| r.defs.len() == max_cols) {
            let mut prev = 0i32;
            let mut widths = Vec::with_capacity(max_cols);
            for def in &first.defs {
                let w = ((def.right_twips - prev).max(100) as f64) * TWIP_TO_HWPUNIT;
                widths.push(w);
                prev = def.right_twips;
            }
            let sum: f64 = widths.iter().sum();
            if sum > 0.0 {
                let scale = if sum > body_w { body_w / sum } else { 1.0 };
                for (slot, w) in col_widths.iter_mut().zip(widths) {
                    *slot = (w * scale).max(500.0);
                }
            }
        }
        let total_w: f64 = col_widths.iter().sum();
        let row_count = rows.len();
        let mut cells = Vec::new();
        for (r_idx, row) in rows.into_iter().enumerate() {
            let mut col = 0usize;
            for c_idx in 0..max_cols {
                if col >= max_cols {
                    break;
                }
                let def = row.defs.get(c_idx).cloned().unwrap_or_default();
                if def.h_merge_cont || def.v_merge_cont {
                    col += 1;
                    continue;
                }
                let bg = self.colors.get(def.bg_color_idx).copied().flatten();
                let bf_id = self.intern_border_fill(bg);
                let paras = row.cells.get(c_idx).cloned().unwrap_or_default();
                cells.push(Cell {
                    col: col as i32,
                    row: r_idx as i32,
                    col_span: 1,
                    row_span: 1,
                    width: col_widths[col],
                    height: 1500.0,
                    border_fill_id: bf_id,
                    margins: Margins {
                        left: 141.0,
                        right: 141.0,
                        top: 100.0,
                        bottom: 100.0,
                    },
                    has_margin: true,
                    paragraphs: paras,
                    ..Cell::default()
                });
                col += 1;
            }
        }
        let table = Table {
            rows: row_count as i32,
            cols: max_cols as i32,
            width: total_w,
            height: row_count as f64 * 1500.0,
            pos: Pos {
                treat_as_char: true,
                ..Pos::default()
            },
            border_fill_id: 1,
            cells,
            ..Table::default()
        };
        let para_pr_id = self.intern_para();
        self.paragraphs.push(Paragraph {
            para_pr_id,
            runs: vec![Run {
                char_pr_id: 0,
                items: vec![RunItem::Table(table)],
                supscript: false,
            }],
            ..Paragraph::default()
        });
    }

    fn intern_char(&mut self) -> i32 {
        let color = self
            .colors
            .get(self.state.color_idx)
            .copied()
            .flatten()
            .unwrap_or(0);
        let bg = self.colors.get(self.state.bg_idx).copied().flatten();
        let key = CharKey {
            font_id: self.state.font_id,
            half_pt: self.state.font_size_half_pt.clamp(6, 400),
            bold: self.state.bold,
            italic: self.state.italic,
            underline: self.state.underline,
            strike: self.state.strike,
            color,
            bg,
            sup: self.state.superscript,
            sub: self.state.subscript,
        };
        if let Some(&id) = self.char_map.get(&key) {
            return id;
        }
        let id = self.document.char_prs.len() as i32;
        let mut font_ref = BTreeMap::new();
        for lang in [
            "hangul", "latin", "hanja", "japanese", "other", "symbol", "user",
        ] {
            font_ref.insert(lang.to_string(), key.font_id);
        }
        let pr = CharPr {
            id,
            height: f64::from(key.half_pt) * 50.0,
            text_color: key.color,
            shade_color: key.bg,
            font_ref,
            bold: key.bold,
            italic: key.italic,
            underline: if key.underline {
                "BOTTOM".to_string()
            } else {
                "NONE".to_string()
            },
            underline_color: key.color,
            strikeout: key.strike,
            strikeout_color: key.color,
            supscript: key.sup,
            sub_script: key.sub,
            ..CharPr::default()
        };
        self.document.char_prs.push(pr);
        self.char_map.insert(key, id);
        id
    }

    fn intern_tab_pr(&mut self) -> i32 {
        if self.state.tabs.is_empty() {
            return 0;
        }
        let mut key = self.state.tabs.clone();
        key.sort_by_key(|(pos, _)| *pos);
        if let Some(&id) = self.tab_map.get(&key) {
            return id;
        }
        let id = self.document.tab_prs.len() as i32;
        let stops = key
            .iter()
            .filter(|(pos, _)| *pos > 0)
            .map(|(pos, kind)| TabStop {
                position: f64::from(*pos) * TWIP_TO_HWPUNIT,
                kind: (*kind).to_string(),
                leader: "NONE".to_string(),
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

    fn intern_para(&mut self) -> i32 {
        let tab_pr_id = self.intern_tab_pr();
        let key = ParaKey {
            align: self.state.align,
            left: self.state.left_indent,
            right: self.state.right_indent,
            first: self.state.first_indent,
            before: self.state.space_before,
            after: self.state.space_after,
            line: self.state.line_spacing,
            line_mult: self.state.line_mult,
            tab_pr_id,
        };
        if let Some(&id) = self.para_map.get(&key) {
            return id;
        }
        let id = self.document.para_prs.len() as i32;
        let (spacing_type, spacing_val) = if key.line < 0 {
            (
                "FIXED".to_string(),
                (f64::from(-key.line) * TWIP_TO_HWPUNIT).clamp(400.0, 20000.0),
            )
        } else if key.line > 0 && key.line_mult {
            (
                "PERCENT".to_string(),
                (f64::from(key.line) / 240.0 * 120.0).clamp(90.0, 500.0),
            )
        } else if key.line > 0 {
            (
                "AT_LEAST".to_string(),
                (f64::from(key.line) * TWIP_TO_HWPUNIT).clamp(400.0, 20000.0),
            )
        } else {
            ("PERCENT".to_string(), 120.0)
        };
        let pr = ParaPr {
            id,
            align: key.align.to_string(),
            margin_left: (f64::from(key.left.max(0)) * TWIP_TO_HWPUNIT).min(30000.0),
            margin_right: (f64::from(key.right.max(0)) * TWIP_TO_HWPUNIT).min(30000.0),
            indent: (f64::from(key.first) * TWIP_TO_HWPUNIT).clamp(-20000.0, 20000.0),
            prev: (f64::from(key.before.max(0)) * TWIP_TO_HWPUNIT).min(10000.0),
            next: (f64::from(key.after.max(0)) * TWIP_TO_HWPUNIT).min(10000.0),
            line_spacing_type: spacing_type,
            line_spacing: spacing_val,
            tab_pr_id_ref: key.tab_pr_id,
            ..ParaPr::default()
        };
        self.document.para_prs.push(pr);
        self.para_map.insert(key, id);
        id
    }

    fn intern_border_fill(&mut self, fill_color: Option<u32>) -> i32 {
        if fill_color.is_none() {
            return 1;
        }
        if let Some(&id) = self.border_map.get(&fill_color) {
            return id;
        }
        let id = (self.document.border_fills.len() + 1) as i32;
        self.document.border_fills.push(BorderFill {
            id,
            left: solid_border(),
            right: solid_border(),
            top: solid_border(),
            bottom: solid_border(),
            fill_color,
            ..BorderFill::default()
        });
        self.border_map.insert(fill_color, id);
        id
    }

    fn run(&mut self) {
        self.intern_char();
        self.intern_para();
        while self.pos < self.data.len() {
            let b = self.data[self.pos];
            self.pos += 1;
            match b {
                b'{' => {
                    self.flush_hex();
                    self.stack.push(self.state.clone());
                }
                b'}' => {
                    self.flush_hex();
                    self.on_group_end();
                    if let Some(prev) = self.stack.pop() {
                        self.state = prev;
                    }
                }
                b'\\' => self.read_escape(),
                b'\r' | b'\n' => {}
                byte => {
                    if self.skip_chars > 0 {
                        self.skip_chars -= 1;
                        continue;
                    }
                    match self.state.dest {
                        Dest::Body | Dest::Header | Dest::Footer => {
                            if byte < 0x80 {
                                self.flush_hex();
                                self.push_str(&char::from(byte).to_string());
                            } else {
                                self.hex_buf.push(byte);
                            }
                        }
                        Dest::FontTbl => {
                            if byte == b';' {
                                self.flush_hex();
                                self.commit_font();
                            } else if byte < 0x80 {
                                self.flush_hex();
                                self.cur_font_buf.push(byte);
                            } else {
                                self.hex_buf.push(byte);
                            }
                        }
                        Dest::ColorTbl => {
                            if byte == b';' {
                                let color =
                                    match (self.cur_color_r, self.cur_color_g, self.cur_color_b) {
                                        (Some(r), Some(g), Some(b)) => Some(
                                            (u32::from(r) << 16)
                                                | (u32::from(g) << 8)
                                                | u32::from(b),
                                        ),
                                        _ => None,
                                    };
                                self.colors.push(color);
                                self.cur_color_r = None;
                                self.cur_color_g = None;
                                self.cur_color_b = None;
                            }
                        }
                        Dest::InfoField(_) => {
                            if byte < 0x80 {
                                self.flush_hex();
                                self.info_buf.push(byte);
                            } else {
                                self.hex_buf.push(byte);
                            }
                        }
                        Dest::Pict => {
                            if byte.is_ascii_hexdigit() {
                                self.pict.hex.push(byte);
                            }
                        }
                        Dest::Skip | Dest::Info => {}
                    }
                }
            }
        }
        self.finish_paragraph(false);
        self.flush_table();
        if self.paragraphs.is_empty() {
            self.paragraphs.push(Paragraph::default());
        }
    }

    fn on_group_end(&mut self) {
        let leaving_header = self.state.dest == Dest::Header
            && self.stack.last().is_some_and(|s| s.dest != Dest::Header);
        let leaving_footer = self.state.dest == Dest::Footer
            && self.stack.last().is_some_and(|s| s.dest != Dest::Footer);
        if leaving_header || leaving_footer {
            self.finish_paragraph(false);
            return;
        }
        match self.state.dest {
            Dest::FontTbl => self.commit_font(),
            Dest::InfoField(kind) => {
                let text = String::from_utf8_lossy(&self.info_buf).into_owned();
                self.info_buf.clear();
                let value = non_empty(&text);
                match kind {
                    InfoKind::Title => self.metadata.title = value,
                    InfoKind::Author => self.metadata.author = value,
                    InfoKind::Subject => self.metadata.subject = value,
                    InfoKind::Keywords => self.metadata.keywords = value,
                    InfoKind::Comments => self.metadata.comments = value,
                }
            }
            Dest::Pict => self.commit_pict(),
            _ => {}
        }
    }

    fn commit_font(&mut self) {
        if let Some(id) = self.cur_font_id.take() {
            let name = String::from_utf8_lossy(&self.cur_font_buf)
                .trim()
                .trim_end_matches(';')
                .to_string();
            if !name.is_empty() {
                self.font_names.insert(id, name);
            }
            if let Some(cs) = self.cur_font_charset.take() {
                self.font_charsets.insert(id, cs);
            }
        }
        self.cur_font_buf.clear();
    }

    fn commit_pict(&mut self) {
        let pict = std::mem::take(&mut self.pict);
        let bytes = if !pict.raw.is_empty() {
            pict.raw
        } else {
            decode_hex(&pict.hex)
        };
        if bytes.is_empty() || bytes.len() > self.bin_budget {
            return;
        }
        self.bin_budget -= bytes.len();
        let idx = self.document.bins.len() + 1;
        let id = format!("rtf_img_{idx}");
        let fake = if pict.kind.is_empty() {
            id.clone()
        } else {
            format!("{id}.{}", pict.kind)
        };
        let data = hwp_model::wmf::picture_data(bytes, &fake, &id, &mut self.warnings);
        self.document.bins.push(Blob {
            id: id.clone(),
            kind: BlobKind::Picture,
            data: Arc::new(data),
        });
        let w = if pict.goal_w > 0 {
            pict.goal_w
        } else {
            pict.width_twips.max(2000)
        };
        let h = if pict.goal_h > 0 {
            pict.goal_h
        } else {
            pict.height_twips.max(1500)
        };
        let sx = if pict.scale_x > 0 {
            f64::from(pict.scale_x) / 100.0
        } else {
            1.0
        };
        let sy = if pict.scale_y > 0 {
            f64::from(pict.scale_y) / 100.0
        } else {
            1.0
        };
        let width = (f64::from(w) * TWIP_TO_HWPUNIT * sx).clamp(500.0, 48000.0);
        let height = (f64::from(h) * TWIP_TO_HWPUNIT * sy).clamp(500.0, 68000.0);
        self.push_item(RunItem::Picture(Picture {
            width,
            height,
            pos: Pos {
                treat_as_char: true,
                ..Pos::default()
            },
            binary_id: id,
            ..Picture::default()
        }));
    }

    fn read_escape(&mut self) {
        if self.pos >= self.data.len() {
            return;
        }
        let b = self.data[self.pos];
        self.pos += 1;
        match b {
            b'\\' | b'{' | b'}' => {
                if self.skip_chars > 0 {
                    self.skip_chars -= 1;
                    return;
                }
                self.flush_hex();
                if self.state.dest.is_text() {
                    self.push_str(&char::from(b).to_string());
                } else if matches!(self.state.dest, Dest::InfoField(_)) {
                    self.info_buf.push(b);
                }
            }
            b'\'' => {
                if self.pos + 2 <= self.data.len() {
                    let h = hex_val(self.data[self.pos]);
                    let l = hex_val(self.data[self.pos + 1]);
                    self.pos += 2;
                    if self.skip_chars > 0 {
                        self.skip_chars -= 1;
                        return;
                    }
                    if let (Some(h), Some(l)) = (h, l) {
                        self.hex_buf.push((h << 4) | l);
                    }
                }
            }
            b'*' => {
                let mut peek = self.pos;
                while peek < self.data.len() && self.data[peek].is_ascii_whitespace() {
                    peek += 1;
                }
                let is_shpinst = self.state.dest.is_text()
                    && self
                        .data
                        .get(peek..)
                        .is_some_and(|s| s.starts_with(b"\\shpinst"));
                if self.state.dest != Dest::Pict && !is_shpinst {
                    self.state.dest = Dest::Skip;
                }
            }
            b'~' => {
                self.flush_hex();
                if self.state.dest.is_text() {
                    self.push_str("\u{00A0}");
                }
            }
            b'_' => {
                self.flush_hex();
                if self.state.dest.is_text() {
                    self.push_str("\u{2011}");
                }
            }
            b'-' => {}
            b'\r' | b'\n' => {
                if self.state.dest.is_text() {
                    self.finish_paragraph(true);
                }
            }
            c if c.is_ascii_alphabetic() => {
                let start = self.pos - 1;
                while self.pos < self.data.len() && self.data[self.pos].is_ascii_alphabetic() {
                    self.pos += 1;
                }
                let word = &self.data[start..self.pos];
                let mut sign = 1i32;
                if self.pos < self.data.len() && self.data[self.pos] == b'-' {
                    sign = -1;
                    self.pos += 1;
                }
                let num_start = self.pos;
                while self.pos < self.data.len() && self.data[self.pos].is_ascii_digit() {
                    self.pos += 1;
                }
                let param = if self.pos > num_start {
                    std::str::from_utf8(&self.data[num_start..self.pos])
                        .ok()
                        .and_then(|s| s.parse::<i32>().ok())
                        .map(|n| n.saturating_mul(sign))
                } else {
                    None
                };
                if self.pos < self.data.len() && self.data[self.pos] == b' ' {
                    self.pos += 1;
                }
                self.handle_control(word, param);
            }
            _ => {}
        }
    }

    fn handle_control(&mut self, word: &[u8], param: Option<i32>) {
        if word == b"bin" {
            let n = param.unwrap_or(0).max(0) as usize;
            let end = self.pos.saturating_add(n).min(self.data.len());
            if self.state.dest == Dest::Pict {
                self.pict.raw.extend_from_slice(&self.data[self.pos..end]);
            }
            self.pos = end;
            return;
        }
        if word == b"u" {
            self.flush_hex();
            if let Some(code) = param {
                let u = if code < 0 {
                    (code + 65536) as u32
                } else {
                    code as u32
                };
                if let Some(ch) = char::from_u32(u) {
                    let s = ch.to_string();
                    match self.state.dest {
                        Dest::Body | Dest::Header | Dest::Footer => self.push_str(&s),
                        Dest::FontTbl => self.cur_font_buf.extend_from_slice(s.as_bytes()),
                        Dest::InfoField(_) => self.info_buf.extend_from_slice(s.as_bytes()),
                        _ => {}
                    }
                }
            }
            self.skip_chars = self.state.uc;
            return;
        }
        if word == b"uc" {
            self.state.uc = param.unwrap_or(1).max(0) as usize;
            return;
        }

        match self.state.dest {
            Dest::Skip => return,
            Dest::FontTbl => {
                match word {
                    b"f" => {
                        self.cur_font_id = param;
                        self.cur_font_charset = None;
                        self.cur_font_buf.clear();
                    }
                    b"fcharset" => self.cur_font_charset = param.map(|v| v.max(0) as u32),
                    _ => {}
                }
                return;
            }
            Dest::ColorTbl => {
                match word {
                    b"red" => self.cur_color_r = Some(param.unwrap_or(0).clamp(0, 255) as u8),
                    b"green" => self.cur_color_g = Some(param.unwrap_or(0).clamp(0, 255) as u8),
                    b"blue" => self.cur_color_b = Some(param.unwrap_or(0).clamp(0, 255) as u8),
                    _ => {}
                }
                return;
            }
            Dest::Info => {
                self.state.dest = match word {
                    b"title" => Dest::InfoField(InfoKind::Title),
                    b"author" => Dest::InfoField(InfoKind::Author),
                    b"subject" => Dest::InfoField(InfoKind::Subject),
                    b"keywords" => Dest::InfoField(InfoKind::Keywords),
                    b"doccomm" => Dest::InfoField(InfoKind::Comments),
                    _ => Dest::Info,
                };
                return;
            }
            Dest::InfoField(_) => return,
            Dest::Pict => {
                match word {
                    b"pngblip" => self.pict.kind = "png",
                    b"jpegblip" => self.pict.kind = "jpg",
                    b"wmetafile" => self.pict.kind = "wmf",
                    b"emfblip" => self.pict.kind = "emf",
                    b"picw" => self.pict.width_twips = param.unwrap_or(0),
                    b"pich" => self.pict.height_twips = param.unwrap_or(0),
                    b"picwgoal" => self.pict.goal_w = param.unwrap_or(0),
                    b"pichgoal" => self.pict.goal_h = param.unwrap_or(0),
                    b"picscalex" => self.pict.scale_x = param.unwrap_or(100),
                    b"picscaley" => self.pict.scale_y = param.unwrap_or(100),
                    _ => {}
                }
                return;
            }
            Dest::Body | Dest::Header | Dest::Footer => {}
        }

        self.flush_hex();
        match word {
            b"fonttbl" => self.state.dest = Dest::FontTbl,
            b"colortbl" => {
                self.state.dest = Dest::ColorTbl;
                self.colors.clear();
            }
            b"info" => self.state.dest = Dest::Info,
            b"pict" => {
                self.state.dest = Dest::Pict;
                self.pict = PictState::default();
            }
            b"header" | b"headerr" | b"headerl" | b"headerf" => {
                if self.header_paragraphs.is_empty() {
                    self.state.dest = Dest::Header;
                } else {
                    self.state.dest = Dest::Skip;
                }
            }
            b"footer" | b"footerr" | b"footerl" | b"footerf" => {
                if self.footer_paragraphs.is_empty() {
                    self.state.dest = Dest::Footer;
                } else {
                    self.state.dest = Dest::Skip;
                }
            }
            b"stylesheet"
            | b"listtable"
            | b"listoverridetable"
            | b"revtbl"
            | b"rsidtbl"
            | b"mmathPr"
            | b"fldinst"
            | b"footnote"
            | b"xe"
            | b"tc"
            | b"bkmkstart"
            | b"bkmkend"
            | b"xmlnstbl"
            | b"datastore"
            | b"themedata"
            | b"colorschememapping"
            | b"latentstyles"
            | b"pgdsctbl"
            | b"expandedcolortbl"
            | b"sp"
            | b"shprslt"
            | b"do"
            | b"sn"
            | b"sv" => {
                self.state.dest = Dest::Skip;
            }
            b"deff" => {
                if let Some(id) = param {
                    self.default_font_id = id;
                    self.state.font_id = id;
                }
            }
            b"headery" => {
                if let Some(v) = param.filter(|&v| v >= 0) {
                    self.headery_twips = Some(v);
                }
            }
            b"footery" => {
                if let Some(v) = param.filter(|&v| v >= 0) {
                    self.footery_twips = Some(v);
                }
            }
            b"ansicpg" => {
                if let Some(cp) = param.filter(|&v| v > 0) {
                    self.default_cp = cp as u32;
                }
            }
            b"mac" => self.default_cp = 10000,
            b"paperw" => {
                if let Some(v) = param.filter(|&v| v > 1000) {
                    self.page.width = f64::from(v) * TWIP_TO_HWPUNIT;
                }
            }
            b"paperh" => {
                if let Some(v) = param.filter(|&v| v > 1000) {
                    self.page.height = f64::from(v) * TWIP_TO_HWPUNIT;
                }
            }
            b"landscape" | b"lndscpsxn" => {
                self.page.landscape = true;
                if self.page.width < self.page.height {
                    std::mem::swap(&mut self.page.width, &mut self.page.height);
                }
            }
            b"margl" => {
                if let Some(v) = param.filter(|&v| v >= 0) {
                    self.page.margin_left = f64::from(v) * TWIP_TO_HWPUNIT;
                }
            }
            b"margr" => {
                if let Some(v) = param.filter(|&v| v >= 0) {
                    self.page.margin_right = f64::from(v) * TWIP_TO_HWPUNIT;
                }
            }
            b"margt" => {
                if let Some(v) = param.filter(|&v| v >= 0) {
                    self.page.margin_top = f64::from(v) * TWIP_TO_HWPUNIT;
                }
            }
            b"margb" => {
                if let Some(v) = param.filter(|&v| v >= 0) {
                    self.page.margin_bottom = f64::from(v) * TWIP_TO_HWPUNIT;
                }
            }
            b"plain" => {
                self.state.bold = false;
                self.state.italic = false;
                self.state.underline = false;
                self.state.strike = false;
                self.state.color_idx = 0;
                self.state.bg_idx = 0;
                self.state.superscript = false;
                self.state.subscript = false;
                self.state.font_id = self.default_font_id;
                self.state.font_size_half_pt = 24;
            }
            b"pard" => {
                self.state.align = "LEFT";
                self.state.left_indent = 0;
                self.state.right_indent = 0;
                self.state.first_indent = 0;
                self.state.space_before = 0;
                self.state.space_after = 0;
                self.state.line_spacing = 0;
                self.state.line_mult = false;
                self.state.tabs.clear();
                self.state.next_tab_kind = "LEFT";
                self.state.in_table = false;
            }
            b"f" | b"af" => self.state.font_id = param.unwrap_or(0),
            b"fs" => {
                if let Some(v) = param.filter(|&v| v > 0) {
                    self.state.font_size_half_pt = v;
                }
            }
            b"b" => self.state.bold = param != Some(0),
            b"i" => self.state.italic = param != Some(0),
            b"ul" | b"uldb" | b"uld" => self.state.underline = param != Some(0),
            b"ulnone" => self.state.underline = false,
            b"strike" | b"striked" => self.state.strike = param != Some(0),
            b"cf" => self.state.color_idx = param.unwrap_or(0).max(0) as usize,
            b"cb" | b"highlight" | b"chcbpat" => {
                self.state.bg_idx = param.unwrap_or(0).max(0) as usize;
            }
            b"super" => {
                self.state.superscript = true;
                self.state.subscript = false;
            }
            b"sub" => {
                self.state.subscript = true;
                self.state.superscript = false;
            }
            b"nosupersub" => {
                self.state.superscript = false;
                self.state.subscript = false;
            }
            b"ql" => self.state.align = "LEFT",
            b"qc" => self.state.align = "CENTER",
            b"qr" => self.state.align = "RIGHT",
            b"qj" => self.state.align = "JUSTIFY",
            b"li" | b"lin" => self.state.left_indent = param.unwrap_or(0),
            b"ri" | b"rin" => self.state.right_indent = param.unwrap_or(0),
            b"fi" => self.state.first_indent = param.unwrap_or(0),
            b"sb" => self.state.space_before = param.unwrap_or(0),
            b"sa" => self.state.space_after = param.unwrap_or(0),
            b"sl" => self.state.line_spacing = param.unwrap_or(0),
            b"slmult" => self.state.line_mult = param != Some(0),
            b"tqc" => self.state.next_tab_kind = "CENTER",
            b"tqr" => self.state.next_tab_kind = "RIGHT",
            b"tqdec" => self.state.next_tab_kind = "DECIMAL",
            b"tx" => {
                if let Some(v) = param.filter(|&v| v > 0) {
                    let kind = std::mem::replace(&mut self.state.next_tab_kind, "LEFT");
                    self.state.tabs.push((v, kind));
                }
            }
            b"par" => self.finish_paragraph(true),
            b"line" => self.push_item(RunItem::LineBreak),
            b"tab" => self.push_item(RunItem::Tab),
            b"page" => {
                self.finish_paragraph(false);
                self.pending_page_break = true;
            }
            b"emdash" => self.push_str("\u{2014}"),
            b"endash" => self.push_str("\u{2013}"),
            b"lquote" => self.push_str("\u{2018}"),
            b"rquote" => self.push_str("\u{2019}"),
            b"ldblquote" => self.push_str("\u{201C}"),
            b"rdblquote" => self.push_str("\u{201D}"),
            b"bullet" => self.push_str("\u{2022}"),
            b"trowd" => {
                self.table.cur_row_defs.clear();
                self.cur_cell_def = CellDef::default();
            }
            b"clmgf" => self.cur_cell_def.h_merge_first = true,
            b"clmrg" => self.cur_cell_def.h_merge_cont = true,
            b"clvmgf" => self.cur_cell_def.v_merge_first = true,
            b"clvmrg" => self.cur_cell_def.v_merge_cont = true,
            b"clcbpat" => {
                self.cur_cell_def.bg_color_idx = param.unwrap_or(0).max(0) as usize;
            }
            b"cellx" => {
                let mut def = std::mem::take(&mut self.cur_cell_def);
                def.right_twips = param.unwrap_or(0);
                self.table.cur_row_defs.push(def);
            }
            b"intbl" => self.state.in_table = true,
            b"cell" => {
                self.state.in_table = true;
                self.finish_paragraph(true);
                let paras = std::mem::take(&mut self.table.cur_cell_paras);
                self.table.cur_row_cells.push(paras);
            }
            b"row" => {
                if !self.table.cur_cell_paras.is_empty() {
                    let paras = std::mem::take(&mut self.table.cur_cell_paras);
                    self.table.cur_row_cells.push(paras);
                }
                let defs = self.table.cur_row_defs.clone();
                let cells = std::mem::take(&mut self.table.cur_row_cells);
                if !cells.is_empty() {
                    self.table.rows.push(RowData { defs, cells });
                }
            }
            _ => {}
        }
    }
}

pub fn parse(bytes: &[u8], _options: &ParseOptions) -> Result<Parsed, Fatal> {
    if bytes.len() > MAX_RTF_BYTES {
        return Err(Fatal::CorruptDocument("RTF size limit exceeded".into()));
    }
    if !has_signature(bytes) {
        return Err(Fatal::NotHwp);
    }
    let slice = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let mut parser = Parser::new(slice);
    parser.run();

    let mut id_map = BTreeMap::new();
    let mut faces: Vec<FontFace> = Vec::new();
    for (orig_id, name) in parser.font_names {
        let dense = faces.len() as i32;
        id_map.insert(orig_id, dense);
        let mut f = FontFace::new(name);
        f.id = dense;
        faces.push(f);
    }
    if faces.is_empty() {
        faces.push(FontFace::new("Times New Roman"));
    }
    for pr in &mut parser.document.char_prs {
        for slot in pr.font_ref.values_mut() {
            *slot = id_map.get(slot).copied().unwrap_or(0);
        }
    }
    for lang in [
        "hangul", "latin", "hanja", "japanese", "other", "symbol", "user",
    ] {
        parser
            .document
            .font_faces
            .insert(lang.to_string(), faces.clone());
    }
    if !parser.header_paragraphs.is_empty() {
        let dist = f64::from(parser.headery_twips.unwrap_or(720).max(0)) * TWIP_TO_HWPUNIT;
        let orig_top = parser.page.margin_top;
        parser.page.margin_top = dist.min(orig_top);
        parser.page.header = (orig_top - parser.page.margin_top).max(0.0);
    }
    if !parser.footer_paragraphs.is_empty() {
        let dist = f64::from(parser.footery_twips.unwrap_or(720).max(0)) * TWIP_TO_HWPUNIT;
        let orig_bot = parser.page.margin_bottom;
        parser.page.margin_bottom = dist.min(orig_bot);
        parser.page.footer = (orig_bot - parser.page.margin_bottom).max(0.0);
    }
    parser.document.sections.push(Section {
        page: parser.page,
        paragraphs: parser.paragraphs,
        header: parser.header_paragraphs,
        footer: parser.footer_paragraphs,
        ..Section::default()
    });
    parser.document.sanitize_non_finite();

    Ok(Parsed {
        document: parser.document,
        warnings: parser.warnings,
        info: DocumentInfo {
            version: Some("1.0".to_string()),
            encrypted: false,
            distribution: false,
            metadata: parser.metadata,
        },
    })
}

fn solid_border() -> Border {
    Border {
        border_type: "SOLID".to_string(),
        width: 0.12,
        color: 0,
    }
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_hex(hex: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(hex.len() / 2);
    for pair in hex.as_chunks::<2>().0 {
        if let (Some(h), Some(l)) = (hex_val(pair[0]), hex_val(pair[1])) {
            out.push((h << 4) | l);
        }
    }
    out
}

fn charset_encoding(charset: u32) -> Option<&'static Encoding> {
    match charset {
        128 => Some(SHIFT_JIS),
        129 | 130 => Some(EUC_KR),
        134 => Some(GBK),
        136 => Some(BIG5),
        161 => Some(WINDOWS_1253),
        162 => Some(WINDOWS_1254),
        163 => Some(WINDOWS_1258),
        177 => Some(WINDOWS_1255),
        178 => Some(WINDOWS_1256),
        186 => Some(WINDOWS_1257),
        204 => Some(WINDOWS_1251),
        238 => Some(WINDOWS_1250),
        _ => None,
    }
}

fn codepage_encoding(cp: u32) -> &'static Encoding {
    match cp {
        932 => SHIFT_JIS,
        936 => GBK,
        949 => EUC_KR,
        950 => BIG5,
        1250 => WINDOWS_1250,
        1251 => WINDOWS_1251,
        1253 => WINDOWS_1253,
        1254 => WINDOWS_1254,
        1255 => WINDOWS_1255,
        1256 => WINDOWS_1256,
        1257 => WINDOWS_1257,
        1258 => WINDOWS_1258,
        65001 => UTF_8,
        _ => WINDOWS_1252,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_korean_cp949_and_unicode_rtf() {
        let rtf = br#"{\rtf1\ansi\ansicpg949{\fonttbl{\f0\fnil\fcharset129 AppleGothic;}}\f0\fs24 \'b0\'a1\'b3\'aa \u45796? Hello\par}"#;
        let parsed = parse(rtf, &ParseOptions::default()).unwrap();
        let text: String = parsed.document.sections[0].paragraphs[0]
            .runs
            .iter()
            .flat_map(|r| &r.items)
            .filter_map(|i| match i {
                RunItem::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "가나 다 Hello");
    }

    #[test]
    fn parses_header_shptxt_dense_font_ids_and_letter_defaults() {
        let rtf = br#"{\rtf1\ansi\deff40{\fonttbl{\f40\fswiss Verdana;}}\header{\*\shpinst{\shptxt [Public]\par}}\pard\f40\fs20 Body\par}"#;
        let parsed = parse(rtf, &ParseOptions::default()).unwrap();
        let sec = &parsed.document.sections[0];
        assert_eq!(sec.page.width, 12240.0 * TWIP_TO_HWPUNIT);
        assert_eq!(sec.page.height, 15840.0 * TWIP_TO_HWPUNIT);
        let hdr_text: String = sec
            .header
            .iter()
            .flat_map(|p| &p.runs)
            .flat_map(|r| &r.items)
            .filter_map(|i| match i {
                RunItem::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert!(hdr_text.contains("[Public]"));
        let faces = parsed.document.font_faces.get("latin").unwrap();
        assert!(faces.iter().any(|f| f.name == "Verdana"));
    }

    #[test]
    fn parses_line_spacing_mult_af_and_lin_rin_indents() {
        let rtf = br#"{\rtf1\ansi{\fonttbl{\f0 Times New Roman;}{\f40 Verdana;}}\pard\lin720\rin360\sl276\slmult1\af40\fs20 Hello\par}"#;
        let parsed = parse(rtf, &ParseOptions::default()).unwrap();
        let p = &parsed.document.sections[0].paragraphs[0];
        let pp = &parsed.document.para_prs[p.para_pr_id as usize];
        assert_eq!(pp.margin_left, 720.0 * TWIP_TO_HWPUNIT);
        assert_eq!(pp.margin_right, 360.0 * TWIP_TO_HWPUNIT);
        assert_eq!(pp.line_spacing_type, "PERCENT");
        assert!((pp.line_spacing - 138.0).abs() < 0.5);
        let cp = &parsed.document.char_prs[p.runs[0].char_pr_id as usize];
        let fid = cp.font_ref.get("latin").copied().unwrap_or(0) as usize;
        assert_eq!(parsed.document.font_faces["latin"][fid].name, "Verdana");
    }
}

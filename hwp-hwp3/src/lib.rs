#![forbid(unsafe_code)]

mod hnc;

use flate2::read::DeflateDecoder;
use hwp_model::info::{DocumentInfo, Metadata, non_empty};
use hwp_model::model::{
    Blob, BlobKind, Border, BorderFill, Caption, Cell, CharPr, ColumnDef, Document, Equation,
    FontFace, Margins, Note, Page, ParaPr, Paragraph, Picture, Pos, Run, RunItem, Section, Shape,
    ShapeChild, Table,
};
use hwp_model::report::{Fatal, Warning, WarningKind};
use hwp_model::{ParseOptions, Parsed};
use std::collections::BTreeMap;
use std::io::Read;
use std::sync::Arc;

const SIGNATURE_PREFIX: &[u8] = b"HWP Document File V3.";
const SIGNATURE_LEN: usize = 30;
const DOC_INFO_LEN: usize = 128;
const SUMMARY_LEN: usize = 1008;
const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;
const MAX_BIN_TOTAL: usize = 64 * 1024 * 1024;
const HWP3_TO_HWPUNIT: f64 = 4.0;

const LANGS: [&str; 7] = [
    "hangul", "latin", "hanja", "japanese", "other", "symbol", "user",
];

const PALETTE: [u32; 8] = [
    0x000000, 0x0000FF, 0x008000, 0x008080, 0xFF0000, 0x800080, 0x808000, 0xFFFFFF,
];

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn read_bytes(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(len)?;
        let slice = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(slice)
    }

    fn skip(&mut self, len: usize) -> bool {
        self.read_bytes(len).is_some()
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.read_bytes(1)?[0])
    }

    fn u16(&mut self) -> Option<u16> {
        let b = self.read_bytes(2)?;
        Some(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Option<u32> {
        let b = self.read_bytes(4)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}

struct Builder {
    document: Document,
    char_map: BTreeMap<CharKey, i32>,
    para_map: BTreeMap<ParaKey, i32>,
    border_map: BTreeMap<[u8; 6], i32>,
    last_para_pr_id: i32,
    last_col_def: Option<ColumnDef>,
    note_seq: i32,
    picture_refs: Vec<String>,
    warnings: Vec<Warning>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct CharKey {
    height: u16,
    fonts: [u8; 7],
    ratios: [u8; 7],
    spacings: [i8; 7],
    text_color: u8,
    shade_color: u8,
    shade_ratio: u8,
    attr: u8,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ParaKey {
    align: u8,
    left: i16,
    right: i16,
    indent: i16,
    line_spacing: u16,
    prev: i16,
    next: i16,
}

impl Builder {
    fn new() -> Self {
        let mut document = Document::default();
        document.border_fills.push(BorderFill {
            id: 1,
            ..BorderFill::default()
        });
        Self {
            document,
            char_map: BTreeMap::new(),
            para_map: BTreeMap::new(),
            border_map: BTreeMap::new(),
            last_para_pr_id: 0,
            last_col_def: None,
            note_seq: 0,
            picture_refs: Vec::new(),
            warnings: Vec::new(),
        }
    }

    fn intern_char(&mut self, raw: &[u8]) -> i32 {
        if raw.len() < 31 {
            return self.default_char_pr();
        }
        let height = u16::from_le_bytes([raw[0], raw[1]]);
        let mut fonts = [0u8; 7];
        fonts.copy_from_slice(&raw[2..9]);
        let mut ratios = [100u8; 7];
        ratios.copy_from_slice(&raw[9..16]);
        let mut spacings = [0i8; 7];
        for (slot, &byte) in spacings.iter_mut().zip(&raw[16..23]) {
            *slot = byte as i8;
        }
        let key = CharKey {
            height,
            fonts,
            ratios,
            spacings,
            shade_color: raw[23],
            text_color: raw[24],
            shade_ratio: raw[25],
            attr: raw[26],
        };
        if let Some(&id) = self.char_map.get(&key) {
            return id;
        }
        let id = self.document.char_prs.len() as i32;
        let mut font_ref = BTreeMap::new();
        let mut ratio = BTreeMap::new();
        let mut spacing = BTreeMap::new();
        for (idx, lang) in LANGS.iter().enumerate() {
            font_ref.insert((*lang).to_string(), i32::from(key.fonts[idx]));
            let r = if key.ratios[idx] == 0 {
                100.0
            } else {
                f64::from(key.ratios[idx]).clamp(50.0, 200.0)
            };
            ratio.insert((*lang).to_string(), r);
            spacing.insert(
                (*lang).to_string(),
                f64::from(key.spacings[idx]).clamp(-50.0, 50.0),
            );
        }
        let h = if key.height == 0 {
            1000.0
        } else {
            (f64::from(key.height) * HWP3_TO_HWPUNIT).clamp(200.0, 40000.0)
        };
        let text_color = PALETTE
            .get(usize::from(key.text_color))
            .copied()
            .unwrap_or(0);
        let shade_color = (key.shade_ratio > 0).then(|| {
            PALETTE
                .get(usize::from(key.shade_color))
                .copied()
                .unwrap_or(0xE8E8E8)
        });
        let pr = CharPr {
            id,
            height: h,
            text_color,
            shade_color,
            font_ref,
            ratio,
            spacing,
            italic: key.attr & 0x01 != 0,
            bold: key.attr & 0x02 != 0,
            underline: if key.attr & 0x04 != 0 {
                "BOTTOM".to_string()
            } else {
                "NONE".to_string()
            },
            underline_color: text_color,
            outline: key.attr & 0x08 != 0,
            shadow: key.attr & 0x10 != 0,
            supscript: key.attr & 0x40 != 0,
            sub_script: key.attr & 0x80 != 0,
            ..CharPr::default()
        };
        self.document.char_prs.push(pr);
        self.char_map.insert(key, id);
        id
    }

    fn default_char_pr(&mut self) -> i32 {
        if self.document.char_prs.is_empty() {
            self.document.char_prs.push(CharPr::default());
        }
        0
    }

    fn intern_para(&mut self, raw: &[u8]) -> i32 {
        if raw.len() < 187 {
            return self.default_para_pr();
        }
        let left = i16::from_le_bytes([raw[0], raw[1]]);
        let right = i16::from_le_bytes([raw[2], raw[3]]);
        let indent = i16::from_le_bytes([raw[4], raw[5]]);
        let line_spacing = u16::from_le_bytes([raw[6], raw[7]]);
        let next = i16::from_le_bytes([raw[8], raw[9]]);
        let align = raw[11];
        let prev = i16::from_le_bytes([raw[183], raw[184]]);
        let key = ParaKey {
            align,
            left,
            right,
            indent,
            line_spacing,
            prev,
            next,
        };
        if let Some(&id) = self.para_map.get(&key) {
            return id;
        }
        let id = self.document.para_prs.len() as i32;
        let align_str = match key.align {
            1 => "LEFT",
            2 => "RIGHT",
            3 => "CENTER",
            4 => "DISTRIBUTE",
            _ => "JUSTIFY",
        };
        let spacing = if (50..=500).contains(&key.line_spacing) {
            f64::from(key.line_spacing)
        } else {
            160.0
        };
        let pr = ParaPr {
            id,
            align: align_str.to_string(),
            margin_left: (f64::from(key.left.max(0)) * HWP3_TO_HWPUNIT).min(30000.0),
            margin_right: (f64::from(key.right.max(0)) * HWP3_TO_HWPUNIT).min(30000.0),
            indent: (f64::from(key.indent) * HWP3_TO_HWPUNIT).clamp(-20000.0, 20000.0),
            prev: (f64::from(key.prev.max(0)) * HWP3_TO_HWPUNIT).min(10000.0),
            next: (f64::from(key.next.max(0)) * HWP3_TO_HWPUNIT).min(10000.0),
            line_spacing_type: "PERCENT".to_string(),
            line_spacing: spacing,
            ..ParaPr::default()
        };
        self.document.para_prs.push(pr);
        self.para_map.insert(key, id);
        id
    }

    fn default_para_pr(&mut self) -> i32 {
        if self.document.para_prs.is_empty() {
            self.document.para_prs.push(ParaPr::default());
        }
        0
    }

    fn intern_cell_border(&mut self, lines: [u8; 4], shade_pct: u8, shade_color: u8) -> i32 {
        let key = [
            lines[0],
            lines[1],
            lines[2],
            lines[3],
            shade_pct,
            shade_color,
        ];
        if let Some(&id) = self.border_map.get(&key) {
            return id;
        }
        let id = (self.document.border_fills.len() + 1) as i32;
        let fill_color = if shade_pct > 0 {
            let base = PALETTE.get(usize::from(shade_color)).copied().unwrap_or(0);
            let frac = f64::from(shade_pct.min(100)) / 100.0;
            let blend = |shift: u32| -> u32 {
                let c = f64::from((base >> shift) & 0xFF);
                (255.0 * (1.0 - frac) + c * frac).round().clamp(0.0, 255.0) as u32
            };
            Some((blend(16) << 16) | (blend(8) << 8) | blend(0))
        } else {
            None
        };
        let fill = BorderFill {
            id,
            left: hwp3_border(lines[0]),
            right: hwp3_border(lines[1]),
            top: hwp3_border(lines[2]),
            bottom: hwp3_border(lines[3]),
            fill_color,
            ..BorderFill::default()
        };
        self.document.border_fills.push(fill);
        self.border_map.insert(key, id);
        id
    }
}

fn hwp3_border(code: u8) -> Border {
    match code {
        0 => Border {
            border_type: "NONE".to_string(),
            width: 0.0,
            color: 0,
        },
        2 => Border {
            border_type: "SOLID".to_string(),
            width: 0.4,
            color: 0,
        },
        3 => Border {
            border_type: "DOT".to_string(),
            width: 0.12,
            color: 0,
        },
        4 => Border {
            border_type: "DOUBLE_SLIM".to_string(),
            width: 0.5,
            color: 0,
        },
        5 => Border {
            border_type: "DASH".to_string(),
            width: 0.12,
            color: 0,
        },
        _ => Border {
            border_type: "SOLID".to_string(),
            width: 0.12,
            color: 0,
        },
    }
}

pub fn parse(bytes: &[u8], options: &ParseOptions) -> Result<Parsed, Fatal> {
    if bytes.len() < SIGNATURE_LEN + DOC_INFO_LEN || !bytes.starts_with(SIGNATURE_PREFIX) {
        return Err(Fatal::Hwp3Unsupported);
    }
    let version_str = std::str::from_utf8(&bytes[18..24])
        .ok()
        .map(|s| s.trim().to_string());
    let doc_info = &bytes[SIGNATURE_LEN..SIGNATURE_LEN + DOC_INFO_LEN];
    let password_flag = u16::from_le_bytes([doc_info[96], doc_info[97]]);
    if password_flag != 0 {
        return Err(Fatal::PasswordProtected);
    }
    let compressed = doc_info[124] != 0;
    let info_block_len = usize::from(u16::from_le_bytes([doc_info[126], doc_info[127]]));

    let landscape = doc_info[5] != 0;
    let raw_h = f64::from(u16::from_le_bytes([doc_info[6], doc_info[7]])) * HWP3_TO_HWPUNIT;
    let raw_w = f64::from(u16::from_le_bytes([doc_info[8], doc_info[9]])) * HWP3_TO_HWPUNIT;
    let mut page = Page::default();
    if raw_w >= 5000.0 && raw_h >= 5000.0 {
        page.width = raw_w;
        page.height = raw_h;
        page.landscape = landscape;
        if page.landscape && page.width < page.height {
            std::mem::swap(&mut page.width, &mut page.height);
        }
    }
    let mt = f64::from(u16::from_le_bytes([doc_info[10], doc_info[11]])) * HWP3_TO_HWPUNIT;
    let mb = f64::from(u16::from_le_bytes([doc_info[12], doc_info[13]])) * HWP3_TO_HWPUNIT;
    let ml = f64::from(u16::from_le_bytes([doc_info[14], doc_info[15]])) * HWP3_TO_HWPUNIT;
    let mr = f64::from(u16::from_le_bytes([doc_info[16], doc_info[17]])) * HWP3_TO_HWPUNIT;
    let hdr = f64::from(u16::from_le_bytes([doc_info[18], doc_info[19]])) * HWP3_TO_HWPUNIT;
    let ftr = f64::from(u16::from_le_bytes([doc_info[20], doc_info[21]])) * HWP3_TO_HWPUNIT;
    let gut = f64::from(u16::from_le_bytes([doc_info[22], doc_info[23]])) * HWP3_TO_HWPUNIT;
    if ml + mr + gut < page.width * 0.85 {
        page.margin_left = ml;
        page.margin_right = mr;
        page.gutter = gut;
    }
    if mt + mb + hdr + ftr < page.height * 0.85 {
        page.margin_top = mt;
        page.margin_bottom = mb;
        page.header = hdr;
        page.footer = ftr;
    }

    let summary_start = SIGNATURE_LEN + DOC_INFO_LEN;
    let summary_end = summary_start + SUMMARY_LEN;
    let metadata = if bytes.len() >= summary_end {
        parse_summary(&bytes[summary_start..summary_end])
    } else {
        Metadata::default()
    };
    let body_offset = summary_end
        .checked_add(info_block_len)
        .ok_or_else(|| Fatal::CorruptDocument("HWP 3.0 info block overflow".into()))?;
    let payload = bytes
        .get(body_offset..)
        .ok_or_else(|| Fatal::CorruptDocument("HWP 3.0 body stream truncated".into()))?;
    let body_buf;
    let body: &[u8] = if compressed {
        let mut decoder = DeflateDecoder::new(payload).take(MAX_BODY_BYTES as u64 + 1);
        let mut out = Vec::new();
        let _ = decoder.read_to_end(&mut out);
        if out.is_empty() || out.len() > MAX_BODY_BYTES {
            return Err(Fatal::CorruptDocument(
                "HWP 3.0 body decompression failed or exceeded limit".into(),
            ));
        }
        body_buf = out;
        &body_buf
    } else {
        payload
    };

    let mut cursor = Cursor::new(body);
    let mut builder = Builder::new();
    builder.default_char_pr();
    builder.default_para_pr();

    for lang in LANGS {
        let Some(count) = cursor.u16() else {
            return Err(Fatal::CorruptDocument(
                "HWP 3.0 font table truncated".into(),
            ));
        };
        let mut faces = Vec::with_capacity(usize::from(count).min(256));
        for id in 0..usize::from(count) {
            let Some(raw) = cursor.read_bytes(40) else {
                return Err(Fatal::CorruptDocument(
                    "HWP 3.0 font entry truncated".into(),
                ));
            };
            let name = hnc::decode_be_bytes(raw);
            let mut face = FontFace::new(if name.is_empty() {
                "바탕".to_string()
            } else {
                name
            });
            face.id = id as i32;
            faces.push(face);
        }
        if !faces.is_empty() {
            builder.document.font_faces.insert(lang.to_string(), faces);
        }
    }

    let Some(style_count) = cursor.u16() else {
        return Err(Fatal::CorruptDocument(
            "HWP 3.0 style table truncated".into(),
        ));
    };
    if !cursor.skip(usize::from(style_count).saturating_mul(238)) {
        return Err(Fatal::CorruptDocument(
            "HWP 3.0 style records truncated".into(),
        ));
    }

    let max_depth = usize::from(options.max_depth).min(16);
    let paragraphs = parse_para_list(&mut cursor, &mut builder, 0, max_depth);
    parse_additional_info(&mut cursor, &mut builder);

    let (columns, column_gap) = paragraphs
        .first()
        .and_then(|p| p.columns.as_ref())
        .map_or((1, 1134.0), |c| (c.count.max(1), c.gap));
    let section = Section {
        page,
        paragraphs,
        columns,
        column_gap,
        ..Section::default()
    };
    builder.document.sections.push(section);
    builder.document.sanitize_non_finite();

    Ok(Parsed {
        document: builder.document,
        warnings: builder.warnings,
        info: DocumentInfo {
            version: version_str,
            encrypted: false,
            distribution: false,
            metadata,
        },
    })
}

fn parse_summary(summary: &[u8]) -> Metadata {
    let field = |index: usize| {
        let start = index * 112;
        non_empty(&hnc::decode_le_words(&summary[start..start + 112]))
    };
    let keywords = [field(4), field(5)]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let comments = [field(6), field(7), field(8)]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    Metadata {
        title: field(0),
        subject: field(1),
        author: field(2),
        created: field(3),
        keywords: (!keywords.is_empty()).then(|| keywords.join(", ")),
        comments: (!comments.is_empty()).then(|| comments.join("\n")),
        ..Metadata::default()
    }
}

fn parse_para_list(
    cursor: &mut Cursor<'_>,
    builder: &mut Builder,
    depth: usize,
    max_depth: usize,
) -> Vec<Paragraph> {
    let mut paragraphs = Vec::new();
    while let Some(para) = parse_para(cursor, builder, depth, max_depth) {
        paragraphs.push(para);
    }
    paragraphs
}

fn parse_para(
    cursor: &mut Cursor<'_>,
    builder: &mut Builder,
    depth: usize,
    max_depth: usize,
) -> Option<Paragraph> {
    if depth > max_depth || cursor.remaining() < 43 {
        return None;
    }
    let prev_para_shape = cursor.u8()?;
    let n_chars = usize::from(cursor.u16()?);
    let n_lines = usize::from(cursor.u16()?);
    let char_shape_included = cursor.u8()?;
    let _flag = cursor.u8()?;
    let _special_flag = cursor.u32()?;
    let _style_index = cursor.u8()?;
    let base_char_raw = cursor.read_bytes(31)?;
    let base_char_pr = builder.intern_char(base_char_raw);

    let mut para_columns: Option<ColumnDef> = None;
    let para_pr_id = if prev_para_shape == 0 && n_chars > 0 {
        let ps_raw = cursor.read_bytes(187)?;
        let id = builder.intern_para(ps_raw);
        builder.last_para_pr_id = id;
        let parsed_cols = parse_hwp3_coldef(ps_raw);
        if depth == 0 && parsed_cols != builder.last_col_def {
            builder.last_col_def = parsed_cols.clone();
            if parsed_cols.is_some() {
                para_columns = parsed_cols;
            } else {
                para_columns = Some(ColumnDef::default());
            }
        }
        id
    } else {
        builder.last_para_pr_id
    };
    if n_chars == 0 {
        return None;
    }
    if !cursor.skip(n_lines.saturating_mul(14)) {
        return None;
    }

    let mut char_prs = Vec::new();
    if char_shape_included != 0 {
        char_prs.reserve(n_chars.min(4096));
        let mut current = base_char_pr;
        for _ in 0..n_chars {
            let fl = cursor.u8()?;
            if fl != 1 {
                let raw = cursor.read_bytes(31)?;
                current = builder.intern_char(raw);
            }
            char_prs.push(current);
        }
    }

    let mut runs: Vec<Run> = Vec::new();
    let mut cur_char_pr = base_char_pr;
    let mut cur_text = String::new();
    let flush_text = |runs: &mut Vec<Run>, char_pr_id: i32, text: &mut String| {
        if text.is_empty() {
            return;
        }
        let s = std::mem::take(text);
        if let Some(last) = runs.last_mut().filter(|r| r.char_pr_id == char_pr_id) {
            if let Some(RunItem::Text(prev)) = last.items.last_mut() {
                prev.push_str(&s);
                return;
            }
            last.items.push(RunItem::Text(s));
            return;
        }
        runs.push(Run {
            char_pr_id,
            items: vec![RunItem::Text(s)],
            supscript: false,
        });
    };
    let push_item = |runs: &mut Vec<Run>, char_pr_id: i32, item: RunItem| {
        if let Some(last) = runs.last_mut().filter(|r| r.char_pr_id == char_pr_id) {
            last.items.push(item);
        } else {
            runs.push(Run {
                char_pr_id,
                items: vec![item],
                supscript: false,
            });
        }
    };

    let mut read_chars = 0usize;
    while read_chars < n_chars {
        let char_pr_id = char_prs.get(read_chars).copied().unwrap_or(base_char_pr);
        let Some(code) = cursor.u16() else {
            break;
        };
        read_chars += 1;
        if char_pr_id != cur_char_pr {
            flush_text(&mut runs, cur_char_pr, &mut cur_text);
            cur_char_pr = char_pr_id;
        }
        match code {
            5 => {
                let Some(len) = cursor.u32() else {
                    break;
                };
                if cursor.u16().is_none() || !cursor.skip(len as usize) {
                    break;
                }
                read_chars += 3;
            }
            6 => {
                if !cursor.skip(40) {
                    break;
                }
                read_chars += 3;
            }
            9 => {
                if !cursor.skip(6) {
                    break;
                }
                read_chars += 3;
                flush_text(&mut runs, cur_char_pr, &mut cur_text);
                push_item(&mut runs, cur_char_pr, RunItem::Tab);
            }
            10 => {
                if !cursor.skip(6) {
                    break;
                }
                read_chars += 3;
                flush_text(&mut runs, cur_char_pr, &mut cur_text);
                if let Some(item) = parse_box_or_table(cursor, builder, depth + 1, max_depth) {
                    push_item(&mut runs, cur_char_pr, item);
                }
            }
            11 => {
                if !cursor.skip(6) {
                    break;
                }
                read_chars += 3;
                flush_text(&mut runs, cur_char_pr, &mut cur_text);
                if let Some(item) = parse_picture(cursor, builder, depth + 1, max_depth) {
                    push_item(&mut runs, cur_char_pr, item);
                }
            }
            13 => {}
            14 => {
                if !cursor.skip(6 + 84) {
                    break;
                }
                read_chars += 3;
            }
            15 => {
                if !cursor.skip(6 + 8) {
                    break;
                }
                read_chars += 3;
                let _ = parse_para_list(cursor, builder, depth + 1, max_depth);
            }
            16 => {
                if !cursor.skip(6) {
                    break;
                }
                read_chars += 3;
                let Some(info) = cursor.read_bytes(10) else {
                    break;
                };
                let is_footer = info[8] & 1 != 0;
                let applies = match info[9] {
                    1 => "EVEN",
                    2 => "ODD",
                    _ => "BOTH",
                }
                .to_string();
                let nested = parse_para_list(cursor, builder, depth + 1, max_depth);
                flush_text(&mut runs, cur_char_pr, &mut cur_text);
                let item = if is_footer {
                    RunItem::Footer {
                        paragraphs: nested,
                        applies,
                    }
                } else {
                    RunItem::Header {
                        paragraphs: nested,
                        applies,
                    }
                };
                push_item(&mut runs, cur_char_pr, item);
            }
            17 => {
                if !cursor.skip(6) {
                    break;
                }
                read_chars += 3;
                let Some(info) = cursor.read_bytes(14) else {
                    break;
                };
                let endnote = info[12] != 0;
                let nested = parse_para_list(cursor, builder, depth + 1, max_depth);
                builder.note_seq += 1;
                flush_text(&mut runs, cur_char_pr, &mut cur_text);
                push_item(
                    &mut runs,
                    cur_char_pr,
                    RunItem::Note(Box::new(Note {
                        endnote,
                        number: builder.note_seq,
                        seq: builder.note_seq,
                        paragraphs: nested,
                        ..Note::default()
                    })),
                );
            }
            18..=21 => {
                if !cursor.skip(6) {
                    break;
                }
                read_chars += 3;
            }
            22 => {
                if !cursor.skip(6 + 20) {
                    break;
                }
                read_chars += 3;
            }
            23 => {
                if !cursor.skip(8) {
                    break;
                }
                read_chars += 4;
            }
            24 | 25 => {
                if !cursor.skip(4) {
                    break;
                }
                read_chars += 2;
            }
            28 => {
                if !cursor.skip(62) {
                    break;
                }
                read_chars += 31;
            }
            30 | 31 => {
                if !cursor.skip(2) {
                    break;
                }
                read_chars += 1;
                cur_text.push('\u{00A0}');
            }
            c if c >= 0x0020 => {
                hnc::decode_code(c, &mut cur_text);
            }
            _ => {}
        }
    }
    flush_text(&mut runs, cur_char_pr, &mut cur_text);

    Some(Paragraph {
        para_pr_id,
        runs,
        columns: para_columns,
        ..Paragraph::default()
    })
}

fn parse_hwp3_coldef(ps_raw: &[u8]) -> Option<ColumnDef> {
    if ps_raw.len() < 180 {
        return None;
    }
    let ncols = ps_raw[172];
    if ncols < 2 {
        return None;
    }
    let separator = ps_raw[173];
    let spacing = u16::from_le_bytes([ps_raw[174], ps_raw[175]]);
    let gap = (f64::from(spacing) * HWP3_TO_HWPUNIT).clamp(0.0, 10000.0);
    let line_type = match separator {
        0 => "NONE",
        3 => "DOT",
        4 => "DOUBLE_SLIM",
        5 => "DASH",
        _ => "SOLID",
    };
    let line_width = if separator == 0 {
        0.0
    } else if separator == 2 {
        0.4
    } else {
        0.12
    };
    Some(ColumnDef {
        count: i32::from(ncols.min(8)),
        gap,
        line_type: line_type.to_string(),
        line_width,
        ..ColumnDef::default()
    })
}

struct RawCell {
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    border_fill_id: i32,
    paragraphs: Vec<Paragraph>,
}

fn parse_box_or_table(
    cursor: &mut Cursor<'_>,
    builder: &mut Builder,
    depth: usize,
    max_depth: usize,
) -> Option<RunItem> {
    let hdr = cursor.read_bytes(84)?;
    let box_xs = u16::from_le_bytes([hdr[42], hdr[43]]);
    let box_ys = u16::from_le_bytes([hdr[44], hdr[45]]);
    let xs = u16::from_le_bytes([hdr[52], hdr[53]]);
    let ys = u16::from_le_bytes([hdr[54], hdr[55]]);
    let baseline_raw = u16::from_le_bytes([hdr[76], hdr[77]]);
    let box_type = u16::from_le_bytes([hdr[78], hdr[79]]);
    let n_cells = usize::from(u16::from_le_bytes([hdr[80], hdr[81]]));
    if n_cells > 16_384 {
        return None;
    }
    let mut descriptors = Vec::with_capacity(n_cells);
    for _ in 0..n_cells {
        let raw = cursor.read_bytes(27)?;
        let x = u16::from_le_bytes([raw[4], raw[5]]);
        let y = u16::from_le_bytes([raw[6], raw[7]]);
        let w = u16::from_le_bytes([raw[8], raw[9]]);
        let h = u16::from_le_bytes([raw[10], raw[11]]);
        let shade_pct = u16::from_le_bytes([raw[16], raw[17]]).min(100) as u8;
        let shade_color = raw[18];
        let lines = [raw[20], raw[21], raw[22], raw[23]];
        let border_fill_id = builder.intern_cell_border(lines, shade_pct, shade_color);
        descriptors.push((x, y, w, h, border_fill_id));
    }

    let mut raw_cells = Vec::with_capacity(n_cells);
    for (x, y, w, h, border_fill_id) in descriptors {
        let paragraphs = parse_para_list(cursor, builder, depth, max_depth);
        raw_cells.push(RawCell {
            x,
            y,
            w,
            h,
            border_fill_id,
            paragraphs,
        });
    }
    let caption_paras = parse_para_list(cursor, builder, depth, max_depth);
    let caption = (!caption_paras.is_empty()).then(|| Caption {
        side: "BOTTOM".to_string(),
        gap: 400.0,
        paragraphs: caption_paras,
        ..Caption::default()
    });

    if box_type == 2 {
        let mut lines = Vec::new();
        let mut eq_size = 1000.0;
        let mut eq_color = 0u32;
        if let Some(first_cell) = raw_cells.first() {
            for p in &first_cell.paragraphs {
                let mut line = String::new();
                for r in &p.runs {
                    if eq_size == 1000.0
                        && let Some(cp) = builder.document.char_prs.get(r.char_pr_id as usize)
                    {
                        if cp.height > 0.0 {
                            eq_size = cp.height;
                        }
                        eq_color = cp.text_color;
                    }
                    for item in &r.items {
                        if let RunItem::Text(t) = item {
                            line.push_str(t);
                        }
                    }
                }
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    lines.push(trimmed.to_string());
                }
            }
        }
        let script = lines.join("\n");
        if script.is_empty() {
            return None;
        }
        let w = if box_xs > 0 {
            f64::from(box_xs) * HWP3_TO_HWPUNIT
        } else if xs > 0 {
            f64::from(xs) * HWP3_TO_HWPUNIT
        } else {
            0.0
        };
        let h = if box_ys > 0 {
            f64::from(box_ys) * HWP3_TO_HWPUNIT
        } else if ys > 0 {
            f64::from(ys) * HWP3_TO_HWPUNIT
        } else {
            0.0
        };
        let baseline = if (1..=100).contains(&baseline_raw) {
            f64::from(baseline_raw)
        } else {
            0.0
        };
        return Some(RunItem::Shape(Box::new(Shape {
            kind: "equation".to_string(),
            width: w,
            height: h,
            pos: Pos {
                treat_as_char: true,
                ..Pos::default()
            },
            line_type: "NONE".to_string(),
            text_vert_align: "TOP".to_string(),
            equation: Some(Equation {
                script,
                size: eq_size,
                color: eq_color,
                baseline,
                font: String::new(),
            }),
            caption,
            ..Shape::default()
        })));
    }

    if raw_cells.is_empty() {
        return None;
    }

    let mut xs: Vec<u32> = Vec::new();
    let mut ys: Vec<u32> = Vec::new();
    for cell in &raw_cells {
        let x0 = u32::from(cell.x);
        let x1 = x0 + u32::from(cell.w.max(1));
        let y0 = u32::from(cell.y);
        let y1 = y0 + u32::from(cell.h.max(1));
        xs.push(x0);
        xs.push(x1);
        ys.push(y0);
        ys.push(y1);
    }
    xs = dedup_edges(xs);
    ys = dedup_edges(ys);
    let cols = xs.len().saturating_sub(1).max(1);
    let rows = ys.len().saturating_sub(1).max(1);

    let total_w = f64::from(xs.last().copied().unwrap_or(0) - xs.first().copied().unwrap_or(0))
        * HWP3_TO_HWPUNIT;
    let total_h = f64::from(ys.last().copied().unwrap_or(0) - ys.first().copied().unwrap_or(0))
        * HWP3_TO_HWPUNIT;

    let mut occupied = vec![vec![false; cols]; rows];
    let mut cells = Vec::with_capacity(raw_cells.len());
    for cell in raw_cells {
        let x0 = u32::from(cell.x);
        let x1 = x0 + u32::from(cell.w.max(1));
        let y0 = u32::from(cell.y);
        let y1 = y0 + u32::from(cell.h.max(1));
        let c0 = nearest_edge(&xs, x0).min(cols - 1);
        let c1 = nearest_edge(&xs, x1).max(c0 + 1).min(cols);
        let r0 = nearest_edge(&ys, y0).min(rows - 1);
        let r1 = nearest_edge(&ys, y1).max(r0 + 1).min(rows);
        if occupied[r0][c0] {
            continue;
        }
        let mut col_span = c1 - c0;
        let mut row_span = r1 - r0;
        'clamp: for (r, occ_row) in occupied.iter().enumerate().skip(r0).take(row_span) {
            for (c, &taken) in occ_row.iter().enumerate().skip(c0).take(col_span) {
                if taken {
                    if r == r0 {
                        col_span = (c - c0).max(1);
                    } else {
                        row_span = (r - r0).max(1);
                    }
                    break 'clamp;
                }
            }
        }
        for row in occupied.iter_mut().take(r0 + row_span).skip(r0) {
            for slot in row.iter_mut().take(c0 + col_span).skip(c0) {
                *slot = true;
            }
        }
        let cw = f64::from(xs[c0 + col_span] - xs[c0]) * HWP3_TO_HWPUNIT;
        let ch = f64::from(ys[r0 + row_span] - ys[r0]) * HWP3_TO_HWPUNIT;
        cells.push(Cell {
            col: c0 as i32,
            row: r0 as i32,
            col_span: col_span as i32,
            row_span: row_span as i32,
            width: cw.max(500.0),
            height: ch.max(500.0),
            border_fill_id: cell.border_fill_id,
            margins: Margins {
                left: 141.0,
                right: 141.0,
                top: 141.0,
                bottom: 141.0,
            },
            has_margin: true,
            paragraphs: cell.paragraphs,
            ..Cell::default()
        });
    }

    Some(RunItem::Table(Box::new(Table {
        rows: rows as i32,
        cols: cols as i32,
        width: total_w.max(2000.0),
        height: total_h.max(500.0),
        pos: Pos {
            treat_as_char: true,
            ..Pos::default()
        },
        border_fill_id: 1,
        cells,
        caption,
        ..Table::default()
    })))
}

fn dedup_edges(mut vals: Vec<u32>) -> Vec<u32> {
    vals.sort_unstable();
    let mut out: Vec<u32> = Vec::with_capacity(vals.len());
    for v in vals {
        if out.last().is_none_or(|&prev| v.saturating_sub(prev) > 8) {
            out.push(v);
        }
    }
    out
}

fn nearest_edge(edges: &[u32], val: u32) -> usize {
    edges
        .iter()
        .enumerate()
        .min_by_key(|(_, e)| e.abs_diff(val))
        .map_or(0, |(idx, _)| idx)
}

fn decode_ascii_cstr(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let slice = &bytes[..end];
    if !slice.is_empty() && slice.iter().all(|&b| (0x20..0x7F).contains(&b)) {
        String::from_utf8_lossy(slice).trim().to_string()
    } else {
        String::new()
    }
}

fn bgr_to_rgb(raw: u32) -> u32 {
    let r = raw & 0xFF;
    let g = (raw >> 8) & 0xFF;
    let b = (raw >> 16) & 0xFF;
    (r << 16) | (g << 8) | b
}

fn read_u32_le(data: &[u8], off: usize) -> Option<u32> {
    let b = data.get(off..off.checked_add(4)?)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn read_i32_le(data: &[u8], off: usize) -> Option<i32> {
    let b = data.get(off..off.checked_add(4)?)?;
    Some(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn parse_hwp3_shape_body(
    body: &[u8],
    pos: Pos,
    fallback_size: (f64, f64),
    caption: Option<Caption>,
    builder: &mut Builder,
    depth: usize,
    max_depth: usize,
) -> Option<Shape> {
    let (fallback_w, fallback_h) = fallback_size;
    if body.len() < 120 {
        return None;
    }
    let raw_kind = read_u32_le(body, 0)?;
    let kind_code = raw_kind & 0xFFFF;
    let w_raw = read_i32_le(body, 12).unwrap_or(0);
    let h_raw = read_i32_le(body, 16).unwrap_or(0);
    let width = if w_raw > 0 {
        f64::from(w_raw) * HWP3_TO_HWPUNIT
    } else {
        fallback_w
    }
    .clamp(100.0, 56000.0);
    let height = if h_raw > 0 {
        f64::from(h_raw) * HWP3_TO_HWPUNIT
    } else {
        fallback_h
    }
    .clamp(100.0, 76000.0);

    let line_raw = read_u32_le(body, 56).unwrap_or(0);
    let lw_raw = read_i32_le(body, 60).unwrap_or(0);
    let fill_raw = read_u32_le(body, 64).unwrap_or(0x1000_0000);
    let line_type = if line_raw & 0x1000_0000 != 0 || lw_raw <= 0 {
        "NONE"
    } else {
        "SOLID"
    }
    .to_string();
    let line_color = if line_raw & 0xFF00_0000 == 0 {
        bgr_to_rgb(line_raw)
    } else {
        0
    };
    let line_width = if line_type == "NONE" {
        0.0
    } else {
        (f64::from(lw_raw.max(1)) * HWP3_TO_HWPUNIT / 7200.0 * 25.4).clamp(0.12, 8.0)
    };
    let fill_color = (fill_raw & 0xFF00_0000 == 0).then(|| bgr_to_rgb(fill_raw));

    let mut kind = match kind_code {
        1 => "line",
        3 | 4 | 8 => "ellipse",
        5 | 6 => "polygon",
        7 => "curve",
        _ => "rect",
    }
    .to_string();
    let mut points = Vec::new();
    let mut paragraphs = Vec::new();

    if kind_code == 1 {
        let flip = read_u32_le(body, 124).unwrap_or(0);
        if flip == 1 {
            points.push([0.0, height]);
            points.push([width, 0.0]);
        } else {
            points.push([0.0, 0.0]);
            points.push([width, height]);
        }
    } else if matches!(kind_code, 5..=7) {
        let n_pts = read_u32_le(body, 124).unwrap_or(0) as usize;
        let byte_len = read_u32_le(body, 128).unwrap_or(0) as usize;
        if (2..=4096).contains(&n_pts)
            && byte_len == n_pts.saturating_mul(8)
            && 132 + byte_len <= body.len()
        {
            for i in 0..n_pts {
                let px = f64::from(read_i32_le(body, 132 + i * 8).unwrap_or(0)) * HWP3_TO_HWPUNIT;
                let py =
                    f64::from(read_i32_le(body, 132 + i * 8 + 4).unwrap_or(0)) * HWP3_TO_HWPUNIT;
                points.push([px, py]);
            }
            if kind_code == 6
                && points.len() >= 3
                && let Some(&first) = points.first()
                && points.last() != Some(&first)
            {
                points.push(first);
            }
        } else {
            kind = "rect".to_string();
        }
    }

    if matches!(kind_code, 2 | 6 | 8) && points.is_empty() && body.len() > 128 && depth < max_depth
    {
        let tb_len = read_u32_le(body, 124).unwrap_or(0) as usize;
        if tb_len > 16
            && let Some(tb_slice) = body.get(128..128usize.saturating_add(tb_len))
        {
            let mut sub = Cursor::new(tb_slice);
            paragraphs = parse_para_list(&mut sub, builder, depth + 1, max_depth);
        }
    }

    Some(Shape {
        kind,
        width,
        height,
        pos,
        line_color,
        line_width,
        line_type,
        fill_color,
        points,
        paragraphs,
        caption,
        ..Shape::default()
    })
}

fn parse_hwp3_drawing(
    inline_data: &[u8],
    pos: Pos,
    size: (f64, f64),
    caption: Option<Caption>,
    builder: &mut Builder,
    depth: usize,
    max_depth: usize,
) -> Option<RunItem> {
    let (width, height) = size;
    if inline_data.len() < 152 || inline_data[..4] != [24, 0, 0, 0] {
        return None;
    }
    let raw_kind = read_u32_le(inline_data, 32)?;
    if raw_kind & 0x20000 != 0 {
        let mut children = Vec::new();
        let mut scan = 156usize;
        while scan + 128 <= inline_data.len() && children.len() < 256 {
            let prop_len = read_u32_le(inline_data, scan).unwrap_or(0) as usize;
            let ckind = read_u32_le(inline_data, scan + 4).unwrap_or(0);
            if (100..=4096).contains(&prop_len)
                && (ckind & 0xFFFF_0000) == 0x0001_0000
                && (1..=10).contains(&(ckind & 0xFFFF))
            {
                let cx = f64::from(read_i32_le(inline_data, scan + 8).unwrap_or(0).max(0))
                    * HWP3_TO_HWPUNIT;
                let cy = f64::from(read_i32_le(inline_data, scan + 12).unwrap_or(0).max(0))
                    * HWP3_TO_HWPUNIT;
                let cw = f64::from(read_i32_le(inline_data, scan + 16).unwrap_or(0).max(1))
                    * HWP3_TO_HWPUNIT;
                let ch = f64::from(read_i32_le(inline_data, scan + 20).unwrap_or(0).max(1))
                    * HWP3_TO_HWPUNIT;
                let child_slice = &inline_data[scan + 4..];
                if let Some(child_shape) = parse_hwp3_shape_body(
                    child_slice,
                    Pos::default(),
                    (cw, ch),
                    None,
                    builder,
                    depth + 1,
                    max_depth,
                ) {
                    children.push(ShapeChild {
                        frame: [[cx, cy], [child_shape.width, child_shape.height]],
                        item: Box::new(RunItem::Shape(Box::new(child_shape))),
                        transform: None,
                    });
                }
                scan = scan.saturating_add(4 + prop_len);
            } else {
                scan += 4;
            }
        }
        return Some(RunItem::Shape(Box::new(Shape {
            kind: "container".to_string(),
            width: width.clamp(100.0, 56000.0),
            height: height.clamp(100.0, 76000.0),
            pos,
            line_type: "NONE".to_string(),
            line_width: 0.0,
            children,
            caption,
            ..Shape::default()
        })));
    }
    let shape = parse_hwp3_shape_body(
        &inline_data[32..],
        pos,
        (width, height),
        caption,
        builder,
        depth,
        max_depth,
    )?;
    Some(RunItem::Shape(Box::new(shape)))
}

fn parse_picture(
    cursor: &mut Cursor<'_>,
    builder: &mut Builder,
    depth: usize,
    max_depth: usize,
) -> Option<RunItem> {
    let data_len = cursor.u32()? as usize;
    let hdr = cursor.read_bytes(344)?;
    let inline_data = cursor.read_bytes(data_len)?;
    let caption_paras = parse_para_list(cursor, builder, depth, max_depth);

    let anchor_flags = hdr[4];
    let horz_off = f64::from(u16::from_le_bytes([hdr[6], hdr[7]])) * HWP3_TO_HWPUNIT;
    let vert_off = f64::from(u16::from_le_bytes([hdr[8], hdr[9]])) * HWP3_TO_HWPUNIT;
    let treat_as_char = hdr[10] == 3;
    let width = f64::from(u16::from_le_bytes([hdr[38], hdr[39]])) * HWP3_TO_HWPUNIT;
    let height = f64::from(u16::from_le_bytes([hdr[40], hdr[41]])) * HWP3_TO_HWPUNIT;
    let fname = decode_ascii_cstr(&hdr[79..335.min(hdr.len())]);
    let caption = (!caption_paras.is_empty()).then(|| Caption {
        side: "BOTTOM".to_string(),
        gap: 400.0,
        paragraphs: caption_paras,
        ..Caption::default()
    });
    let is_drawing = inline_data.len() >= 152 && inline_data[..4] == [24, 0, 0, 0];
    let pos = if treat_as_char {
        Pos {
            treat_as_char: true,
            ..Pos::default()
        }
    } else {
        let rel = if anchor_flags & 3 != 0 {
            "PAGE"
        } else {
            "PARA"
        };
        let hrel = if anchor_flags & 3 != 0 {
            "PAGE"
        } else {
            "COLUMN"
        };
        Pos {
            treat_as_char: false,
            vert_rel_to: rel.to_string(),
            horz_rel_to: hrel.to_string(),
            vert_offset: vert_off,
            horz_offset: horz_off,
            flow_with_text: false,
            allow_overlap: true,
            text_wrap: if is_drawing {
                "IN_FRONT_OF_TEXT"
            } else {
                "TOP_AND_BOTTOM"
            }
            .to_string(),
            ..Pos::default()
        }
    };

    if is_drawing {
        return parse_hwp3_drawing(
            inline_data,
            pos,
            (width, height),
            caption,
            builder,
            depth,
            max_depth,
        );
    }

    let bin_id = if !fname.is_empty() {
        fname
    } else {
        format!("hwp3_pic_{}", builder.picture_refs.len() + 1)
    };
    builder.picture_refs.push(bin_id.clone());
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    Some(RunItem::Picture(Box::new(Picture {
        width: width.min(50000.0),
        height: height.min(70000.0),
        pos,
        binary_id: bin_id,
        caption,
        ..Picture::default()
    })))
}

fn parse_additional_info(cursor: &mut Cursor<'_>, builder: &mut Builder) {
    let mut budget = MAX_BIN_TOTAL;
    let mut embedded_idx = 0usize;
    while cursor.remaining() >= 8 {
        let Some(block_id) = cursor.u32() else {
            break;
        };
        let Some(block_len) = cursor.u32() else {
            break;
        };
        let len = block_len as usize;
        let Some(payload) = cursor.read_bytes(len) else {
            break;
        };
        if block_id == 1 && len > 16 {
            let name_raw = &payload[..16];
            let ascii_name = decode_ascii_cstr(name_raw);
            let name = if !ascii_name.is_empty() {
                ascii_name
            } else {
                hnc::decode_be_bytes(name_raw)
            };
            let blob = if len > 32 && is_supported_image(&payload[32..]) {
                &payload[32..]
            } else {
                &payload[16..]
            };
            if blob.len() <= budget && is_supported_image(blob) {
                budget -= blob.len();
                let id = if !name.is_empty() {
                    name
                } else {
                    builder
                        .picture_refs
                        .get(embedded_idx)
                        .cloned()
                        .unwrap_or_else(|| format!("hwp3_pic_{}", embedded_idx + 1))
                };
                embedded_idx += 1;
                let data =
                    hwp_model::wmf::picture_data(blob.to_vec(), &id, &id, &mut builder.warnings);
                builder.document.bins.push(Blob {
                    id,
                    kind: BlobKind::Picture,
                    data: Arc::new(data),
                });
            }
        }
    }
    if builder.warnings.len() > 64 {
        builder.warnings.truncate(64);
        builder.warnings.push(Warning::new(
            WarningKind::UnsupportedObject,
            None,
            "HWP 3.0 additional warnings omitted",
        ));
    }
}

fn is_supported_image(data: &[u8]) -> bool {
    data.starts_with(b"\x89PNG\r\n\x1a\n")
        || data.starts_with(b"\xff\xd8\xff")
        || data.starts_with(b"GIF87a")
        || data.starts_with(b"GIF89a")
        || data.starts_with(b"BM")
        || data.starts_with(b"\xd7\xcd\xc6\x9a")
        || (data.len() >= 18
            && (data.starts_with(&[1, 0, 9, 0]) || data.starts_with(&[2, 0, 9, 0])))
        || (data.len() >= 44 && data.starts_with(&[1, 0, 0, 0]) && &data[40..44] == b" EMF")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncated_hwp3_returns_unsupported() {
        assert_eq!(
            parse(b"HWP Document File V3.00", &ParseOptions::default()),
            Err(Fatal::Hwp3Unsupported)
        );
    }

    #[test]
    fn hnc_decodes_ascii_hangul_and_hanja() {
        let mut out = String::new();
        hnc::decode_code(b'A' as u16, &mut out);
        hnc::decode_code(0x8861, &mut out);
        hnc::decode_code(0x4E00, &mut out);
        assert_eq!(out.chars().next(), Some('A'));
        assert!(out.contains('가'));
        assert_eq!(out.chars().count(), 3);
    }

    #[test]
    fn hwp3_picture_hdr_vector_drawing_and_additional_info_wmf() {
        let mut pic_bytes = Vec::new();
        pic_bytes.extend(0u32.to_le_bytes());
        let mut hdr = vec![0u8; 344];
        hdr[6..8].copy_from_slice(&120i16.to_le_bytes());
        hdr[8..10].copy_from_slice(&240i16.to_le_bytes());
        hdr[10] = 3;
        hdr[38..40].copy_from_slice(&2000u16.to_le_bytes());
        hdr[40..42].copy_from_slice(&1500u16.to_le_bytes());
        hdr[79..87].copy_from_slice(b"logo.jpg");
        pic_bytes.extend(hdr);
        pic_bytes.extend([0u8; 16]);
        let mut builder = Builder::new();
        let mut cursor = Cursor::new(&pic_bytes);
        let item = parse_picture(&mut cursor, &mut builder, 0, 8).expect("picture");
        match item {
            RunItem::Picture(pic) => {
                assert_eq!(pic.binary_id, "logo.jpg");
                assert!(pic.pos.treat_as_char);
                assert_eq!(pic.width, 2000.0 * HWP3_TO_HWPUNIT);
                assert_eq!(pic.height, 1500.0 * HWP3_TO_HWPUNIT);
            }
            _ => panic!("expected picture"),
        }

        let mut curve = vec![0u8; 32 + 132 + 16];
        curve[..4].copy_from_slice(&[24, 0, 0, 0]);
        curve[32..36].copy_from_slice(&7u32.to_le_bytes());
        curve[32 + 124..32 + 128].copy_from_slice(&2u32.to_le_bytes());
        curve[32 + 128..32 + 132].copy_from_slice(&16u32.to_le_bytes());
        curve[32 + 132..32 + 136].copy_from_slice(&10i32.to_le_bytes());
        curve[32 + 136..32 + 140].copy_from_slice(&20i32.to_le_bytes());
        curve[32 + 140..32 + 144].copy_from_slice(&30i32.to_le_bytes());
        curve[32 + 144..32 + 148].copy_from_slice(&40i32.to_le_bytes());
        let shape = parse_hwp3_drawing(
            &curve,
            Pos::default(),
            (4000.0, 4000.0),
            None,
            &mut builder,
            0,
            8,
        )
        .expect("curve");
        match shape {
            RunItem::Shape(s) => {
                assert_eq!(s.kind, "curve");
                assert_eq!(s.points.len(), 2);
            }
            _ => panic!("expected shape"),
        }

        let mut add = Vec::new();
        let mut payload = vec![0u8; 32 + 24];
        payload[..8].copy_from_slice(b"diag.wmf");
        payload[32..38].copy_from_slice(&[1, 0, 9, 0, 0, 3]);
        payload[38..42].copy_from_slice(&12u32.to_le_bytes());
        add.extend(1u32.to_le_bytes());
        add.extend((payload.len() as u32).to_le_bytes());
        add.extend(payload);
        let mut c2 = Cursor::new(&add);
        parse_additional_info(&mut c2, &mut builder);
        assert!(builder.document.bins.iter().any(|b| b.id == "diag.wmf"));
    }

    #[test]
    fn parses_hwp3_coldef_and_equation_box() {
        let mut ps = vec![0u8; 187];
        ps[11] = 3;
        ps[172] = 2;
        ps[173] = 1;
        ps[174..176].copy_from_slice(&400u16.to_le_bytes());
        let cols = parse_hwp3_coldef(&ps).expect("coldef");
        assert_eq!(cols.count, 2);
        assert_eq!(cols.gap, 1600.0);
        assert_eq!(cols.line_type, "SOLID");

        let mut eq_stream = Vec::new();
        let mut hdr = vec![0u8; 84];
        hdr[42..44].copy_from_slice(&1200u16.to_le_bytes());
        hdr[44..46].copy_from_slice(&500u16.to_le_bytes());
        hdr[76..78].copy_from_slice(&80u16.to_le_bytes());
        hdr[78..80].copy_from_slice(&2u16.to_le_bytes());
        hdr[80..82].copy_from_slice(&1u16.to_le_bytes());
        eq_stream.extend(hdr);
        eq_stream.extend(vec![0u8; 27]);
        let script_str = "a over b";
        let mut para = Vec::new();
        para.push(1u8);
        para.extend((script_str.len() as u16).to_le_bytes());
        para.extend(0u16.to_le_bytes());
        para.push(0u8);
        para.push(0u8);
        para.extend(0u32.to_le_bytes());
        para.push(0u8);
        let mut base_ch = vec![0u8; 31];
        base_ch[0..2].copy_from_slice(&300u16.to_le_bytes());
        para.extend(base_ch);
        for b in script_str.bytes() {
            para.extend(u16::from(b).to_le_bytes());
        }
        eq_stream.extend(para);
        eq_stream.extend(vec![0u8; 43]);
        eq_stream.extend(vec![0u8; 43]);

        let mut builder = Builder::new();
        builder.default_char_pr();
        builder.default_para_pr();
        let mut cursor = Cursor::new(&eq_stream);
        let item = parse_box_or_table(&mut cursor, &mut builder, 0, 8).expect("equation");
        match item {
            RunItem::Shape(shape) => {
                assert_eq!(shape.kind, "equation");
                assert_eq!(shape.width, 4800.0);
                assert_eq!(shape.height, 2000.0);
                let eq = shape.equation.expect("equation payload");
                assert_eq!(eq.script, "a over b");
                assert_eq!(eq.baseline, 80.0);
                assert_eq!(eq.size, 1200.0);
            }
            _ => panic!("expected equation shape"),
        }
    }
}

#![forbid(unsafe_code)]

mod format;

use cfb::CompoundFile;
use encoding_rs::WINDOWS_1252;
use format::{
    extract_picf_image, fc_for_cp, lookup_chpx, lookup_papx, parse_formatting, CharFmt, DocBorder,
    DocFormatting, ParaFmt, Piece, TableBorders,
};
use hwp_model::info::{non_empty, DocumentInfo, Metadata};
use hwp_model::model::{
    Blob, BlobKind, Border, BorderFill, Cell, CharPr, Document, FontFace, Margins, Note, Page,
    ParaPr, Paragraph, Picture, Pos, Run, RunItem, Section, Table,
};
use hwp_model::report::Fatal;
use hwp_model::{ParseOptions, Parsed};
use std::collections::BTreeMap;
use std::io::{Cursor, Read};
use std::sync::Arc;

const MAX_STREAM_BYTES: usize = 64 * 1024 * 1024;
const TWIP_TO_HWPUNIT: f64 = 5.0;
const WORD_IDENT: u16 = 0xA5EC;
const WORD6_IDENT: u16 = 0xA5DC;

pub fn is_doc_cfb(bytes: &[u8]) -> bool {
    if let Ok(file) = cfb::OpenOptions::new().open_with(Cursor::new(bytes)) {
        if find_stream_path(&file, "WordDocument").is_some() {
            return true;
        }
    }
    raw_cfb_streams(bytes).is_some_and(|streams| {
        streams
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("WordDocument"))
    })
}

pub fn parse(bytes: &[u8], _options: &ParseOptions) -> Result<Parsed, Fatal> {
    let streams = read_all_root_streams(bytes).ok_or(Fatal::NotHwp)?;
    let get = |target: &str| -> Option<&[u8]> {
        streams
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(target))
            .map(|(_, data)| data.as_slice())
    };
    let word_doc = get("WordDocument").ok_or(Fatal::NotHwp)?;
    if word_doc.len() < 32 {
        return Err(Fatal::NotHwp);
    }
    let w_ident = read_u16(word_doc, 0).ok_or(Fatal::NotHwp)?;
    if w_ident != WORD_IDENT && w_ident != WORD6_IDENT {
        return Err(Fatal::NotHwp);
    }
    let n_fib = read_u16(word_doc, 2).unwrap_or(0);
    let flags = read_u16(word_doc, 10).unwrap_or(0);
    let encrypted = flags & 0x0100 != 0;
    if encrypted {
        return Err(Fatal::PasswordProtected);
    }
    let table_name = if flags & 0x0200 != 0 {
        "1Table"
    } else {
        "0Table"
    };
    let table_stream = get(table_name);
    let data_stream = get("Data");

    let (full_text, pieces) = if n_fib >= 193 {
        extract_word97_text(word_doc, table_stream)
    } else {
        extract_word6_text(word_doc)
    }
    .ok_or_else(|| Fatal::CorruptDocument("DOC piece table could not be decoded".into()))?;

    let ccp_text = read_u32(word_doc, 0x4C).unwrap_or(0) as usize;
    let total_chars = full_text.chars().count();
    let body_end = if ccp_text > 0 && ccp_text < total_chars {
        ccp_text
    } else {
        total_chars
    };

    let metadata = get("\x05SummaryInformation")
        .map(parse_summary_info)
        .unwrap_or_default();

    let fmt = parse_formatting(word_doc, table_stream, data_stream, n_fib);
    let document = build_document_formatted(&full_text, body_end, &pieces, &fmt, data_stream);
    Ok(Parsed {
        document,
        warnings: Vec::new(),
        info: DocumentInfo {
            version: Some(format!("Word 97-2003 (nFib {n_fib})")),
            encrypted: false,
            distribution: false,
            metadata,
        },
    })
}

fn read_all_root_streams(bytes: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    if let Ok(mut file) = cfb::OpenOptions::new().open_with(Cursor::new(bytes)) {
        let mut out = Vec::new();
        for name in [
            "WordDocument",
            "0Table",
            "1Table",
            "Data",
            "\x05SummaryInformation",
        ] {
            if let Some(data) = read_stream_ci(&mut file, name) {
                out.push((name.to_string(), data));
            }
        }
        if !out.is_empty() {
            return Some(out);
        }
    }
    raw_cfb_streams(bytes)
}

fn raw_cfb_streams(bytes: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    const MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    const END_OF_CHAIN: u32 = 0xFFFF_FFFE;
    const FREE: u32 = 0xFFFF_FFFF;
    let hdr = bytes.get(..512)?;
    if hdr[..8] != MAGIC {
        return None;
    }
    let major = read_u16(hdr, 26)?;
    let sector_shift = read_u16(hdr, 30)?;
    let mini_shift = read_u16(hdr, 32)?;
    if !matches!((major, sector_shift), (3, 9) | (4, 12)) || mini_shift != 6 {
        return None;
    }
    let sector_len = 1usize << sector_shift;
    let sectors = (bytes.len() / sector_len).saturating_sub(1);
    let sector = |id: u32| -> Option<&[u8]> {
        let start = (id as usize).checked_add(1)?.checked_mul(sector_len)?;
        bytes.get(start..start.checked_add(sector_len)?)
    };
    let read_words = |slice: &[u8]| -> Vec<u32> {
        slice
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_le_bytes(*c))
            .collect()
    };

    let mut fat_secs: Vec<u32> = read_words(&hdr[76..76 + 109 * 4]);
    let mut difat = read_u32(hdr, 68)?;
    let difat_cnt = (read_u32(hdr, 72)? as usize).min(sectors);
    for _ in 0..difat_cnt {
        let sec = sector(difat)?;
        fat_secs.extend(read_words(&sec[..sector_len - 4]));
        difat = read_u32(sec, sector_len - 4)?;
    }
    let fat_cnt = (read_u32(hdr, 44)? as usize).min(sectors);
    let mut fat = Vec::new();
    for id in fat_secs.into_iter().filter(|&id| id != FREE).take(fat_cnt) {
        fat.extend(read_words(sector(id)?));
    }

    let walk_chain = |start: u32, table: &[u32], limit: usize| -> Option<Vec<u32>> {
        let mut ids = Vec::new();
        let mut cur = start;
        while cur != END_OF_CHAIN {
            if ids.len() >= limit {
                return None;
            }
            ids.push(cur);
            cur = *table.get(cur as usize)?;
        }
        Some(ids)
    };

    let dir_ids = walk_chain(read_u32(hdr, 48)?, &fat, sectors)?;
    let mut dir_bytes = Vec::with_capacity(dir_ids.len() * sector_len);
    for id in dir_ids {
        dir_bytes.extend_from_slice(sector(id)?);
    }
    let entries = dir_bytes.as_chunks::<128>().0;
    let root = entries.first()?;
    let cutoff = u64::from(read_u32(hdr, 56)?);
    let mini_len = 1usize << mini_shift;
    let mini_stream = if read_u32(root, 116)? != END_OF_CHAIN && read_u32(root, 120)? > 0 {
        let ids = walk_chain(read_u32(root, 116)?, &fat, sectors)?;
        let mut ms = Vec::with_capacity(ids.len() * sector_len);
        for id in ids {
            ms.extend_from_slice(sector(id)?);
        }
        ms
    } else {
        Vec::new()
    };
    let mini_fat = if read_u32(hdr, 64)? > 0 && read_u32(hdr, 60)? != END_OF_CHAIN {
        let ids = walk_chain(read_u32(hdr, 60)?, &fat, sectors)?;
        let mut mf = Vec::new();
        for id in ids {
            mf.extend(read_words(sector(id)?));
        }
        mf
    } else {
        Vec::new()
    };

    let mut out = Vec::new();
    let mut budget = MAX_STREAM_BYTES;
    for entry in entries.iter().skip(1) {
        if entry[66] != 2 {
            continue;
        }
        let nlen = usize::from(read_u16(entry, 64)?);
        let Some(raw_name) = entry.get(..nlen.checked_sub(2)?) else {
            continue;
        };
        let units = raw_name
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c));
        let Ok(name) = char::decode_utf16(units).collect::<Result<String, _>>() else {
            continue;
        };
        if ![
            "WordDocument",
            "0Table",
            "1Table",
            "Data",
            "\x05SummaryInformation",
        ]
        .iter()
        .any(|want| name.eq_ignore_ascii_case(want))
        {
            continue;
        }
        let size = if major == 3 {
            u64::from(read_u32(entry, 120)?)
        } else {
            u64::from_le_bytes(entry[120..128].try_into().ok()?)
        };
        let Ok(size_usize) = usize::try_from(size) else {
            continue;
        };
        if size_usize > budget {
            continue;
        }
        let start = read_u32(entry, 116)?;
        let data = if size < cutoff {
            let avail = mini_stream.len() / mini_len;
            let Some(ids) = walk_chain(start, &mini_fat, avail) else {
                continue;
            };
            let mut buf = Vec::with_capacity(size_usize);
            for id in ids {
                let off = (id as usize).checked_mul(mini_len)?;
                let slice = mini_stream.get(off..off.checked_add(mini_len)?)?;
                let take = mini_len.min(size_usize.saturating_sub(buf.len()));
                buf.extend_from_slice(&slice[..take]);
                if buf.len() >= size_usize {
                    break;
                }
            }
            buf
        } else {
            let Some(ids) = walk_chain(start, &fat, sectors) else {
                continue;
            };
            let mut buf = Vec::with_capacity(size_usize);
            for id in ids {
                let slice = sector(id)?;
                let take = sector_len.min(size_usize.saturating_sub(buf.len()));
                buf.extend_from_slice(&slice[..take]);
                if buf.len() >= size_usize {
                    break;
                }
            }
            buf
        };
        budget -= data.len();
        out.push((name, data));
    }
    (!out.is_empty()).then_some(out)
}

fn find_stream_path<R: Read + std::io::Seek>(file: &CompoundFile<R>, name: &str) -> Option<String> {
    file.walk().find_map(|entry| {
        (entry.is_stream()
            && entry.path().components().count() == 2
            && entry.name().eq_ignore_ascii_case(name))
        .then(|| entry.path().to_string_lossy().into_owned())
    })
}

fn read_stream_ci<R: Read + std::io::Seek>(
    file: &mut CompoundFile<R>,
    name: &str,
) -> Option<Vec<u8>> {
    let path = find_stream_path(file, name)?;
    let stream = file.open_stream(&path).ok()?;
    let mut buf = Vec::new();
    stream
        .take(MAX_STREAM_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .ok()?;
    (buf.len() <= MAX_STREAM_BYTES).then_some(buf)
}

fn extract_word97_text(
    word_doc: &[u8],
    table_stream: Option<&[u8]>,
) -> Option<(String, Vec<Piece>)> {
    let table = table_stream?;
    let fc_clx = read_u32(word_doc, 0x01A2)? as usize;
    let lcb_clx = read_u32(word_doc, 0x01A6)? as usize;
    let clx = table.get(fc_clx..fc_clx.checked_add(lcb_clx)?)?;
    decode_clx(word_doc, clx)
}

fn extract_word6_text(word_doc: &[u8]) -> Option<(String, Vec<Piece>)> {
    let fc_clx = read_u32(word_doc, 0x0160)? as usize;
    let lcb_clx = read_u32(word_doc, 0x0164)? as usize;
    if let Some(clx) = word_doc.get(fc_clx..fc_clx.checked_add(lcb_clx)?) {
        if let Some(res) = decode_clx(word_doc, clx) {
            return Some(res);
        }
    }
    let fc_min = read_u32(word_doc, 0x18)? as usize;
    let fc_mac = read_u32(word_doc, 0x1C)? as usize;
    let raw = word_doc.get(fc_min..fc_mac.min(word_doc.len()))?;
    let (decoded, _, _) = WINDOWS_1252.decode(raw);
    let text = decoded.into_owned();
    let count = text.chars().count();
    let piece = Piece {
        cp0: 0,
        cp1: count,
        fc_start: fc_min as u32,
        compressed: true,
    };
    Some((text, vec![piece]))
}

fn decode_clx(word_doc: &[u8], clx: &[u8]) -> Option<(String, Vec<Piece>)> {
    let mut pos = 0usize;
    while pos < clx.len() {
        match clx[pos] {
            1 => {
                pos += 1;
                let cb = usize::from(read_u16(clx, pos)?);
                pos = pos.checked_add(2)?.checked_add(cb)?;
            }
            2 => {
                pos += 1;
                let lcb = read_u32(clx, pos)? as usize;
                pos += 4;
                let plc = clx.get(pos..pos.checked_add(lcb)?)?;
                return decode_plc_pcd(word_doc, plc);
            }
            _ => return None,
        }
    }
    None
}

fn decode_plc_pcd(word_doc: &[u8], plc: &[u8]) -> Option<(String, Vec<Piece>)> {
    if plc.len() < 16 || (plc.len() - 4) % 12 != 0 {
        return None;
    }
    let n = (plc.len() - 4) / 12;
    let pcd_start = (n + 1) * 4;
    let mut out = String::new();
    let mut pieces = Vec::with_capacity(n);
    for i in 0..n {
        let cp0 = read_u32(plc, i * 4)? as usize;
        let cp1 = read_u32(plc, (i + 1) * 4)? as usize;
        if cp1 < cp0 {
            continue;
        }
        let char_count = cp1 - cp0;
        let fc_raw = read_u32(plc, pcd_start + i * 8 + 2)?;
        let compressed = fc_raw & 0x4000_0000 != 0;
        let fc_val = (fc_raw & 0x3FFF_FFFF) as usize;
        let start_cp = out.chars().count();
        if compressed {
            let offset = fc_val / 2;
            let end = offset.saturating_add(char_count).min(word_doc.len());
            if offset < end {
                let (decoded, _, _) = WINDOWS_1252.decode(&word_doc[offset..end]);
                out.push_str(&decoded);
                let end_cp = out.chars().count();
                pieces.push(Piece {
                    cp0: start_cp,
                    cp1: end_cp,
                    fc_start: offset as u32,
                    compressed: true,
                });
            }
        } else {
            let offset = fc_val;
            let byte_len = char_count.saturating_mul(2);
            let end = offset.saturating_add(byte_len).min(word_doc.len());
            if offset < end {
                let slice = &word_doc[offset..end];
                let units = slice
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c));
                for c in char::decode_utf16(units).flatten() {
                    out.push(c);
                }
                let end_cp = out.chars().count();
                pieces.push(Piece {
                    cp0: start_cp,
                    cp1: end_cp,
                    fc_start: offset as u32,
                    compressed: false,
                });
            }
        }
    }
    Some((out, pieces))
}

#[cfg(test)]
fn build_document(raw_text: &str) -> Document {
    let empty = DocFormatting {
        page: format::default_word_page(),
        columns: 1,
        column_gap: 3600.0,
        fonts: Vec::new(),
        styles: Vec::new(),
        show_revisions: false,
        chpx: Vec::new(),
        papx: Vec::new(),
        lists: Vec::new(),
        lfos: Vec::new(),
        shapes: Vec::new(),
        store_blips: Vec::new(),
        header_range: None,
        footer_range: None,
        footnotes: BTreeMap::new(),
    };
    build_document_formatted(raw_text, raw_text.chars().count(), &[], &empty, None)
}

type DocBorderKey = (DocBorder, DocBorder, DocBorder, DocBorder, Option<u32>);

struct DocTableRow {
    cells: Vec<Vec<Paragraph>>,
    col_widths_twips: Vec<i32>,
    table_left_twips: i32,
    row_height_twips: i32,
    table_borders: Option<TableBorders>,
    cell_borders: Vec<[Option<DocBorder>; 4]>,
    cell_shadings: Vec<Option<u32>>,
}

struct DocBuilder<'a> {
    doc: Document,
    font_count: i32,
    char_map: BTreeMap<CharFmt, i32>,
    para_map: BTreeMap<ParaFmt, i32>,
    border_map: BTreeMap<DocBorderKey, i32>,
    chars: Vec<char>,
    pieces: &'a [Piece],
    fmt: &'a DocFormatting,
    data_stream: Option<&'a [u8]>,
    page: Page,
    body_w: f64,
    shape_idx: usize,
    note_seq: i32,
}

impl<'a> DocBuilder<'a> {
    const LANGS: [&'static str; 7] = [
        "hangul", "latin", "hanja", "japanese", "other", "symbol", "user",
    ];

    fn intern_char(&mut self, cf: &CharFmt) -> i32 {
        let mut key = cf.clone();
        key.f_spec = false;
        key.pic_location = None;
        if key.hps <= 0 {
            key.hps = 24;
        }
        if key.ftc < 0 || key.ftc >= self.font_count {
            key.ftc = 0;
        }
        if let Some(&id) = self.char_map.get(&key) {
            return id;
        }
        let id = self.doc.char_prs.len() as i32;
        let mut font_ref = BTreeMap::new();
        for lang in Self::LANGS {
            font_ref.insert(lang.to_string(), key.ftc);
        }
        let mut spacing = BTreeMap::new();
        if key.spacing_twips != 0 {
            let pct =
                (f64::from(key.spacing_twips) * 100.0 / f64::from(key.hps * 10)).clamp(-50.0, 50.0);
            for lang in Self::LANGS {
                spacing.insert(lang.to_string(), pct);
            }
        }
        let color = if key.revised_ins && key.color == 0 {
            0x0000FF
        } else {
            key.color
        };
        let underline = key.underline || key.revised_ins;
        self.doc.char_prs.push(CharPr {
            id,
            height: f64::from(key.hps.clamp(6, 400)) * 50.0,
            text_color: color,
            shade_color: key.shade_color,
            font_ref,
            spacing,
            bold: key.bold,
            italic: key.italic,
            underline: if underline {
                "BOTTOM".to_string()
            } else {
                "NONE".to_string()
            },
            underline_color: color,
            strikeout: key.strike,
            strikeout_color: color,
            supscript: key.sup,
            sub_script: key.sub,
            ..CharPr::default()
        });
        self.char_map.insert(key, id);
        id
    }

    fn intern_para(&mut self, pf: &ParaFmt) -> i32 {
        let mut key = pf.clone();
        key.col_widths_twips.clear();
        key.table_borders = None;
        key.cell_borders.clear();
        key.cell_shadings.clear();
        key.ilvl = 0;
        key.ilfo = 0;
        key.istd = 0;
        key.in_table = false;
        key.is_row_end = false;
        key.row_height_twips = 0;
        key.table_left_twips = 0;
        if let Some(&id) = self.para_map.get(&key) {
            return id;
        }
        let id = self.doc.para_prs.len() as i32;
        let (spacing_type, spacing_val) = if key.line_twips < 0 {
            (
                "FIXED".to_string(),
                (f64::from(-key.line_twips) * TWIP_TO_HWPUNIT).clamp(400.0, 20000.0),
            )
        } else if key.line_twips > 0 && key.line_mult {
            (
                "PERCENT".to_string(),
                (f64::from(key.line_twips) / 240.0 * 105.0).clamp(85.0, 450.0),
            )
        } else if key.line_twips > 0 {
            (
                "AT_LEAST".to_string(),
                (f64::from(key.line_twips) * TWIP_TO_HWPUNIT).clamp(400.0, 20000.0),
            )
        } else {
            ("PERCENT".to_string(), 110.0)
        };
        self.doc.para_prs.push(ParaPr {
            id,
            align: key.align.to_string(),
            margin_left: (f64::from(key.left_twips.max(0)) * TWIP_TO_HWPUNIT).min(30000.0),
            margin_right: (f64::from(key.right_twips.max(0)) * TWIP_TO_HWPUNIT).min(30000.0),
            indent: (f64::from(key.first_twips) * TWIP_TO_HWPUNIT).clamp(-20000.0, 20000.0),
            prev: (f64::from(key.before_twips.max(0)) * TWIP_TO_HWPUNIT).min(10000.0),
            next: (f64::from(key.after_twips.max(0)) * TWIP_TO_HWPUNIT).min(10000.0),
            line_spacing_type: spacing_type,
            line_spacing: spacing_val,
            page_break_before: key.page_break_before,
            ..ParaPr::default()
        });
        self.para_map.insert(key, id);
        id
    }

    fn intern_border_fill(
        &mut self,
        left: DocBorder,
        right: DocBorder,
        top: DocBorder,
        bottom: DocBorder,
        fill_color: Option<u32>,
    ) -> i32 {
        let key = (left, right, top, bottom, fill_color);
        if let Some(&id) = self.border_map.get(&key) {
            return id;
        }
        let id = (self.doc.border_fills.len() + 1) as i32;
        self.doc.border_fills.push(BorderFill {
            id,
            left: to_model_border(left),
            right: to_model_border(right),
            top: to_model_border(top),
            bottom: to_model_border(bottom),
            fill_color,
            ..BorderFill::default()
        });
        self.border_map.insert(key, id);
        id
    }

    fn flush_table(&mut self, paragraphs: &mut Vec<Paragraph>, rows: &mut Vec<DocTableRow>) {
        if rows.is_empty() {
            return;
        }
        let taken = std::mem::take(rows);
        let cell_max = taken.iter().map(|r| r.cells.len()).max().unwrap_or(0);
        let max_cols = if cell_max > 0 {
            cell_max
        } else {
            taken
                .iter()
                .map(|r| r.col_widths_twips.len())
                .max()
                .unwrap_or(1)
                .max(1)
        };
        let table_left = taken
            .iter()
            .find(|r| !r.col_widths_twips.is_empty())
            .map(|r| r.table_left_twips)
            .unwrap_or(0);
        let max_tbl_w = if table_left < 0 {
            (self.body_w - f64::from(table_left) * TWIP_TO_HWPUNIT * 2.0)
                .min(self.page.width - 1000.0)
                .max(self.body_w)
        } else {
            self.body_w
        };
        let mut col_widths = vec![(self.body_w / max_cols as f64).max(800.0); max_cols];
        if let Some(row) = taken.iter().find(|r| r.col_widths_twips.len() >= max_cols) {
            let scaled: Vec<f64> = row.col_widths_twips[..max_cols]
                .iter()
                .map(|&w| f64::from(w) * TWIP_TO_HWPUNIT)
                .collect();
            let sum: f64 = scaled.iter().sum();
            if sum > 0.0 {
                let factor = if sum > max_tbl_w {
                    max_tbl_w / sum
                } else {
                    1.0
                };
                for (slot, w) in col_widths.iter_mut().zip(scaled) {
                    *slot = (w * factor).max(500.0);
                }
            }
        }
        let total_w: f64 = col_widths.iter().sum();
        let row_cnt = taken.len();
        let mut cells = Vec::new();
        let mut total_h = 0.0f64;
        for (r_idx, row) in taken.into_iter().enumerate() {
            let rh = if row.row_height_twips > 0 {
                (f64::from(row.row_height_twips) * TWIP_TO_HWPUNIT).clamp(600.0, 40000.0)
            } else {
                1500.0
            };
            total_h += rh;
            for (c_idx, &width) in col_widths.iter().enumerate().take(max_cols) {
                let paras = row.cells.get(c_idx).cloned().unwrap_or_default();
                let cell_ovr = row.cell_borders.get(c_idx).copied().unwrap_or([None; 4]);
                let has_ovr = cell_ovr.iter().any(Option::is_some);
                let fill_color = row.cell_shadings.get(c_idx).copied().flatten();
                let border_fill_id =
                    if row.table_borders.is_none() && !has_ovr && fill_color.is_none() {
                        1
                    } else {
                        let tb = row.table_borders;
                        let fallback = if tb.is_some() || has_ovr {
                            DocBorder::default()
                        } else {
                            DocBorder::solid()
                        };
                        let top = cell_ovr[0].unwrap_or_else(|| {
                            tb.map_or(fallback, |b| if r_idx == 0 { b.top } else { b.inside_h })
                        });
                        let left = cell_ovr[1].unwrap_or_else(|| {
                            tb.map_or(fallback, |b| if c_idx == 0 { b.left } else { b.inside_v })
                        });
                        let bottom = cell_ovr[2].unwrap_or_else(|| {
                            tb.map_or(fallback, |b| {
                                if r_idx + 1 == row_cnt {
                                    b.bottom
                                } else {
                                    b.inside_h
                                }
                            })
                        });
                        let right = cell_ovr[3].unwrap_or_else(|| {
                            tb.map_or(fallback, |b| {
                                if c_idx + 1 == max_cols {
                                    b.right
                                } else {
                                    b.inside_v
                                }
                            })
                        });
                        self.intern_border_fill(left, right, top, bottom, fill_color)
                    };
                cells.push(Cell {
                    col: c_idx as i32,
                    row: r_idx as i32,
                    col_span: 1,
                    row_span: 1,
                    width,
                    height: rh,
                    border_fill_id,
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
            }
        }
        let left_shift = if table_left < -150 {
            f64::from(table_left) * TWIP_TO_HWPUNIT
        } else {
            0.0
        };
        let out_margins = if left_shift != 0.0 {
            Margins {
                left: left_shift,
                right: -left_shift,
                ..Margins::default()
            }
        } else {
            Margins::default()
        };
        let table = Table {
            rows: row_cnt as i32,
            cols: max_cols as i32,
            width: total_w,
            height: total_h,
            pos: Pos {
                treat_as_char: true,
                ..Pos::default()
            },
            out_margins,
            border_fill_id: 1,
            cells,
            ..Table::default()
        };
        paragraphs.push(Paragraph {
            para_pr_id: 0,
            runs: vec![Run {
                char_pr_id: 0,
                items: vec![RunItem::Table(Box::new(table))],
                supscript: false,
            }],
            ..Paragraph::default()
        });
    }

    fn build_range(&mut self, start: usize, end: usize, is_body: bool) -> Vec<Paragraph> {
        let base_cf = CharFmt::base();
        let base_pf = ParaFmt::base();
        let mut paragraphs: Vec<Paragraph> = Vec::new();
        let mut table_rows: Vec<DocTableRow> = Vec::new();
        let mut cur_row: Vec<Vec<Paragraph>> = Vec::new();
        let mut cur_cell_paras: Vec<Paragraph> = Vec::new();
        let mut cur_runs: Vec<Run> = Vec::new();
        let mut cur_str = String::new();
        let mut cur_char_pr = 0i32;
        let mut pending_page_break = false;
        let mut field_depth = 0usize;
        let mut field_stack: Vec<(bool, String, bool)> = Vec::new();
        let mut list_counters: BTreeMap<(u16, u8), i32> = BTreeMap::new();

        let mut next_list_label = |ilfo: u16, ilvl: u8| -> Option<String> {
            if ilfo == 0 {
                return None;
            }
            let lsid = *self.fmt.lfos.get(usize::from(ilfo - 1))?;
            let list = self.fmt.lists.iter().find(|l| l.lsid == lsid)?;
            let lvl = list
                .levels
                .get(usize::from(ilvl))
                .or_else(|| list.levels.first())?;
            if lvl.nfc == 255 {
                return None;
            }
            if lvl.nfc == 23 {
                let bullet = match lvl.text.as_str() {
                    "" | "\u{F0B7}" => "•".to_string(),
                    "\u{F0A7}" => "▪".to_string(),
                    "\u{F0D8}" => "▸".to_string(),
                    "o" => "◦".to_string(),
                    other => other.to_string(),
                };
                return Some(format!("{bullet} "));
            }
            for deeper in (ilvl + 1)..9 {
                list_counters.remove(&(ilfo, deeper));
            }
            let counter = list_counters
                .entry((ilfo, ilvl))
                .and_modify(|c| *c += 1)
                .or_insert(lvl.start_at);
            let formatted = format_doc_list_num(*counter, lvl.nfc);
            let mut label = String::new();
            let mut replaced = false;
            for ch in lvl.text.chars() {
                if (ch as u32) < 9 {
                    let ref_lvl = ch as u8;
                    if ref_lvl == ilvl {
                        label.push_str(&formatted);
                    } else if let Some(&prev) = list_counters.get(&(ilfo, ref_lvl)) {
                        let ref_nfc = list
                            .levels
                            .get(usize::from(ref_lvl))
                            .map(|l| l.nfc)
                            .unwrap_or(0);
                        label.push_str(&format_doc_list_num(prev, ref_nfc));
                    } else {
                        label.push_str(&formatted);
                    }
                    replaced = true;
                } else {
                    label.push(ch);
                }
            }
            if !replaced {
                if label.is_empty() {
                    label = format!("{formatted}.");
                } else {
                    label = format!("{formatted}{label}");
                }
            }
            Some(format!("{label} "))
        };

        let flush_str = |runs: &mut Vec<Run>, char_pr_id: i32, buf: &mut String| {
            if buf.is_empty() {
                return;
            }
            let s = std::mem::take(buf);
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

        let clamped_end = end.min(self.chars.len());
        let clamped_start = start.min(clamped_end);
        for cp in clamped_start..clamped_end {
            let ch = self.chars[cp];
            let fc = fc_for_cp(self.pieces, cp);
            let raw_cf = fc
                .and_then(|f| lookup_chpx(&self.fmt.chpx, f))
                .unwrap_or(&base_cf);
            let para_istd = fc
                .and_then(|f| lookup_papx(&self.fmt.papx, f))
                .map(|p| p.istd)
                .unwrap_or(0);
            let mut merged_cf = raw_cf.clone();
            if para_istd > 0 {
                if let Some(Some(sb)) = self.fmt.styles.get(usize::from(para_istd)) {
                    if !merged_cf.bold_set && sb.ch.bold_set {
                        merged_cf.bold = sb.ch.bold;
                    }
                    if !merged_cf.italic_set && sb.ch.italic_set {
                        merged_cf.italic = sb.ch.italic;
                    }
                    if !merged_cf.underline_set && sb.ch.underline_set {
                        merged_cf.underline = sb.ch.underline;
                    }
                    if !merged_cf.hps_set && sb.ch.hps_set {
                        merged_cf.hps = sb.ch.hps;
                    }
                    if !merged_cf.color_set && sb.ch.color_set {
                        merged_cf.color = sb.ch.color;
                    }
                }
            }
            if merged_cf.revised_del && !self.fmt.show_revisions && ch >= ' ' {
                continue;
            }
            if !self.fmt.show_revisions {
                merged_cf.revised_ins = false;
            }
            let in_hyperlink = field_stack
                .iter()
                .any(|(res, instr, _)| *res && instr.to_ascii_uppercase().contains("HYPERLINK"));
            if in_hyperlink {
                if merged_cf.color == 0 {
                    merged_cf.color = 0x0000FF;
                }
                merged_cf.underline = true;
            }
            let cid = self.intern_char(&merged_cf);
            if cid != cur_char_pr {
                flush_str(&mut cur_runs, cur_char_pr, &mut cur_str);
                cur_char_pr = cid;
            }
            match ch {
                '\u{0013}' => {
                    field_depth += 1;
                    field_stack.push((false, String::new(), false));
                }
                '\u{0014}' => {
                    if let Some((in_res, instr, emitted)) = field_stack.last_mut() {
                        *in_res = true;
                        if !*emitted {
                            if let Some(kind) = doc_field_auto_num(instr) {
                                flush_str(&mut cur_runs, cur_char_pr, &mut cur_str);
                                push_item(
                                    &mut cur_runs,
                                    cur_char_pr,
                                    RunItem::AutoNum(kind.to_string()),
                                );
                                *emitted = true;
                            }
                        }
                    }
                }
                '\u{0015}' => {
                    field_depth = field_depth.saturating_sub(1);
                    if let Some((_, instr, emitted)) = field_stack.pop() {
                        if !emitted {
                            if let Some(kind) = doc_field_auto_num(&instr) {
                                flush_str(&mut cur_runs, cur_char_pr, &mut cur_str);
                                push_item(
                                    &mut cur_runs,
                                    cur_char_pr,
                                    RunItem::AutoNum(kind.to_string()),
                                );
                            }
                        }
                    }
                }
                c if field_depth > 0
                    && field_stack
                        .last()
                        .is_some_and(|(in_res, _, emitted)| !*in_res || *emitted) =>
                {
                    if let Some((in_res, instr, _)) = field_stack.last_mut() {
                        if !*in_res && instr.len() < 256 && c >= ' ' {
                            instr.push(c);
                        }
                    }
                }
                '\u{0002}' if is_body => {
                    if let Some(&(f_start, f_end)) = self.fmt.footnotes.get(&cp) {
                        flush_str(&mut cur_runs, cur_char_pr, &mut cur_str);
                        let note_paras = self.build_range(f_start, f_end, false);
                        if !note_paras.is_empty() {
                            self.note_seq += 1;
                            push_item(
                                &mut cur_runs,
                                cur_char_pr,
                                RunItem::Note(Box::new(Note {
                                    endnote: false,
                                    number: self.note_seq,
                                    seq: self.note_seq,
                                    paragraphs: note_paras,
                                    ..Note::default()
                                })),
                            );
                        }
                    }
                }
                '\u{0001}' => {
                    if let (Some(ds), Some(loc)) = (self.data_stream, merged_cf.pic_location) {
                        if let Some((img_bytes, w, h)) = extract_picf_image(ds, loc) {
                            flush_str(&mut cur_runs, cur_char_pr, &mut cur_str);
                            let id = format!("doc_img_{}", self.doc.bins.len() + 1);
                            self.doc.bins.push(Blob {
                                id: id.clone(),
                                kind: BlobKind::Picture,
                                data: Arc::new(img_bytes),
                            });
                            push_item(
                                &mut cur_runs,
                                cur_char_pr,
                                RunItem::Picture(Box::new(Picture {
                                    width: w,
                                    height: h,
                                    pos: Pos {
                                        treat_as_char: true,
                                        ..Pos::default()
                                    },
                                    binary_id: id,
                                    ..Picture::default()
                                })),
                            );
                        }
                    }
                }
                '\u{0008}' => {
                    if !self.fmt.store_blips.is_empty() {
                        let blip_idx = self.shape_idx % self.fmt.store_blips.len();
                        let spa = self
                            .fmt
                            .shapes
                            .iter()
                            .find(|s| s.cp == cp)
                            .or_else(|| self.fmt.shapes.get(self.shape_idx));
                        self.shape_idx += 1;
                        let w = spa
                            .map(|s| {
                                (f64::from(s.width_twips) * TWIP_TO_HWPUNIT).clamp(500.0, 50000.0)
                            })
                            .unwrap_or(14000.0);
                        let h = spa
                            .map(|s| {
                                (f64::from(s.height_twips) * TWIP_TO_HWPUNIT).clamp(500.0, 68000.0)
                            })
                            .unwrap_or(14000.0);
                        flush_str(&mut cur_runs, cur_char_pr, &mut cur_str);
                        let id = format!("doc_shp_{}", self.doc.bins.len() + 1);
                        self.doc.bins.push(Blob {
                            id: id.clone(),
                            kind: BlobKind::Picture,
                            data: Arc::new(self.fmt.store_blips[blip_idx].clone()),
                        });
                        push_item(
                            &mut cur_runs,
                            cur_char_pr,
                            RunItem::Picture(Box::new(Picture {
                                width: w,
                                height: h,
                                pos: Pos {
                                    treat_as_char: true,
                                    ..Pos::default()
                                },
                                binary_id: id,
                                ..Picture::default()
                            })),
                        );
                    }
                }
                '\u{0007}' => {
                    flush_str(&mut cur_runs, cur_char_pr, &mut cur_str);
                    let pf = fc
                        .and_then(|f| lookup_papx(&self.fmt.papx, f))
                        .unwrap_or(&base_pf);
                    let pid = self.intern_para(pf);
                    let is_row_mark = pf.is_row_end
                        || !pf.col_widths_twips.is_empty()
                        || (!pf.in_table && cur_runs.is_empty() && cur_cell_paras.is_empty());
                    if is_row_mark {
                        if !cur_runs.is_empty() {
                            cur_cell_paras.push(Paragraph {
                                para_pr_id: pid,
                                runs: std::mem::take(&mut cur_runs),
                                ..Paragraph::default()
                            });
                            cur_row.push(std::mem::take(&mut cur_cell_paras));
                        }
                        if !cur_row.is_empty() {
                            table_rows.push(DocTableRow {
                                cells: std::mem::take(&mut cur_row),
                                col_widths_twips: pf.col_widths_twips.clone(),
                                table_left_twips: pf.table_left_twips,
                                row_height_twips: pf.row_height_twips,
                                table_borders: pf.table_borders,
                                cell_borders: pf.cell_borders.clone(),
                                cell_shadings: pf.cell_shadings.clone(),
                            });
                        } else if !pf.col_widths_twips.is_empty() {
                            if let Some(last) = table_rows.last_mut() {
                                if last.col_widths_twips.is_empty() {
                                    last.col_widths_twips = pf.col_widths_twips.clone();
                                    last.table_left_twips = pf.table_left_twips;
                                    if last.row_height_twips == 0 {
                                        last.row_height_twips = pf.row_height_twips;
                                    }
                                    if last.table_borders.is_none() {
                                        last.table_borders = pf.table_borders;
                                    }
                                    if last.cell_borders.is_empty() {
                                        last.cell_borders = pf.cell_borders.clone();
                                    }
                                    if last.cell_shadings.is_empty() {
                                        last.cell_shadings = pf.cell_shadings.clone();
                                    }
                                }
                            } else {
                                table_rows.push(DocTableRow {
                                    cells: vec![Vec::new(); pf.col_widths_twips.len()],
                                    col_widths_twips: pf.col_widths_twips.clone(),
                                    table_left_twips: pf.table_left_twips,
                                    row_height_twips: pf.row_height_twips,
                                    table_borders: pf.table_borders,
                                    cell_borders: pf.cell_borders.clone(),
                                    cell_shadings: pf.cell_shadings.clone(),
                                });
                            }
                        }
                    } else if cur_runs.is_empty() && cur_cell_paras.is_empty() {
                        cur_row.push(vec![Paragraph {
                            para_pr_id: pid,
                            ..Paragraph::default()
                        }]);
                    } else {
                        if !cur_runs.is_empty() {
                            cur_cell_paras.push(Paragraph {
                                para_pr_id: pid,
                                runs: std::mem::take(&mut cur_runs),
                                ..Paragraph::default()
                            });
                        }
                        cur_row.push(std::mem::take(&mut cur_cell_paras));
                    }
                }
                '\r' => {
                    flush_str(&mut cur_runs, cur_char_pr, &mut cur_str);
                    let pf = fc
                        .and_then(|f| lookup_papx(&self.fmt.papx, f))
                        .unwrap_or(&base_pf);
                    let pid = self.intern_para(pf);
                    let mut runs = std::mem::take(&mut cur_runs);
                    if pf.ilfo > 0 {
                        if let Some(label) = next_list_label(pf.ilfo, pf.ilvl) {
                            let label_cid =
                                runs.first().map(|r| r.char_pr_id).unwrap_or(cur_char_pr);
                            runs.insert(
                                0,
                                Run {
                                    char_pr_id: label_cid,
                                    items: vec![RunItem::Text(label)],
                                    supscript: false,
                                },
                            );
                        }
                    }
                    if !cur_row.is_empty() || !table_rows.is_empty() {
                        if !cur_row.is_empty() {
                            table_rows.push(DocTableRow {
                                cells: std::mem::take(&mut cur_row),
                                col_widths_twips: pf.col_widths_twips.clone(),
                                table_left_twips: pf.table_left_twips,
                                row_height_twips: pf.row_height_twips,
                                table_borders: pf.table_borders,
                                cell_borders: pf.cell_borders.clone(),
                                cell_shadings: pf.cell_shadings.clone(),
                            });
                        }
                        self.flush_table(&mut paragraphs, &mut table_rows);
                    }
                    paragraphs.push(Paragraph {
                        para_pr_id: pid,
                        runs,
                        page_break: std::mem::take(&mut pending_page_break) || pf.page_break_before,
                        ..Paragraph::default()
                    });
                }
                '\u{000C}' => {
                    flush_str(&mut cur_runs, cur_char_pr, &mut cur_str);
                    let pf = fc
                        .and_then(|f| lookup_papx(&self.fmt.papx, f))
                        .unwrap_or(&base_pf);
                    let pid = self.intern_para(pf);
                    if !cur_runs.is_empty() {
                        paragraphs.push(Paragraph {
                            para_pr_id: pid,
                            runs: std::mem::take(&mut cur_runs),
                            page_break: std::mem::take(&mut pending_page_break),
                            ..Paragraph::default()
                        });
                    }
                    pending_page_break = true;
                }
                '\u{000B}' => {
                    flush_str(&mut cur_runs, cur_char_pr, &mut cur_str);
                    push_item(&mut cur_runs, cur_char_pr, RunItem::LineBreak);
                }
                '\t' => {
                    flush_str(&mut cur_runs, cur_char_pr, &mut cur_str);
                    push_item(&mut cur_runs, cur_char_pr, RunItem::Tab);
                }
                c if c >= ' ' => {
                    if merged_cf.small_caps {
                        for uc in c.to_uppercase() {
                            cur_str.push(uc);
                        }
                    } else {
                        cur_str.push(c);
                    }
                }
                _ => {}
            }
        }
        flush_str(&mut cur_runs, cur_char_pr, &mut cur_str);
        if !cur_row.is_empty() {
            table_rows.push(DocTableRow {
                cells: cur_row,
                col_widths_twips: Vec::new(),
                table_left_twips: 0,
                row_height_twips: 0,
                table_borders: None,
                cell_borders: Vec::new(),
                cell_shadings: Vec::new(),
            });
        }
        self.flush_table(&mut paragraphs, &mut table_rows);
        if !cur_runs.is_empty() {
            paragraphs.push(Paragraph {
                para_pr_id: 0,
                runs: cur_runs,
                page_break: pending_page_break,
                ..Paragraph::default()
            });
        }
        paragraphs
    }
}

fn to_model_border(b: DocBorder) -> Border {
    if b.kind == "NONE" || b.width_eighths == 0 {
        return Border {
            border_type: "NONE".to_string(),
            width: 0.0,
            color: 0,
        };
    }
    let width_mm = (f64::from(b.width_eighths) / 8.0 * 0.3528).clamp(0.12, 4.0);
    Border {
        border_type: b.kind.to_string(),
        width: width_mm,
        color: b.color,
    }
}

fn doc_field_auto_num(instr: &str) -> Option<&'static str> {
    let head = instr.split_whitespace().next()?;
    if head.eq_ignore_ascii_case("PAGE") {
        Some("PAGE")
    } else if head.eq_ignore_ascii_case("NUMPAGES") || head.eq_ignore_ascii_case("SECTIONPAGES") {
        Some("TOTAL_PAGE")
    } else {
        None
    }
}

fn build_document_formatted(
    full_text: &str,
    body_end: usize,
    pieces: &[Piece],
    fmt: &DocFormatting,
    data_stream: Option<&[u8]>,
) -> Document {
    let mut doc = Document::default();
    let mut faces: Vec<FontFace> = if fmt.fonts.is_empty() {
        vec![FontFace::new("Times New Roman")]
    } else {
        fmt.fonts
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let mut f = FontFace::new(name.clone());
                f.id = i as i32;
                f
            })
            .collect()
    };
    if faces.is_empty() {
        faces.push(FontFace::new("Times New Roman"));
    }
    let font_count = faces.len() as i32;
    for lang in DocBuilder::LANGS {
        doc.font_faces.insert(lang.to_string(), faces.clone());
    }
    let solid = Border {
        border_type: "SOLID".to_string(),
        width: 0.12,
        color: 0,
    };
    doc.border_fills.push(BorderFill {
        id: 1,
        left: solid.clone(),
        right: solid.clone(),
        top: solid.clone(),
        bottom: solid,
        ..BorderFill::default()
    });
    let page = fmt.page.clone();
    let body_w = (page.width - page.margin_left - page.margin_right - page.gutter).max(10000.0);
    let mut builder = DocBuilder {
        doc,
        font_count,
        char_map: BTreeMap::new(),
        para_map: BTreeMap::new(),
        border_map: BTreeMap::new(),
        chars: full_text.chars().collect(),
        pieces,
        fmt,
        data_stream,
        page,
        body_w,
        shape_idx: 0,
        note_seq: 0,
    };
    builder.intern_char(&CharFmt::base());
    builder.intern_para(&ParaFmt::base());

    let mut paragraphs = builder.build_range(0, body_end, true);
    if paragraphs.is_empty() {
        paragraphs.push(Paragraph::default());
    }
    let header = fmt
        .header_range
        .map(|(a, b)| builder.build_range(a, b, false))
        .unwrap_or_default();
    let footer = fmt
        .footer_range
        .map(|(a, b)| builder.build_range(a, b, false))
        .unwrap_or_default();
    let mut page = builder.page;
    if !header.is_empty() {
        let dist = (720.0 * TWIP_TO_HWPUNIT).min(page.margin_top);
        page.header = (page.margin_top - dist).max(0.0);
        page.margin_top = dist;
    }
    if !footer.is_empty() {
        let dist = (720.0 * TWIP_TO_HWPUNIT).min(page.margin_bottom);
        page.footer = (page.margin_bottom - dist).max(0.0);
        page.margin_bottom = dist;
    }

    builder.doc.sections.push(Section {
        page,
        columns: fmt.columns.max(1),
        column_gap: fmt.column_gap,
        tab_stop: 3600.0,
        paragraphs,
        header,
        footer,
        ..Section::default()
    });
    builder.doc.sanitize_non_finite();
    builder.doc
}

fn format_doc_list_num(n: i32, nfc: u8) -> String {
    let u = n.max(1) as usize;
    match nfc {
        1 => to_roman(u, true),
        2 => to_roman(u, false),
        3 => to_alpha(u, true),
        4 => to_alpha(u, false),
        _ => n.to_string(),
    }
}

fn to_roman(mut n: usize, upper: bool) -> String {
    const TABLE: &[(usize, &str)] = &[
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
    ];
    let mut s = String::new();
    for &(val, sym) in TABLE {
        while n >= val {
            s.push_str(sym);
            n -= val;
        }
    }
    if upper {
        s
    } else {
        s.to_ascii_lowercase()
    }
}

fn to_alpha(n: usize, upper: bool) -> String {
    let base = if upper { b'A' } else { b'a' };
    let idx = ((n.saturating_sub(1)) % 26) as u8;
    char::from(base + idx).to_string()
}

fn parse_summary_info(data: &[u8]) -> Metadata {
    let mut meta = Metadata::default();
    if data.len() < 48 || read_u16(data, 0) != Some(0xFFFE) {
        return meta;
    }
    let section_count = read_u32(data, 24).unwrap_or(0);
    if section_count == 0 {
        return meta;
    }
    let sec_offset = read_u32(data, 44).unwrap_or(0) as usize;
    let Some(sec) = data.get(sec_offset..) else {
        return meta;
    };
    let prop_count = read_u32(sec, 4).unwrap_or(0).min(64) as usize;
    for i in 0..prop_count {
        let Some(pid) = read_u32(sec, 8 + i * 8) else {
            break;
        };
        let Some(poff) = read_u32(sec, 12 + i * 8) else {
            break;
        };
        let poff = poff as usize;
        let Some(vt) = read_u32(sec, poff) else {
            continue;
        };
        let text = match vt {
            30 => {
                let len = read_u32(sec, poff + 4).unwrap_or(0) as usize;
                sec.get(poff + 8..poff + 8 + len).and_then(|s| {
                    let s = s.split(|&b| b == 0).next().unwrap_or(s);
                    let (dec, _, _) = WINDOWS_1252.decode(s);
                    non_empty(&dec)
                })
            }
            31 => {
                let count = read_u32(sec, poff + 4).unwrap_or(0) as usize;
                sec.get(poff + 8..poff + 8 + count.saturating_mul(2))
                    .and_then(|s| {
                        let units = s
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|c| u16::from_le_bytes(*c))
                            .take_while(|&u| u != 0);
                        let decoded: String =
                            char::decode_utf16(units).filter_map(Result::ok).collect();
                        non_empty(&decoded)
                    })
            }
            _ => None,
        };
        match pid {
            2 => meta.title = text,
            3 => meta.subject = text,
            4 => meta.author = text,
            5 => meta.keywords = text,
            6 => meta.comments = text,
            8 => meta.last_author = text,
            _ => {}
        }
    }
    meta
}

fn read_u16(data: &[u8], offset: usize) -> Option<u16> {
    let b = data.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_le_bytes([b[0], b[1]]))
}

fn read_u32(data: &[u8], offset: usize) -> Option<u32> {
    let b = data.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_rows_align_without_shifting_after_double_row_marks() {
        let doc = build_document("ID\x07Status\x07\x07\x071\x07Done\x07\x07\x07\r");
        let table = doc.sections[0].paragraphs[0]
            .runs
            .iter()
            .flat_map(|r| &r.items)
            .find_map(|i| match i {
                RunItem::Table(t) => Some(t),
                _ => None,
            })
            .expect("table");
        assert_eq!(table.rows, 2);
        assert_eq!(table.cols, 2);
        let cell_text = |r: i32, c: i32| -> String {
            table
                .cells
                .iter()
                .find(|cell| cell.row == r && cell.col == c)
                .map(|cell| {
                    cell.paragraphs
                        .iter()
                        .flat_map(|p| &p.runs)
                        .flat_map(|run| &run.items)
                        .filter_map(|item| match item {
                            RunItem::Text(s) => Some(s.as_str()),
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        assert_eq!(cell_text(0, 0), "ID");
        assert_eq!(cell_text(0, 1), "Status");
        assert_eq!(cell_text(1, 0), "1");
        assert_eq!(cell_text(1, 1), "Done");
    }

    #[test]
    fn field_instructions_are_stripped_and_results_kept() {
        let doc = build_document("See \x13 HYPERLINK \"https://example.com\" \x14Example\x15.\r");
        let text: String = doc.sections[0].paragraphs[0]
            .runs
            .iter()
            .flat_map(|r| &r.items)
            .filter_map(|i| match i {
                RunItem::Text(s) => Some(s.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(text, "See Example.");
        let link_pr = doc.sections[0].paragraphs[0]
            .runs
            .iter()
            .find(|r| {
                r.items
                    .iter()
                    .any(|i| matches!(i, RunItem::Text(t) if t.contains("Example")))
            })
            .and_then(|r| doc.char_prs.get(r.char_pr_id as usize))
            .expect("hyperlink char_pr");
        assert_eq!(link_pr.text_color, 0x0000FF);
        assert_eq!(link_pr.underline, "BOTTOM");
    }

    #[test]
    fn builds_footnotes_and_table_borders_from_doc_formatting() {
        let mut footnotes = BTreeMap::new();
        footnotes.insert(4, (6, 16));
        let mut row_pf = ParaFmt::base();
        row_pf.is_row_end = true;
        row_pf.col_widths_twips = vec![2000];
        row_pf.table_borders = Some(TableBorders {
            top: DocBorder {
                kind: "DOUBLE_SLIM",
                width_eighths: 8,
                color: 0x0000FF,
            },
            bottom: DocBorder {
                kind: "DASH",
                width_eighths: 6,
                color: 0xFF0000,
            },
            left: DocBorder::default(),
            right: DocBorder::solid(),
            inside_h: DocBorder::solid(),
            inside_v: DocBorder::solid(),
        });
        row_pf.cell_shadings = vec![Some(0xFFEECC)];
        let fmt = DocFormatting {
            page: format::default_word_page(),
            columns: 1,
            column_gap: 3600.0,
            fonts: Vec::new(),
            styles: Vec::new(),
            show_revisions: false,
            chpx: Vec::new(),
            papx: vec![format::PapxRun {
                fc0: 3,
                fc1: 5,
                fmt: row_pf,
            }],
            lists: Vec::new(),
            lfos: Vec::new(),
            shapes: Vec::new(),
            store_blips: Vec::new(),
            header_range: None,
            footer_range: None,
            footnotes,
        };
        let pieces = vec![Piece {
            cp0: 0,
            cp1: 16,
            fc_start: 0,
            compressed: true,
        }];
        let doc = build_document_formatted("Hi\x07\x07\x02\r\x02Note text", 6, &pieces, &fmt, None);
        let paras = &doc.sections[0].paragraphs;
        let tbl = paras[0]
            .runs
            .iter()
            .flat_map(|r| &r.items)
            .find_map(|i| match i {
                RunItem::Table(t) => Some(t),
                _ => None,
            })
            .expect("table");
        let bf = doc
            .border_fills
            .iter()
            .find(|b| b.id == tbl.cells[0].border_fill_id)
            .expect("cell border fill");
        assert_eq!(bf.top.border_type, "DOUBLE_SLIM");
        assert_eq!(bf.top.color, 0x0000FF);
        assert_eq!(bf.bottom.border_type, "DASH");
        assert_eq!(bf.left.border_type, "NONE");
        assert_eq!(bf.fill_color, Some(0xFFEECC));

        let note = paras
            .iter()
            .flat_map(|p| &p.runs)
            .flat_map(|r| &r.items)
            .find_map(|i| match i {
                RunItem::Note(n) => Some(n),
                _ => None,
            })
            .expect("footnote");
        let note_text: String = note.paragraphs[0]
            .runs
            .iter()
            .flat_map(|r| &r.items)
            .filter_map(|i| match i {
                RunItem::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(note_text, "Note text");
    }
}

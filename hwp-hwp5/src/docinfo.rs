use hwp_model::normalize::{paragraph_length, SHAPE_LINE_TYPES};
use std::collections::BTreeMap;

use hwp_model::model::{
    Border, BorderFill, Bullet, CharPr, Document, FontFace, HwpUnit, Margins, MemoShape, Numbering,
    NumberingHead, ParaHead, ParaPr, Style, TabPr, TabStop,
};
use hwp_model::report::{Warning, WarningKind};

use super::control::{rgb as color_ref, BORDER_WIDTHS};
use super::reader::BinReader;
use super::record::Record;
use super::tags::{
    T_BIN_DATA, T_BORDER_FILL, T_BULLET, T_CHAR_SHAPE, T_FACE_NAME, T_ID_MAPPINGS, T_MEMO_SHAPE,
    T_NUMBERING, T_PARA_SHAPE, T_STYLE, T_TAB_DEF, T_TRACK_CHANGE_CONTENT,
};

const LANGS: [&str; 7] = [
    "hangul", "latin", "hanja", "japanese", "other", "symbol", "user",
];
const MAX_DEFINITIONS: usize = 262_144;
const NUMBERING_HEAD_PREFIX: usize = 14;

#[derive(Default)]
struct Tally {
    seen: usize,
    short: usize,
}

pub(crate) struct NumberingHeadRecord {
    pub(crate) attr: u32,
    width_adjust: i16,
    text_offset: i16,
    char_pr: u32,
    text: String,
}

pub(crate) fn numbering_head(reader: &mut BinReader<'_>) -> Option<NumberingHeadRecord> {
    if reader.remaining() < NUMBERING_HEAD_PREFIX {
        return None;
    }
    let attr = reader.u32();
    let width_adjust = reader.i16();
    let text_offset = reader.i16();
    let char_pr = reader.u32();
    let length = usize::from(reader.u16());
    if reader.remaining() / 2 < length {
        reader.skip(reader.remaining());
        return None;
    }
    Some(NumberingHeadRecord {
        attr,
        width_adjust,
        text_offset,
        char_pr,
        text: reader.utf16(length),
    })
}

fn definition_prefix<D: AsRef<[u8]>>(record: &Record<D>) -> Option<(&'static str, usize)> {
    Some(match record.tag {
        T_BIN_DATA if matches!(record.reader().u16() & 0xF, 1 | 2) => ("BIN_DATA", 4),
        T_BIN_DATA => ("BIN_DATA", 2),
        T_FACE_NAME => ("FACE_NAME", 3),
        T_BORDER_FILL => ("BORDER_FILL", 36),
        T_CHAR_SHAPE => ("CHAR_SHAPE", 64),
        T_TAB_DEF => ("TAB_DEF", 8),
        T_NUMBERING => ("NUMBERING", NUMBERING_HEAD_PREFIX),
        T_BULLET => ("BULLET", 14),
        T_PARA_SHAPE => ("PARA_SHAPE", 34),
        T_STYLE => ("STYLE", 12),
        T_MEMO_SHAPE => ("MEMO_SHAPE", 22),
        _ => return None,
    })
}
#[derive(Debug, Clone, Default)]
pub struct BinDataStreams {
    pub names: BTreeMap<u32, String>,
    pub compression: BTreeMap<u32, u8>,
}

pub(super) fn bin_stream_entry<R>(file: &cfb::CompoundFile<R>, name: &str) -> Option<cfb::Entry> {
    if name.contains(['/', '\\']) {
        return None;
    }
    let entry = file.entry(format!("/BinData/{name}")).ok()?;
    entry.is_stream().then_some(entry)
}

pub fn parse_doc_info(
    records: &[Record],
    version: u32,
    document: &mut Document,
    warnings: &mut Vec<Warning>,
) -> BinDataStreams {
    let mut all = Vec::new();
    flatten(records, &mut all);
    parse_flat_doc_info(all.iter().copied(), version, document, warnings)
}

pub(super) fn parse_flat_doc_info<'r, D: AsRef<[u8]> + 'r>(
    all: impl Iterator<Item = &'r Record<D>> + Clone,
    version: u32,
    document: &mut Document,
    warnings: &mut Vec<Warning>,
) -> BinDataStreams {
    document.track_changes |= all
        .clone()
        .any(|record| record.tag == T_TRACK_CHANGE_CONTENT);

    let mut face_counts = [0usize; 7];
    if let Some(id_mappings) = all.clone().find(|record| record.tag == T_ID_MAPPINGS) {
        let mut reader = id_mappings.reader();
        let _ = reader.u32();
        for count in &mut face_counts {
            *count = reader.u32() as usize;
        }
    }

    let mut face_lang = 0usize;
    let mut lang_seen = 0usize;
    let mut bin_index = 1u32;
    let mut char_pr_index = 0i32;
    let mut para_pr_index = 0i32;
    let mut border_fill_index = 1i32;
    let mut numbering_index = 1i32;
    let mut bullet_index = 1i32;
    let mut style_index = 0i32;
    let mut tab_index = 0i32;
    let mut bins = BinDataStreams::default();
    let mut tallies: BTreeMap<&str, Tally> = BTreeMap::new();

    for record in all {
        let Some((kind, prefix)) = definition_prefix(record) else {
            continue;
        };
        let tally = tallies.entry(kind).or_default();
        tally.seen += 1;
        if tally.seen > MAX_DEFINITIONS {
            continue;
        }
        let body = (record.data.as_ref().len() >= prefix).then(|| record.reader());
        tally.short += usize::from(body.is_none());
        match record.tag {
            T_BIN_DATA => {
                if let Some(mut reader) = body {
                    let attr = reader.u16();
                    let kind = attr & 0xF;
                    if kind == 0 {
                        let _ = reader.hwp_string();
                        let _ = reader.hwp_string();
                        warnings.push(Warning::new(
                            WarningKind::LinkedPicture,
                            None,
                            "BinData is linked and has no embedded stream",
                        ));
                    }
                    if kind == 1 || kind == 2 {
                        let id = reader.u16();
                        let extension = reader.hwp_string();
                        bins.names
                            .insert(bin_index, format!("BIN{id:04X}.{extension}"));
                        bins.compression.insert(bin_index, ((attr >> 4) & 3) as u8);
                    }
                }
                bin_index = bin_index.saturating_add(1);
            }
            T_FACE_NAME => {
                while face_lang < LANGS.len() && lang_seen >= face_counts[face_lang] {
                    face_lang += 1;
                    lang_seen = 0;
                }
                let mut face = FontFace::new(String::new());
                if let Some(mut reader) = body {
                    let attr = reader.u8();
                    face.name = reader.hwp_string();
                    face.face_type = i32::from(attr & 0x03);
                    if attr & 0x80 != 0 {
                        face.alt_type = i32::from(reader.u8());
                        let alt = reader.hwp_string();
                        if !alt.is_empty() {
                            face.alt_name = Some(alt);
                        }
                    }
                    if attr & 0x40 != 0 {
                        reader.skip(10);
                    }
                    if attr & 0x20 != 0 {
                        let default = reader.hwp_string();
                        if !default.is_empty() {
                            face.default_name = Some(default);
                        }
                    }
                }
                if let Some(language) = LANGS.get(face_lang) {
                    face.id = lang_seen as i32;
                    document
                        .font_faces
                        .entry((*language).to_string())
                        .or_default()
                        .push(face);
                }
                lang_seen += 1;
            }
            T_BORDER_FILL => {
                let border_fill = match body {
                    Some(reader) => read_border_fill(border_fill_index, reader),
                    None => BorderFill {
                        id: border_fill_index,
                        ..BorderFill::default()
                    },
                };
                document.border_fills.push(border_fill);
                border_fill_index = border_fill_index.saturating_add(1);
            }
            T_CHAR_SHAPE => {
                let char_pr = match body {
                    Some(reader) => read_char_pr(char_pr_index, version, reader),
                    None => CharPr {
                        id: char_pr_index,
                        ..CharPr::default()
                    },
                };
                document.char_prs.push(char_pr);
                char_pr_index = char_pr_index.saturating_add(1);
            }
            T_TAB_DEF => {
                let mut tab_pr = TabPr {
                    id: tab_index,
                    ..TabPr::default()
                };
                if let Some(mut reader) = body {
                    let flags = reader.u32();
                    tab_pr.auto_left = flags & 1 != 0;
                    tab_pr.auto_right = flags & 2 != 0;
                    let count = (reader.u32() as usize).min(reader.remaining() / 8);
                    for _ in 0..count {
                        let position = reader.i32();
                        let kind = reader.u8();
                        let leader = reader.u8();
                        let _ = reader.u16();
                        let stop = TabStop {
                            position: f64::from(position) / 2.0,
                            kind: match kind {
                                0 => "LEFT",
                                1 => "RIGHT",
                                2 => "CENTER",
                                3 => "DECIMAL",
                                _ => "LEFT",
                            }
                            .to_string(),
                            leader: line_type(leader).to_string(),
                        };
                        if position >= 0 {
                            tab_pr.stops.push(stop);
                        }
                    }
                }
                document.tab_prs.push(tab_pr);
                tab_index = tab_index.saturating_add(1);
            }
            T_PARA_SHAPE => {
                let para_pr = match body {
                    Some(reader) => read_para_pr(para_pr_index, version, reader),
                    None => ParaPr {
                        id: para_pr_index,
                        ..ParaPr::default()
                    },
                };
                document.para_prs.push(para_pr);
                para_pr_index = para_pr_index.saturating_add(1);
            }
            T_NUMBERING => {
                let mut numbering = Numbering {
                    id: numbering_index,
                    ..Numbering::default()
                };
                if let Some(mut reader) = body {
                    for level in 1..=7 {
                        if reader.remaining() < NUMBERING_HEAD_PREFIX {
                            break;
                        }
                        let Some(head) = numbering_head(&mut reader) else {
                            warnings.push(Warning::new(
                                WarningKind::RecordTruncated,
                                None,
                                format!("DocInfo NUMBERING level {level} text is truncated"),
                            ));
                            break;
                        };
                        numbering.heads.push(NumberingHead {
                            level,
                            format: hwp_model::num::hwp5_format(head.attr, warnings).to_string(),
                            text: head.text,
                            char_pr_id: (head.char_pr != 0xFFFF_FFFF)
                                .then_some(head.char_pr as i32),
                            para: para_head(head.attr, head.width_adjust, head.text_offset),
                            ..NumberingHead::default()
                        });
                    }
                    if reader.remaining() >= 2 {
                        numbering.start = i32::from(reader.u16());
                    }
                }
                document.numberings.push(numbering);
                numbering_index = numbering_index.saturating_add(1);
            }
            T_BULLET => {
                let mut bullet = Bullet {
                    id: bullet_index,
                    ..Bullet::default()
                };
                if let Some(mut reader) = body {
                    let attr = reader.u32();
                    let width_adjust = reader.i16();
                    let text_offset = reader.i16();
                    let char_pr = reader.u32();
                    bullet.char = char::from_u32(u32::from(reader.u16()))
                        .map(String::from)
                        .unwrap_or_else(|| "•".to_string());
                    bullet.char_pr_id = (char_pr != 0xFFFF_FFFF).then_some(char_pr as i32);
                    bullet.para = para_head(attr, width_adjust, text_offset);
                }
                document.bullets.push(bullet);
                bullet_index = bullet_index.saturating_add(1);
            }
            T_STYLE => {
                let mut style = Style {
                    id: style_index,
                    ..Style::default()
                };
                if let Some(mut reader) = body {
                    let _ = reader.hwp_string();
                    style.eng_name = reader.hwp_string();
                    let _ = reader.u8();
                    let _ = reader.u8();
                    let _ = reader.u16();
                    style.para_pr_id = i32::from(reader.u16());
                    style.char_pr_id = i32::from(reader.u16());
                }
                document.styles.push(style);
                style_index = style_index.saturating_add(1);
            }
            T_MEMO_SHAPE => {
                let mut memo_shape = MemoShape {
                    id: document.memo_shapes.len() as i32 + 1,
                    ..MemoShape::default()
                };
                if let Some(mut reader) = body {
                    memo_shape.width = f64::from(reader.u32());
                    memo_shape.line_type = i32::from(reader.u8());
                    memo_shape.line_width = i32::from(reader.u8());
                    memo_shape.line_color = color_ref(reader.u32());
                    memo_shape.fill_color = color_ref(reader.u32());
                    memo_shape.active_color = color_ref(reader.u32());
                    memo_shape.memo_type = reader.u32() as i32;
                }
                document.memo_shapes.push(memo_shape);
            }
            _ => {}
        }
    }

    for (kind, tally) in tallies {
        if tally.short > 0 {
            warnings.push(Warning::new(
                WarningKind::RecordTruncated,
                None,
                format!(
                    "{} DocInfo {kind} record(s) are shorter than the fixed prefix; default entries keep their ids",
                    tally.short
                ),
            ));
        }
        if tally.seen > MAX_DEFINITIONS {
            warnings.push(Warning::new(
                WarningKind::UnsupportedObject,
                None,
                format!(
                    "DocInfo {kind} definitions exceed {MAX_DEFINITIONS}; the rest are omitted"
                ),
            ));
        }
    }

    bins
}

fn read_border(reader: &mut BinReader<'_>) -> Border {
    let kind = reader.u8();
    let width = reader.u8();
    let color = reader.u32();
    Border {
        border_type: border_type(kind).to_string(),
        width: border_width(width),
        color: color_ref(color),
    }
}

fn read_border_fill(id: i32, mut reader: BinReader<'_>) -> BorderFill {
    let attr = reader.u16();
    let left = read_border(&mut reader);
    let right = read_border(&mut reader);
    let top = read_border(&mut reader);
    let bottom = read_border(&mut reader);
    let diagonal = read_border(&mut reader);
    let slash = if attr & 0x8 != 0 { "SLASH" } else { "NONE" }.to_string();
    let back_slash = if attr & 0x40 != 0 { "BACK" } else { "NONE" }.to_string();
    let fill_type = reader.u32();
    let mut fill_color = None;
    if fill_type & 1 != 0 {
        let background = reader.u32();
        let _ = reader.u32();
        let _ = reader.i32();
        if background >> 24 == 0 {
            fill_color = Some(color_ref(background));
        }
    }
    let mut gradation = None;
    if fill_type & 4 != 0 {
        if let Some((gradient, first)) = super::shape::fill::gradient(&mut reader)
            .and_then(|g| g.colors.first().copied().map(|first| (g, first)))
        {
            fill_color = fill_color.or(Some(first));
            gradation = Some(gradient);
        }
    }
    let image_fill = if fill_type & 2 != 0 {
        super::shape::fill::image(&mut reader)
    } else {
        None
    };
    BorderFill {
        id,
        left,
        right,
        top,
        bottom,
        diagonal,
        slash,
        back_slash,
        fill_color,
        gradation,
        image_fill,
    }
}

fn per_language<T>(mut read: impl FnMut() -> T) -> BTreeMap<String, T> {
    LANGS
        .iter()
        .map(|language| (language.to_string(), read()))
        .collect()
}

fn read_char_pr(id: i32, version: u32, mut reader: BinReader<'_>) -> CharPr {
    let font_ref = per_language(|| i32::from(reader.u16()));
    let ratio = per_language(|| f64::from(reader.u8()));
    let spacing = per_language(|| f64::from(reader.i8()));
    let rel_sz = per_language(|| f64::from(reader.u8()));
    let offset = per_language(|| f64::from(reader.i8()));
    let height = f64::from(reader.i32());
    let attr = reader.u32();
    let shadow_offset_x = f64::from(reader.i8());
    let shadow_offset_y = f64::from(reader.i8());
    let text_color = color_ref(reader.u32());
    let underline_color = color_ref(reader.u32());
    let shade = reader.u32();
    let mut shadow_color = 0;
    let mut border_fill_id_ref = 0;
    let mut strikeout_color = 0;
    if reader.remaining() >= 4 {
        shadow_color = color_ref(reader.u32());
        if version >= 0x0500_0201 && reader.remaining() >= 2 {
            border_fill_id_ref = i32::from(reader.u16());
            if version >= 0x0500_0300 && reader.remaining() >= 4 {
                strikeout_color = color_ref(reader.u32());
            }
        }
    }
    CharPr {
        id,
        height,
        text_color,
        shade_color: (shade != 0xFFFF_FFFF).then(|| color_ref(shade)),
        font_ref,
        ratio,
        spacing,
        rel_sz,
        offset,
        bold: attr & 2 != 0,
        italic: attr & 1 != 0,
        underline: match (attr >> 2) & 3 {
            1 => "BOTTOM",
            3 => "TOP",
            _ => "NONE",
        }
        .to_string(),
        underline_color,
        underline_shape: char_line_type((attr >> 4) & 15).to_string(),
        sym_mark: match (attr >> 21) & 15 {
            1 => "DOT_ABOVE",
            2 => "RING_ABOVE",
            3 => "CARON",
            4 => "TILDE",
            5 => "SIDE",
            6 => "COLON",
            _ => "NONE",
        }
        .to_string(),
        border_fill_id_ref,
        strikeout_color,
        shadow_type: match (attr >> 11) & 3 {
            1 => "DROP",
            2 => "CONTINUOUS",
            _ => "NONE",
        }
        .to_string(),
        shadow_offset_x,
        shadow_offset_y,
        shadow_color,
        strikeout: (attr >> 18) & 7 != 0 && (attr >> 26) & 0xF <= 12,
        supscript: attr & (1 << 15) != 0,
        sub_script: attr & (1 << 16) != 0,
        emboss: attr & (1 << 13) != 0,
        engrave: attr & (1 << 14) != 0,
        outline: (attr >> 8) & 7 != 0,
        shadow: (attr >> 11) & 3 != 0,
        use_font_space: attr & (1 << 25) != 0,
        kerning: attr & (1 << 30) != 0,
    }
}

fn read_para_pr(id: i32, version: u32, mut reader: BinReader<'_>) -> ParaPr {
    let attr = reader.u32();
    let margin_left = paragraph_length(reader.i32());
    let margin_right = paragraph_length(reader.i32());
    let indent = paragraph_length(reader.i32());
    let prev = paragraph_length(reader.i32());
    let next = paragraph_length(reader.i32());
    let mut spacing = reader.i32();
    let tab_pr_id_ref = i32::from(reader.u16());
    let heading_id_ref = i32::from(reader.u16());
    let border_fill_id_ref = i32::from(reader.u16());
    let mut line_wrap = "BREAK";
    let mut line_spacing_kind = line_spacing_type(attr & 3);
    let mut border_offsets = Margins::default();
    if reader.remaining() >= 8 {
        border_offsets = Margins {
            left: HwpUnit::from(reader.i16()),
            right: HwpUnit::from(reader.i16()),
            top: HwpUnit::from(reader.i16()),
            bottom: HwpUnit::from(reader.i16()),
        };
    }
    if version >= 0x0500_0205 && reader.remaining() >= 12 {
        line_wrap = match reader.u32() & 3 {
            1 => "SQUEEZE",
            2 => "KEEP",
            _ => "BREAK",
        };
        line_spacing_kind = line_spacing_type(reader.u32() & 31);
        spacing = reader.i32();
    }
    let line_spacing = if line_spacing_kind == "PERCENT" {
        f64::from(spacing)
    } else {
        paragraph_length(spacing)
    };
    ParaPr {
        id,
        align: match (attr >> 2) & 7 {
            0 => "JUSTIFY",
            1 => "LEFT",
            2 => "RIGHT",
            3 => "CENTER",
            4 => "DISTRIBUTE",
            _ => "DISTRIBUTE_SPACE",
        }
        .to_string(),
        vert_align: match (attr >> 20) & 3 {
            1 => "TOP",
            2 => "CENTER",
            3 => "BOTTOM",
            _ => "BASELINE",
        }
        .to_string(),
        margin_left,
        margin_right,
        indent,
        prev,
        next,
        line_spacing_type: line_spacing_kind.to_string(),
        line_spacing,
        heading_type: match (attr >> 23) & 3 {
            0 => "NONE",
            1 => "OUTLINE",
            2 => "NUMBER",
            _ => "BULLET",
        }
        .to_string(),
        heading_id_ref,
        heading_level: ((attr >> 25) & 7) as i32,
        tab_pr_id_ref,
        border_fill_id_ref,
        border_offsets,
        break_latin_word: match (attr >> 5) & 3 {
            1 => "HYPHENATION",
            2 => "BREAK_WORD",
            _ => "KEEP_WORD",
        }
        .to_string(),
        break_non_latin_word: if attr & (1 << 7) == 0 {
            "BREAK_WORD"
        } else {
            "KEEP_WORD"
        }
        .to_string(),
        line_wrap: line_wrap.to_string(),
        keep_with_next: attr & (1 << 17) != 0,
        page_break_before: attr & (1 << 19) != 0,
        widow_orphan: attr & (1 << 16) != 0,
        keep_lines: attr & (1 << 18) != 0,
        snap_to_grid: attr & (1 << 8) != 0,
        condense: ((attr >> 9) & 127) as u8,
        font_line_height: attr & (1 << 22) != 0,
        connect: attr & (1 << 28) != 0,
        ignore_margin: attr & (1 << 29) != 0,
        tail_shape: attr & (1 << 30) != 0,
    }
}

fn flatten<'a>(records: &'a [Record], all: &mut Vec<&'a Record>) {
    let mut stack: Vec<&Record> = records.iter().rev().collect();
    while let Some(record) = stack.pop() {
        all.push(record);
        stack.extend(record.children.iter().rev());
    }
}

fn para_head(attr: u32, width_adjust: i16, text_offset: i16) -> ParaHead {
    ParaHead {
        auto_indent: attr & (1 << 3) != 0,
        use_inst_width: attr & (1 << 2) != 0,
        width_adjust: f64::from(width_adjust),
        text_offset_percent: attr & (1 << 4) == 0,
        text_offset: f64::from(text_offset),
    }
}

fn border_type(kind: u8) -> &'static str {
    SHAPE_LINE_TYPES
        .get(usize::from(kind))
        .copied()
        .unwrap_or("SOLID")
}

fn line_type(kind: u8) -> &'static str {
    SHAPE_LINE_TYPES
        .get(usize::from(kind))
        .copied()
        .unwrap_or("NONE")
}

fn border_width(kind: u8) -> f64 {
    BORDER_WIDTHS[usize::from(kind).min(BORDER_WIDTHS.len() - 1)]
}

fn line_spacing_type(kind: u32) -> &'static str {
    match kind {
        1 => "FIXED",
        2 => "BETWEEN_LINES",
        3 => "AT_LEAST",
        _ => "PERCENT",
    }
}

fn char_line_type(kind: u32) -> &'static str {
    match kind {
        1 => "DASH",
        2 => "DOT",
        3 => "DASH_DOT",
        4 => "DASH_DOT_DOT",
        5 => "LONG_DASH",
        6 => "CIRCLE",
        7 => "DOUBLE_SLIM",
        8 => "SLIM_THICK",
        9 => "THICK_SLIM",
        10 => "SLIM_THICK_SLIM",
        11 => "WAVE",
        12 => "DOUBLEWAVE",
        13 => "THICK3D",
        14 => "THICKREV3D",
        15 => "3D",
        _ => "SOLID",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(tag: u16) -> Record {
        Record {
            tag,
            level: 0,
            data: vec![0; 4],
            children: Vec::new(),
        }
    }

    #[test]
    fn odd_paragraph_length_is_counted_in_characters() {
        assert_eq!(paragraph_length(1134), 567.0);
        assert_eq!(paragraph_length(601), 1500.0);
        assert_eq!(paragraph_length(-601), -1500.0);
        assert_eq!(paragraph_length(1), 0.0);
    }

    fn filled(tag: u16, length: usize) -> Record {
        Record {
            data: vec![0; length],
            ..record(tag)
        }
    }

    #[test]
    fn empty_char_shape_flood_is_bounded_and_warns() {
        let records = vec![filled(T_CHAR_SHAPE, 0); MAX_DEFINITIONS + 3];
        let mut document = Document::default();
        let mut warnings = Vec::new();
        parse_doc_info(&records, 0x0500_0500, &mut document, &mut warnings);
        assert_eq!(document.char_prs.len(), MAX_DEFINITIONS);
        assert_eq!(
            warnings
                .iter()
                .map(|warning| warning.kind)
                .collect::<Vec<_>>(),
            [WarningKind::RecordTruncated, WarningKind::UnsupportedObject]
        );
    }

    #[test]
    fn short_definitions_keep_their_slots_with_default_entries() {
        let kinds = [
            (T_FACE_NAME, 3),
            (T_BORDER_FILL, 36),
            (T_CHAR_SHAPE, 64),
            (T_TAB_DEF, 8),
            (T_NUMBERING, 14),
            (T_BULLET, 14),
            (T_PARA_SHAPE, 34),
            (T_STYLE, 12),
            (T_MEMO_SHAPE, 22),
        ];
        let mut mappings = filled(T_ID_MAPPINGS, 32);
        mappings.data[4] = 2;
        let records: Vec<Record> = std::iter::once(mappings)
            .chain(
                kinds
                    .iter()
                    .flat_map(|&(tag, length)| [filled(tag, length - 1), filled(tag, length)]),
            )
            .collect();
        let mut document = Document::default();
        let mut warnings = Vec::new();
        parse_doc_info(&records, 0x0500_0500, &mut document, &mut warnings);
        assert_eq!(warnings.len(), kinds.len());
        assert!(warnings
            .iter()
            .all(|warning| warning.kind == WarningKind::RecordTruncated));
        assert_eq!(
            document.char_prs[0],
            CharPr {
                id: 0,
                ..CharPr::default()
            }
        );
        assert_eq!(document.char_prs[1].id, 1);
        assert_eq!(document.char_prs[1].height, 0.0);
        assert_eq!(
            document.border_fills[0],
            BorderFill {
                id: 1,
                ..BorderFill::default()
            }
        );
        assert_eq!(document.border_fills[1].id, 2);
        assert_eq!(document.tab_prs[1].id, 1);
        assert_eq!(document.para_prs[1].id, 1);
        assert_eq!(document.numberings[1].id, 2);
        assert!(document.numberings[0].heads.is_empty());
        assert_eq!(document.bullets[1].id, 2);
        assert_eq!(document.styles[1].id, 1);
        assert_eq!(document.memo_shapes[1].id, 2);
        assert_eq!(document.font_faces["hangul"][1].id, 1);
    }

    #[test]
    fn short_bin_data_does_not_shift_later_indices() {
        let mut named = 1u16.to_le_bytes().to_vec();
        named.extend(1u16.to_le_bytes());
        let records = [
            filled(T_BIN_DATA, 1),
            Record {
                data: named,
                ..record(T_BIN_DATA)
            },
        ];
        let bins = parse_doc_info(&records, 0, &mut Document::default(), &mut Vec::new());
        assert_eq!(bins.names.keys().collect::<Vec<_>>(), [&2]);
    }

    #[test]
    fn numbering_level_with_truncated_text_is_dropped_and_warns() {
        let mut data = vec![0; 12];
        data.extend(9u16.to_le_bytes());
        data.extend([1, 0]);
        let records = [Record {
            data,
            ..record(T_NUMBERING)
        }];
        let mut document = Document::default();
        let mut warnings = Vec::new();
        parse_doc_info(&records, 0, &mut document, &mut warnings);
        assert!(document.numberings[0].heads.is_empty());
        assert_eq!(document.numberings[0].start, Numbering::default().start);
        assert_eq!(warnings[0].kind, WarningKind::RecordTruncated);
    }

    #[test]
    fn track_change_content_turns_on_track_changes() {
        let mut document = Document::default();
        parse_doc_info(&[record(32)], 0x0500_0000, &mut document, &mut Vec::new());
        assert!(!document.track_changes);
        parse_doc_info(
            &[record(32), record(96)],
            0x0500_0000,
            &mut document,
            &mut Vec::new(),
        );
        assert!(document.track_changes);
    }

    #[test]
    fn border_fill_background_with_high_byte_is_transparent() {
        let fill = |background: u32| {
            let mut data = vec![0; 32];
            data.extend_from_slice(&1u32.to_le_bytes());
            data.extend_from_slice(&background.to_le_bytes());
            data.extend_from_slice(&[0; 8]);
            read_border_fill(1, BinReader::new(&data)).fill_color
        };
        assert_eq!(fill(0xFFFF_FFFF), None);
        assert_eq!(fill(0x0011_2233), Some(0x0033_2211));
    }

    #[test]
    fn para_shape_reads_border_offsets_and_extended_line_spacing() {
        let mut data = vec![0; 34];
        for offset in [100i16, -200, 300, -400] {
            data.extend_from_slice(&offset.to_le_bytes());
        }
        for value in [1u32, 0, 180] {
            data.extend_from_slice(&value.to_le_bytes());
        }
        let para = read_para_pr(0, 0x0500_0205, BinReader::new(&data));
        assert_eq!(
            para.border_offsets,
            Margins {
                left: 100.0,
                right: -200.0,
                top: 300.0,
                bottom: -400.0,
            }
        );
        assert_eq!(para.line_wrap, "SQUEEZE");
        assert_eq!(para.line_spacing_type, "PERCENT");
        assert_eq!(para.line_spacing, 180.0);
    }
}

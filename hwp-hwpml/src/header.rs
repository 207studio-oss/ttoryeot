use super::{color, enum_name, flag, id, num, unsupported, upper, MAX_ID};
use crate::dom::Node;
use flate2::read::{DeflateDecoder, ZlibDecoder};
use hwp_model::model::{
    Blob, BlobKind, Border, BorderFill, Bullet, CharPr, Document, FontFace, Gradient, ImageFill,
    Numbering, NumberingHead, ParaHead, ParaPr, Style, TabPr, TabStop,
};
use hwp_model::normalize::{
    font_kind, gradient_step, millimetres, tab_kind, tab_leader, CHAR_HWPUNIT,
};
use hwp_model::Warning;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io::Read;
use std::sync::Arc;

const LANGS: [(&str, &str); 7] = [
    ("Hangul", "hangul"),
    ("Latin", "latin"),
    ("Hanja", "hanja"),
    ("Japanese", "japanese"),
    ("Other", "other"),
    ("Symbol", "symbol"),
    ("User", "user"),
];

const NO_ID: i64 = 4_294_967_295;
const MAX_BIN_BLOB: usize = 32 * 1024 * 1024;
const MAX_BIN_TOTAL: usize = 64 * 1024 * 1024;

fn declared<'a, T>(
    nodes: impl Iterator<Item = &'a Node>,
    warnings: &mut Vec<Warning>,
    mut read: impl FnMut(&'a Node, i32, &mut Vec<Warning>) -> T,
) -> Vec<T> {
    let mut values = BTreeMap::new();
    for node in nodes {
        let index = node
            .int("Id")
            .and_then(|index| usize::try_from(index).ok())
            .filter(|index| *index < MAX_ID);
        match index {
            Some(index) => {
                values.insert(index, read(node, index as i32, warnings));
            }
            None => unsupported(
                warnings,
                None,
                "definition without an ID in the supported range",
            ),
        }
    }
    values.into_values().collect()
}

pub(super) fn parse(root: &Node, document: &mut Document, warnings: &mut Vec<Warning>) {
    let mapping = root
        .first("HEAD")
        .and_then(|head| head.first("MAPPINGTABLE"));

    if let Some(mapping) = mapping {
        parse_fonts(mapping, document, warnings);
        parse_char_shapes(mapping, document, warnings);
        parse_tab_defs(mapping, document, warnings);
        parse_numberings(mapping, document, warnings);
        parse_bullets(mapping, document, warnings);
        parse_para_shapes(mapping, document, warnings);
        parse_border_fills(mapping, document, warnings);
        parse_styles(mapping, document, warnings);
    }
    parse_bins(root, mapping, document, warnings);
}

pub fn font_faces(node: &Node) -> Vec<&Node> {
    let mut faces = Vec::new();
    node.find_all("FONTFACE", &mut faces);
    faces
}

fn parse_fonts(mapping: &Node, document: &mut Document, warnings: &mut Vec<Warning>) {
    let faces = font_faces(mapping);
    let language = |face: &Node| face.attr("Lang").unwrap_or("Hangul").to_ascii_lowercase();
    if faces
        .iter()
        .any(|face| !LANGS.iter().any(|(_, lang)| *lang == language(face)))
    {
        unsupported(warnings, None, "unknown font language");
    }
    for (_, lang) in LANGS {
        let fonts = faces
            .iter()
            .filter(|face| language(face) == lang)
            .flat_map(|face| face.all("FONT"));
        let values = declared(fonts, warnings, |font, index, _| {
            let mut value = FontFace::new(font.attr("Name").unwrap_or_default());
            value.id = index;
            value.face_type = font_kind(font.attr("Type"));
            if let Some(subst) = font.first("SUBSTFONT") {
                value.alt_name = subst.attr("Name").map(str::to_owned);
                value.alt_type = font_kind(subst.attr("Type"));
            }
            value
        });
        if !values.is_empty() {
            document.font_faces.insert(lang.into(), values);
        }
    }
}

fn parse_char_shapes(mapping: &Node, document: &mut Document, warnings: &mut Vec<Warning>) {
    let Some(list) = mapping.first("CHARSHAPELIST") else {
        return;
    };
    document.char_prs = declared(list.all("CHARSHAPE"), warnings, |node, index, _| {
        let [bold, italic, supscript, sub_script, emboss, engrave, outline, shadow, font, underline, strikeout] =
            node.first_each([
                "BOLD",
                "ITALIC",
                "SUPERSCRIPT",
                "SUBSCRIPT",
                "EMBOSS",
                "ENGRAVE",
                "OUTLINE",
                "SHADOW",
                "FONTID",
                "UNDERLINE",
                "STRIKEOUT",
            ]);
        let metrics = node.first_each(["RATIO", "CHARSPACING", "RELSIZE", "CHAROFFSET"]);
        let mut value = CharPr {
            id: index,
            height: num(node, "Height", 1000.0),
            text_color: color(node.attr("TextColor")).unwrap_or(0),
            shade_color: color(node.attr("ShadeColor")),
            border_fill_id_ref: id(node, "BorderFillId"),
            sym_mark: enum_name(node, "SymMark", "None"),
            bold: bold.is_some(),
            italic: italic.is_some(),
            supscript: supscript.is_some(),
            sub_script: sub_script.is_some(),
            emboss: emboss.is_some(),
            engrave: engrave.is_some(),
            outline: outline.is_some_and(|outline| {
                let kind = outline.attr("Type").unwrap_or("Solid");
                !kind.eq_ignore_ascii_case("none") && !kind.is_empty()
            }),
            use_font_space: node.bool("UseFontSpace"),
            kerning: node.bool("UseKerning"),
            ..CharPr::default()
        };
        if let Some(shadow) = shadow {
            value.shadow_type = enum_name(shadow, "Type", "None");
            value.shadow = !matches!(value.shadow_type.as_str(), "NONE" | "");
            value.shadow_offset_x = num(shadow, "OffsetX", 0.0);
            value.shadow_offset_y = num(shadow, "OffsetY", 0.0);
            value.shadow_color = color(shadow.attr("Color")).unwrap_or(0);
        }
        for (xml, lang) in LANGS {
            if let Some(font) = font {
                value.font_ref.insert(lang.into(), id(font, xml));
            }
            let targets = [
                (&mut value.ratio, 100.0),
                (&mut value.spacing, 0.0),
                (&mut value.rel_sz, 100.0),
                (&mut value.offset, 0.0),
            ];
            for (child, (target, default)) in metrics.into_iter().zip(targets) {
                if let Some(child) = child {
                    target.insert(lang.into(), num(child, xml, default));
                }
            }
        }
        if let Some(line) = underline {
            value.underline = enum_name(line, "Type", "Bottom");
            value.underline_color = color(line.attr("Color")).unwrap_or(value.text_color);
            value.underline_shape = enum_name(line, "Shape", "Solid");
        }
        if let Some(line) = strikeout {
            let kind = enum_name(line, "Type", "Continuous");
            let shape = enum_name(line, "Shape", "Solid");
            value.strikeout = kind != "NONE" && !matches!(shape.as_str(), "NONE" | "3D" | "");
            value.strikeout_color = color(line.attr("Color")).unwrap_or(0);
        }
        value
    });
}

fn parse_tab_defs(mapping: &Node, document: &mut Document, warnings: &mut Vec<Warning>) {
    let Some(list) = mapping.first("TABDEFLIST") else {
        return;
    };
    document.tab_prs = declared(list.all("TABDEF"), warnings, |node, index, _| {
        let mut tab = TabPr {
            id: index,
            auto_left: node.bool("AutoTabLeft"),
            auto_right: node.bool("AutoTabRight"),
            stops: Vec::new(),
        };
        for item in node.children.iter().filter(|child| child.name == "TABITEM") {
            let pos = num(item, "Pos", 0.0) / 2.0;
            if pos.is_finite() && pos >= 0.0 {
                tab.stops.push(TabStop {
                    position: pos,
                    kind: tab_kind(Some(&enum_name(item, "Type", "Left"))),
                    leader: tab_leader(Some(&enum_name(item, "Leader", "None"))),
                });
            }
        }
        tab
    });
}

fn parse_numberings(mapping: &Node, document: &mut Document, warnings: &mut Vec<Warning>) {
    let Some(list) = mapping.first("NUMBERINGLIST") else {
        return;
    };
    document.numberings = declared(list.all("NUMBERING"), warnings, |node, index, warnings| {
        let mut numbering = Numbering {
            id: index,
            start: id(node, "Start"),
            heads: Vec::new(),
        };
        for head in node
            .children
            .iter()
            .filter(|child| child.name == "PARAHEAD")
        {
            let mut item = NumberingHead {
                level: node_int_or(head, "Level", 1),
                format: hwp_model::num::hwpx_format(
                    &enum_name(head, "NumFormat", "Digit"),
                    warnings,
                ),
                text: head.all_text(),
                align: enum_name(head, "Alignment", "Left"),
                start: node_int_or(head, "Start", 1),
                char_pr_id: None,
                para: read_para_head(head),
            };
            if let Some(cid) = head.int("CharShape").filter(|value| *value != NO_ID) {
                if let Ok(cid) = i32::try_from(cid) {
                    item.char_pr_id = Some(cid);
                }
            }
            numbering.add_head(item);
        }
        numbering
    });
}

fn parse_bullets(mapping: &Node, document: &mut Document, warnings: &mut Vec<Warning>) {
    let Some(list) = mapping.first("BULLETLIST") else {
        return;
    };
    document.bullets = declared(list.all("BULLET"), warnings, |node, index, _| {
        let mut bullet = Bullet {
            id: index,
            char: node.attr("Char").unwrap_or("•").to_string(),
            char_pr_id: None,
            para: ParaHead::default(),
        };
        if let Some(head) = node.first("PARAHEAD") {
            bullet.para = read_para_head(head);
            if let Some(cid) = head.int("CharShape").filter(|value| *value != NO_ID) {
                if let Ok(cid) = i32::try_from(cid) {
                    bullet.char_pr_id = Some(cid);
                }
            }
        }
        bullet
    });
}

fn read_para_head(node: &Node) -> ParaHead {
    ParaHead {
        auto_indent: flag(node, "AutoIndent", true),
        use_inst_width: flag(node, "UseInstWidth", true),
        width_adjust: num(node, "WidthAdjust", 0.0),
        text_offset_percent: node
            .attr("TextOffsetType")
            .unwrap_or("Percent")
            .eq_ignore_ascii_case("percent"),
        text_offset: num(node, "TextOffset", 0.0),
    }
}

fn node_int_or(node: &Node, name: &str, default: i32) -> i32 {
    node.int(name)
        .and_then(|v| i32::try_from(v).ok())
        .unwrap_or(default)
}

fn para_margin(node: &Node, name: &str) -> f64 {
    let Some(raw) = node.attr(name).map(str::trim) else {
        return 0.0;
    };
    if let Some(ch) = raw.strip_suffix("ch").or_else(|| raw.strip_suffix("CH")) {
        return ch
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && v.abs() <= 10_000_000.0)
            .map_or(0.0, |v| v * CHAR_HWPUNIT);
    }
    num(node, name, 0.0) / 2.0
}

fn parse_para_shapes(mapping: &Node, document: &mut Document, warnings: &mut Vec<Warning>) {
    let Some(list) = mapping.first("PARASHAPELIST") else {
        return;
    };
    document.para_prs = declared(list.all("PARASHAPE"), warnings, |node, index, _| {
        let mut value = ParaPr {
            id: index,
            align: enum_name(node, "Align", "Justify"),
            vert_align: enum_name(node, "VerAlign", "Baseline"),
            heading_type: enum_name(node, "HeadingType", "None"),
            heading_id_ref: id(node, "Heading"),
            heading_level: id(node, "Level"),
            tab_pr_id_ref: id(node, "TabDef"),
            break_latin_word: enum_name(node, "BreakLatinWord", "KeepWord"),
            break_non_latin_word: if flag(node, "BreakNonLatinWord", true) {
                "KEEP_WORD".into()
            } else {
                "BREAK_WORD".into()
            },
            line_wrap: enum_name(node, "LineWrap", "Break"),
            keep_with_next: node.bool("KeepWithNext"),
            keep_lines: node.bool("KeepLines"),
            page_break_before: node.bool("PageBreakBefore"),
            widow_orphan: node.bool("WidowOrphan"),
            snap_to_grid: flag(node, "SnapToGrid", true),
            condense: node
                .int("Condense")
                .and_then(|v| u8::try_from(v).ok())
                .unwrap_or(0),
            font_line_height: node.bool("FontLineHeight"),
            ..ParaPr::default()
        };
        if let Some(border) = node.first("PARABORDER") {
            value.border_fill_id_ref = id(border, "BorderFill");
            value.connect = border.bool("Connect");
            value.ignore_margin = border.bool("IgnoreMargin");
            value.border_offsets = hwp_model::model::Margins {
                left: num(border, "OffsetLeft", 0.0),
                right: num(border, "OffsetRight", 0.0),
                top: num(border, "OffsetTop", 0.0),
                bottom: num(border, "OffsetBottom", 0.0),
            };
        }
        if let Some(margin) = node.first("PARAMARGIN") {
            value.margin_left = para_margin(margin, "Left");
            value.margin_right = para_margin(margin, "Right");
            value.indent = para_margin(margin, "Indent");
            value.prev = para_margin(margin, "Prev");
            value.next = para_margin(margin, "Next");
            value.line_spacing_type = match upper(margin, "LineSpacingType", "Percent").as_str() {
                "FIXED" => "FIXED",
                "BETWEENLINES" | "BETWEEN_LINES" => "BETWEEN_LINES",
                "ATLEAST" | "AT_LEAST" => "AT_LEAST",
                _ => "PERCENT",
            }
            .to_string();
            value.line_spacing = if value.line_spacing_type == "PERCENT" {
                num(margin, "LineSpacing", 160.0)
            } else {
                para_margin(margin, "LineSpacing")
            };
        }
        value
    });
}

pub(super) fn gradation_of(gradient: &Node) -> Gradient {
    Gradient {
        kind: enum_name(gradient, "Type", "Linear"),
        angle: num(gradient, "Angle", 0.0),
        center_x: num(gradient, "CenterX", 0.0),
        center_y: num(gradient, "CenterY", 0.0),
        step: gradient_step(gradient.int("Step").unwrap_or(0)),
        step_center: node_int_or(gradient, "StepCenter", 50),
        colors: gradient
            .children
            .iter()
            .filter(|child| child.name == "COLOR")
            .map(|child| color(child.attr("Value")).unwrap_or(0))
            .collect(),
        positions: Vec::new(),
    }
}

fn read_border(node: Option<&Node>) -> Border {
    let Some(border) = node else {
        return Border::default();
    };
    Border {
        border_type: enum_name(border, "Type", "None"),
        width: border.attr("Width").and_then(millimetres).unwrap_or(0.1),
        color: color(border.attr("Color")).unwrap_or(0),
    }
}

fn parse_border_fills(mapping: &Node, document: &mut Document, warnings: &mut Vec<Warning>) {
    let Some(list) = mapping.first("BORDERFILLLIST") else {
        return;
    };
    document.border_fills = declared(list.all("BORDERFILL"), warnings, |node, index, _| {
        let mut value = BorderFill {
            id: index,
            left: read_border(node.first("LEFTBORDER")),
            right: read_border(node.first("RIGHTBORDER")),
            top: read_border(node.first("TOPBORDER")),
            bottom: read_border(node.first("BOTTOMBORDER")),
            diagonal: read_border(node.first("DIAGONAL")),
            ..BorderFill::default()
        };
        if node.int("Slash").unwrap_or(0) != 0 {
            value.slash = "SLASH".to_string();
        }
        if node.int("BackSlash").unwrap_or(0) != 0 {
            value.back_slash = "BACK".to_string();
        }
        value.fill_color = node
            .find("WINDOWBRUSH")
            .and_then(|brush| color(brush.attr("FaceColor")));
        if let Some(grad) = node.find("GRADATION") {
            let gradient = gradation_of(grad);
            if let Some(first) = gradient.colors.first().copied() {
                value.fill_color = value.fill_color.or(Some(first));
                value.gradation = Some(gradient);
            }
        }
        if let Some(image_brush) = node.find("IMAGEBRUSH") {
            if let Some(img) = image_brush.first("IMAGE") {
                if let Some(bin_id) = img.attr("BinItem").filter(|s| !s.is_empty()) {
                    value.image_fill = Some(ImageFill {
                        mode: enum_name(image_brush, "Mode", "Tile"),
                        binary_id: bin_id.to_string(),
                        bright: id(img, "Bright"),
                        contrast: id(img, "Contrast"),
                        effect: enum_name(img, "Effect", "RealPic"),
                    });
                }
            }
        }
        value
    });
}

fn parse_styles(mapping: &Node, document: &mut Document, warnings: &mut Vec<Warning>) {
    let Some(list) = mapping.first("STYLELIST") else {
        return;
    };
    document.styles = declared(list.all("STYLE"), warnings, |node, index, _| Style {
        id: index,
        para_pr_id: id(node, "ParaShape"),
        char_pr_id: id(node, "CharShape"),
        eng_name: node.attr("EngName").unwrap_or_default().to_string(),
    });
}

fn parse_bins(
    root: &Node,
    mapping: Option<&Node>,
    document: &mut Document,
    warnings: &mut Vec<Warning>,
) {
    let mut formats: BTreeMap<String, String> = BTreeMap::new();
    if let Some(list) = mapping.and_then(|m| m.first("BINDATALIST")) {
        for item in list.children.iter().filter(|n| n.name == "BINITEM") {
            if let Some(bin_id) = item.attr("BinData").filter(|s| !s.is_empty()) {
                let format = item.attr("Format").unwrap_or("").to_ascii_lowercase();
                formats.insert(bin_id.to_string(), format);
            }
        }
    }
    let Some(storage) = root
        .first("TAIL")
        .and_then(|tail| tail.first("BINDATASTORAGE"))
    else {
        return;
    };
    let mut budget = MAX_BIN_TOTAL;
    for node in storage.children.iter().filter(|n| n.name == "BINDATA") {
        if budget == 0 {
            unsupported(warnings, None, "BINDATA total size limit exceeded");
            break;
        }
        let Some(bin_id) = node.attr("Id").filter(|s| !s.is_empty()) else {
            continue;
        };
        let encoding = node.attr("Encoding").unwrap_or("Base64");
        if !encoding.eq_ignore_ascii_case("base64") {
            unsupported(warnings, None, "non-Base64 BINDATA encoding");
            continue;
        }
        let encoded = match node.children.as_slice() {
            [only] if only.name == "#text" => Cow::Borrowed(only.text.as_str()),
            _ => Cow::Owned(node.all_text()),
        };
        let Some(mut data) = decode_base64(&encoded, MAX_BIN_BLOB) else {
            unsupported(warnings, None, "invalid or oversized BINDATA");
            continue;
        };
        let compressed = match node.attr("Compress") {
            Some(_) => node.bool("Compress"),
            None => !is_uncompressed_media(&data),
        };
        if compressed {
            let Some(inflated) = decompress_bounded(&data, &mut budget) else {
                unsupported(warnings, None, "corrupt or oversized compressed BINDATA");
                continue;
            };
            data = inflated;
        } else if let Some(remaining) = budget.checked_sub(data.len()) {
            budget = remaining;
        } else {
            unsupported(warnings, None, "BINDATA total size limit exceeded");
            break;
        }
        let ext = formats.get(bin_id).map(String::as_str).unwrap_or("");
        let fake_name = if ext.is_empty() {
            bin_id.to_string()
        } else {
            format!("{bin_id}.{ext}")
        };
        let (kind, data) = if hwp_model::model::is_font_file(&fake_name) {
            (BlobKind::Font, data)
        } else {
            (
                BlobKind::Picture,
                hwp_model::wmf::picture_data(data, &fake_name, bin_id, warnings),
            )
        };
        document.bins.push(Blob {
            id: bin_id.to_string(),
            kind,
            data: Arc::new(data),
        });
    }
}

fn decode_base64(text: &str, max_bytes: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity((text.len() / 4).saturating_mul(3).min(max_bytes));
    let mut buf = [0u8; 4];
    let mut count = 0usize;
    let mut pad = 0usize;
    for byte in text.bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        if byte == b'=' {
            pad += 1;
            if pad > 2 {
                return None;
            }
            buf[count] = 0;
            count += 1;
        } else {
            if pad > 0 {
                return None;
            }
            let val = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return None,
            };
            buf[count] = val;
            count += 1;
        }
        if count == 4 {
            let n = (u32::from(buf[0]) << 18)
                | (u32::from(buf[1]) << 12)
                | (u32::from(buf[2]) << 6)
                | u32::from(buf[3]);
            out.push((n >> 16) as u8);
            if pad < 2 {
                out.push((n >> 8) as u8);
            }
            if pad < 1 {
                out.push(n as u8);
            }
            if out.len() > max_bytes {
                return None;
            }
            count = 0;
            pad = 0;
        }
    }
    if count != 0 {
        return None;
    }
    Some(out)
}

fn is_uncompressed_media(data: &[u8]) -> bool {
    data.starts_with(b"\x89PNG\r\n\x1a\n")
        || data.starts_with(b"\xff\xd8\xff")
        || data.starts_with(b"GIF87a")
        || data.starts_with(b"GIF89a")
        || data.starts_with(b"BM")
        || data.starts_with(b"II*\x00")
        || data.starts_with(b"MM\x00*")
        || data.starts_with(b"\xd7\xcd\xc6\x9a")
        || (data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP")
        || (data.len() >= 44 && data.starts_with(&[1, 0, 0, 0]) && &data[40..44] == b" EMF")
        || data.starts_with(&[0, 1, 0, 0])
        || data.starts_with(b"OTTO")
        || data.starts_with(b"ttcf")
}

fn decompress_bounded(input: &[u8], budget: &mut usize) -> Option<Vec<u8>> {
    inflate(DeflateDecoder::new(input), budget).or_else(|| inflate(ZlibDecoder::new(input), budget))
}

fn inflate(decoder: impl Read, budget: &mut usize) -> Option<Vec<u8>> {
    let limit = MAX_BIN_BLOB.min(*budget);
    let mut out = Vec::new();
    let read = decoder.take(limit as u64 + 1).read_to_end(&mut out);
    *budget = budget.saturating_sub(out.len());
    (read.is_ok() && out.len() <= limit).then_some(out)
}

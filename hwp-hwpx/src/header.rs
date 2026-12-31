use hwp_model::normalize::{font_kind, gradient_step, millimetres, tab_kind, tab_leader};
use std::collections::BTreeMap;

use hwp_model::model::{
    Border, BorderFill, Bullet, CharPr, Document, FontFace, Gradient, ImageFill, Numbering,
    NumberingHead, ParaHead, ParaPr, Style, TabPr, TabStop,
};
use hwp_model::normalize::{paragraph_length, CHAR_HWPUNIT};

use super::dom::Node;
use super::narrow;

const LANGS: [&str; 7] = [
    "hangul", "latin", "hanja", "japanese", "other", "symbol", "user",
];
const NO_ID: i64 = 4_294_967_295;

pub fn parse_header(head: &Node, document: &mut Document, warnings: &mut Vec<hwp_model::Warning>) {
    parse_font_faces(head, document);
    parse_border_fills(head, document);
    parse_char_prs(head, document);
    parse_tab_prs(head, document);
    parse_para_prs(head, document);
    parse_numberings(head, document, warnings);
    parse_bullets(head, document);
    parse_styles(head, document);
    document.track_markup_hidden = head
        .find("trackchageConfig")
        .and_then(|config| config.int("flags"))
        .is_some_and(|flags| flags & 4 != 0);
}

fn parse_font_faces(head: &Node, document: &mut Document) {
    let mut fonts: BTreeMap<String, BTreeMap<i32, FontFace>> = BTreeMap::new();
    let mut nodes = Vec::new();
    head.find_all("fontface", &mut nodes);
    for face_list in nodes {
        let language = face_list.attr("lang").unwrap_or("HANGUL").to_lowercase();
        let entry = fonts.entry(language).or_default();
        for font in face_list.all("font") {
            let (Some(id), Some(name)) = (font.int("id"), font.attr("face")) else {
                continue;
            };
            let mut face = FontFace::new(name);
            face.id = narrow(id);
            face.face_type = font_kind(font.attr("type"));
            face.embedded = matches!(
                font.attr("isEmbedded")
                    .map(str::to_ascii_lowercase)
                    .as_deref(),
                Some("1") | Some("true")
            );
            if let Some(reference) = font
                .attr("binaryItemIDRef")
                .filter(|value| !value.is_empty())
            {
                face.binary_ref = Some(reference.to_string());
            }
            if let Some(substitute) = font.first("substFont") {
                if let Some(alternative) = substitute.attr("face").filter(|value| !value.is_empty())
                {
                    face.alt_name = Some(alternative.to_string());
                    face.alt_type = font_kind(substitute.attr("type"));
                }
            }
            entry.insert(face.id, face);
        }
    }
    document.font_faces = fonts
        .into_iter()
        .map(|(language, faces)| (language, faces.into_values().collect()))
        .collect();
}

pub(super) fn gradation_of(gradient: &Node) -> Gradient {
    Gradient {
        kind: gradient.attr("type").unwrap_or("LINEAR").to_string(),
        angle: gradient.num("angle").unwrap_or(0.0),
        center_x: gradient.num("centerX").unwrap_or(0.0),
        center_y: gradient.num("centerY").unwrap_or(0.0),
        step: gradient_step(gradient.int("step").unwrap_or(0)),
        step_center: narrow(gradient.int("stepCenter").unwrap_or(50)),
        colors: gradient
            .all("color")
            .map(|child| color(child.attr("value")).unwrap_or(0))
            .collect(),
        positions: Vec::new(),
    }
}

fn parse_border_fills(head: &Node, document: &mut Document) {
    let mut fills = BTreeMap::new();
    let mut nodes = Vec::new();
    head.find_all("borderFill", &mut nodes);
    for node in nodes {
        let [left, right, top, bottom, diagonal, slash, back_slash] = node.first_each([
            "leftBorder",
            "rightBorder",
            "topBorder",
            "bottomBorder",
            "diagonal",
            "slash",
            "backSlash",
        ]);
        let kind = |value: Option<&Node>| {
            value
                .and_then(|value| value.attr("type"))
                .unwrap_or("NONE")
                .to_string()
        };
        let mut fill = BorderFill {
            id: narrow(node.int("id").unwrap_or(0)),
            left: read_border(left),
            right: read_border(right),
            top: read_border(top),
            bottom: read_border(bottom),
            diagonal: read_border(diagonal),
            slash: kind(slash),
            back_slash: kind(back_slash),
            fill_color: None,
            gradation: None,
            image_fill: None,
        };
        if let Some(brush) = node.find("winBrush") {
            fill.fill_color = color(brush.attr("faceColor"));
        }
        if let Some(gradation) = node.find("gradation") {
            let gradient = gradation_of(gradation);
            if let Some(first) = gradient.colors.first().copied() {
                fill.fill_color = fill.fill_color.or(Some(first));
                fill.gradation = Some(gradient);
            }
        }
        if let Some(image) = node.find("imgBrush") {
            fill.image_fill = image.first("img").and_then(|img| {
                let binary_id = img.attr("binaryItemIDRef").filter(|id| !id.is_empty())?;
                Some(ImageFill {
                    mode: image.attr("mode").unwrap_or("TOTAL").to_string(),
                    binary_id: binary_id.to_string(),
                    bright: narrow(img.int("bright").unwrap_or(0)),
                    contrast: narrow(img.int("contrast").unwrap_or(0)),
                    effect: img.attr("effect").unwrap_or("REAL_PIC").to_string(),
                })
            });
        }
        fills.insert(fill.id, fill);
    }
    document.border_fills = fills.into_values().collect();
}

fn parse_char_prs(head: &Node, document: &mut Document) {
    let mut values = BTreeMap::new();
    let mut nodes = Vec::new();
    head.find_all("charPr", &mut nodes);
    for node in nodes {
        let [font_ref, ratio, spacing, rel_sz, offset, bold, italic, supscript, sub_script, emboss, engrave, outline, shadow, underline, strikeout] =
            node.first_each([
                "fontRef",
                "ratio",
                "spacing",
                "relSz",
                "offset",
                "bold",
                "italic",
                "supscript",
                "subscript",
                "emboss",
                "engrave",
                "outline",
                "shadow",
                "underline",
                "strikeout",
            ]);
        let height = node.num("height").unwrap_or(1000.0);
        let text_color = color(node.attr("textColor")).unwrap_or(0);
        let shadow_type = shadow
            .and_then(|shadow| shadow.attr("type"))
            .unwrap_or("NONE")
            .to_string();
        let shadow_offset = |name: &str| {
            shadow
                .and_then(|shadow| shadow.num(name))
                .filter(|value| value.is_finite())
                .unwrap_or(0.0)
        };
        let underline_attr = |name: &str, default: &str| {
            underline
                .and_then(|underline| underline.attr(name))
                .unwrap_or(default)
                .to_string()
        };
        let mut value = CharPr {
            id: narrow(node.int("id").unwrap_or(0)),
            height,
            text_color,
            shade_color: color(node.attr("shadeColor")),
            font_ref: BTreeMap::new(),
            ratio: read_number_map(ratio),
            spacing: read_number_map(spacing),
            rel_sz: read_number_map(rel_sz),
            offset: read_number_map(offset),
            bold: bold.is_some(),
            italic: italic.is_some(),
            underline: underline_attr("type", "NONE"),
            underline_color: underline.map_or(0, |underline| {
                color(underline.attr("color")).unwrap_or(text_color)
            }),
            underline_shape: underline_attr("shape", "SOLID"),
            sym_mark: node.attr("symMark").unwrap_or("NONE").to_string(),
            border_fill_id_ref: narrow(node.int("borderFillIDRef").unwrap_or(0)),
            strikeout_color: strikeout
                .map_or(0, |strikeout| color(strikeout.attr("color")).unwrap_or(0)),
            shadow: !matches!(shadow_type.as_str(), "NONE" | ""),
            shadow_offset_x: shadow_offset("offsetX"),
            shadow_offset_y: shadow_offset("offsetY"),
            shadow_color: shadow.map_or(0, |shadow| color(shadow.attr("color")).unwrap_or(0)),
            shadow_type,
            strikeout: strikeout.is_some_and(|strikeout| {
                let shape = strikeout.attr("shape").unwrap_or("NONE");
                let line_type = strikeout.attr("type").unwrap_or("SOLID");
                !matches!(shape, "NONE" | "3D" | "") && line_type != "NONE"
            }),
            supscript: supscript.is_some(),
            sub_script: sub_script.is_some(),
            emboss: emboss.is_some(),
            engrave: engrave.is_some(),
            outline: outline
                .and_then(|outline| outline.attr("type"))
                .is_some_and(|kind| !matches!(kind, "NONE" | "")),
            use_font_space: node.bool("useFontSpace"),
            kerning: node.bool("useKerning"),
        };
        if let Some(reference) = font_ref {
            for language in LANGS {
                if let Some(id) = reference.int(language) {
                    value.font_ref.insert(language.to_string(), narrow(id));
                }
            }
        }
        values.insert(value.id, value);
    }
    document.char_prs = values.into_values().collect();
}

fn switched<'a>(node: &'a Node, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
    node.children.iter().flat_map(move |child| {
        let holder = if child.name == "switch" {
            child
                .all("case")
                .find(|case| {
                    matches!(
                        case.attr("required-namespace"),
                        Some(
                            "http://www.hancom.co.kr/hwpml/2016/HwpUnitChar"
                                | "http://www.hancom.co.kr/hwpml/2011/paragraph"
                                | "http://www.hancom.co.kr/hwpml/2016/paragraph"
                        )
                    )
                })
                .or_else(|| child.first("default"))
        } else {
            None
        };
        let direct = (child.name == name).then_some(child);
        direct
            .into_iter()
            .chain(holder.into_iter().flat_map(move |holder| holder.all(name)))
    })
}

const HWP_UNIT_CHAR: &str = "http://www.hancom.co.kr/hwpml/2016/HwpUnitChar";

fn unit_switched<'a>(node: &'a Node, name: &'a str) -> Vec<(&'a Node, f64)> {
    let mut found = Vec::new();
    for child in &node.children {
        if child.name == name {
            found.push((child, 0.5));
        } else if child.name == "switch" {
            let case = child
                .all("case")
                .find(|case| case.attr("required-namespace") == Some(HWP_UNIT_CHAR));
            match case {
                Some(case) => found.extend(case.all(name).map(|item| (item, 1.0))),
                None => found.extend(
                    child
                        .first("default")
                        .into_iter()
                        .flat_map(|default| default.all(name))
                        .map(|item| (item, 0.5)),
                ),
            }
        }
    }
    found
}

fn parse_tab_prs(head: &Node, document: &mut Document) {
    let mut values = BTreeMap::new();
    let mut nodes = Vec::new();
    head.find_all("tabPr", &mut nodes);
    for node in nodes {
        let mut tab = TabPr {
            id: narrow(node.int("id").unwrap_or(0)),
            auto_left: node.bool("autoTabLeft"),
            auto_right: node.bool("autoTabRight"),
            stops: Vec::new(),
        };
        for (item, scale) in unit_switched(node, "tabItem") {
            let stop = TabStop {
                position: item.num("pos").unwrap_or(0.0) * scale,
                kind: tab_kind(item.attr("type")),
                leader: tab_leader(item.attr("leader")),
            };
            if stop.position.is_finite() && stop.position >= 0.0 {
                tab.stops.push(stop);
            }
        }
        values.insert(tab.id, tab);
    }
    document.tab_prs = values.into_values().collect();
}

fn parse_para_prs(head: &Node, document: &mut Document) {
    let mut values = BTreeMap::new();
    let mut nodes = Vec::new();
    head.find_all("paraPr", &mut nodes);
    for node in nodes {
        let [align, breaks, border] = node.first_each(["align", "breakSetting", "border"]);
        let heading = switched(node, "heading").next();
        let line_spacing = unit_switched(node, "lineSpacing").first().copied();
        let text = |source: Option<&Node>, name: &str, default: &str| {
            source
                .and_then(|source| source.attr(name))
                .unwrap_or(default)
                .to_string()
        };
        let flag = |source: Option<&Node>, name: &str| source.is_some_and(|node| node.bool(name));
        let line_spacing_type = text(line_spacing.map(|(node, _)| node), "type", "PERCENT");
        let line_spacing = match line_spacing {
            Some((spacing, _)) if line_spacing_type == "PERCENT" => {
                spacing.num("value").unwrap_or(160.0)
            }
            Some((spacing, scale)) => length_value(spacing, scale),
            None => 160.0,
        };
        let mut value = ParaPr {
            id: narrow(node.int("id").unwrap_or(0)),
            align: text(align, "horizontal", "JUSTIFY"),
            vert_align: text(align, "vertical", "BASELINE"),
            margin_left: 0.0,
            margin_right: 0.0,
            indent: 0.0,
            prev: 0.0,
            next: 0.0,
            line_spacing_type,
            line_spacing,
            heading_type: text(heading, "type", "NONE"),
            heading_id_ref: heading.map_or(0, |node| narrow(node.int("idRef").unwrap_or(0))),
            heading_level: heading.map_or(0, |node| narrow(node.int("level").unwrap_or(0))),
            tab_pr_id_ref: narrow(node.int("tabPrIDRef").unwrap_or(0)),
            border_fill_id_ref: border
                .and_then(|border| border.int("borderFillIDRef"))
                .map(narrow)
                .unwrap_or(0),
            border_offsets: border.map_or_else(Default::default, |node| {
                hwp_model::model::Margins {
                    left: node.num("offsetLeft").unwrap_or(0.0),
                    right: node.num("offsetRight").unwrap_or(0.0),
                    top: node.num("offsetTop").unwrap_or(0.0),
                    bottom: node.num("offsetBottom").unwrap_or(0.0),
                }
            }),
            break_latin_word: text(breaks, "breakLatinWord", "KEEP_WORD"),
            break_non_latin_word: text(breaks, "breakNonLatinWord", "BREAK_WORD"),
            line_wrap: text(breaks, "lineWrap", "BREAK"),
            keep_with_next: flag(breaks, "keepWithNext"),
            page_break_before: flag(breaks, "pageBreakBefore"),
            widow_orphan: flag(breaks, "widowOrphan"),
            keep_lines: flag(breaks, "keepLines"),
            snap_to_grid: node
                .attr("snapToGrid")
                .map(|_| node.bool("snapToGrid"))
                .unwrap_or(true),
            condense: node
                .int("condense")
                .and_then(|value| u8::try_from(value).ok())
                .unwrap_or(0),
            font_line_height: node.bool("fontLineHeight"),
            connect: flag(border, "connect"),
            ignore_margin: flag(border, "ignoreMargin"),
            tail_shape: false,
        };
        if let Some(&(margin, scale)) = unit_switched(node, "margin").first() {
            let [indent, left, right, prev, next] =
                margin.first_each(["intent", "left", "right", "prev", "next"]);
            let length = |node: Option<&Node>| node.map_or(0.0, |node| length_value(node, scale));
            value.indent = length(indent);
            value.margin_left = length(left);
            value.margin_right = length(right);
            value.prev = length(prev);
            value.next = length(next);
        }
        values.insert(value.id, value);
    }
    document.para_prs = values.into_values().collect();
}

fn parse_numberings(head: &Node, document: &mut Document, warnings: &mut Vec<hwp_model::Warning>) {
    let mut values = BTreeMap::new();
    let mut nodes = Vec::new();
    head.find_all("numbering", &mut nodes);
    for node in nodes {
        let mut numbering = Numbering {
            id: narrow(node.int("id").unwrap_or(0)),
            start: narrow(node.int("start").unwrap_or(0)),
            heads: Vec::new(),
        };
        for head in node.all("paraHead") {
            let mut item = NumberingHead {
                level: narrow(head.int("level").unwrap_or(1)),
                format: hwp_model::num::hwpx_format(
                    head.attr("numFormat").unwrap_or("DIGIT"),
                    warnings,
                ),
                text: head.all_text(),
                align: head.attr("align").unwrap_or("LEFT").to_string(),
                start: narrow(head.int("start").unwrap_or(1)),
                char_pr_id: None,
                para: read_para_head(head),
            };
            if let Some(id) = head.int("charPrIDRef").filter(|value| *value != NO_ID) {
                item.char_pr_id = Some(narrow(id));
            }
            numbering.add_head(item);
        }
        values.insert(numbering.id, numbering);
    }
    document.numberings = values.into_values().collect();
}

fn parse_bullets(head: &Node, document: &mut Document) {
    let mut values = BTreeMap::new();
    let mut nodes = Vec::new();
    head.find_all("bullet", &mut nodes);
    for node in nodes {
        let mut bullet = Bullet {
            id: narrow(node.int("id").unwrap_or(0)),
            char: node.attr("char").unwrap_or("•").to_string(),
            char_pr_id: None,
            para: ParaHead::default(),
        };
        if let Some(head) = node.first("paraHead") {
            bullet.para = read_para_head(head);
            if let Some(id) = head.int("charPrIDRef").filter(|value| *value != NO_ID) {
                bullet.char_pr_id = Some(narrow(id));
            }
        }
        values.insert(bullet.id, bullet);
    }
    document.bullets = values.into_values().collect();
}

fn parse_styles(head: &Node, document: &mut Document) {
    let mut values = BTreeMap::new();
    let mut nodes = Vec::new();
    head.find_all("style", &mut nodes);
    for node in nodes {
        let Some(id) = node.int("id") else {
            continue;
        };
        values.insert(
            narrow(id),
            Style {
                id: narrow(id),
                para_pr_id: narrow(node.int("paraPrIDRef").unwrap_or(0)),
                char_pr_id: narrow(node.int("charPrIDRef").unwrap_or(0)),
                eng_name: node.attr("engName").unwrap_or_default().to_string(),
            },
        );
    }
    document.styles = values.into_values().collect();
}

fn read_border(node: Option<&Node>) -> Border {
    let Some(node) = node else {
        return Border::default();
    };
    Border {
        border_type: node.attr("type").unwrap_or("NONE").to_string(),
        width: node.attr("width").and_then(millimetres).unwrap_or(0.1),
        color: color(node.attr("color")).unwrap_or(0),
    }
}

fn read_number_map(values: Option<&Node>) -> BTreeMap<String, f64> {
    let Some(values) = values else {
        return BTreeMap::new();
    };
    LANGS
        .iter()
        .filter_map(|language| Some((language.to_string(), values.num(language)?)))
        .collect()
}

fn read_para_head(node: &Node) -> ParaHead {
    ParaHead {
        auto_indent: node.bool("autoIndent"),
        use_inst_width: node.bool("useInstWidth"),
        width_adjust: node.num("widthAdjust").unwrap_or(0.0),
        text_offset_percent: node.attr("textOffsetType").unwrap_or("PERCENT") == "PERCENT",
        text_offset: node.num("textOffset").unwrap_or(0.0),
    }
}

fn length_value(value: &Node, scale: f64) -> f64 {
    let number = value.num("value").unwrap_or(0.0);
    match value.attr("unit").unwrap_or("HWPUNIT") {
        "MM" => number * 7200.0 / 25.4,
        "CHAR" => number * CHAR_HWPUNIT / 100.0,
        "HWPUNIT"
            if scale == 0.5
                && number.fract() == 0.0
                && number >= f64::from(i32::MIN)
                && number <= f64::from(i32::MAX) =>
        {
            paragraph_length(number as i32)
        }
        _ => number * scale,
    }
}

pub(crate) fn color(value: Option<&str>) -> Option<u32> {
    let value = value?.trim_matches(|character: char| character == ' ' || character == '\t');
    if value.is_empty() || value.eq_ignore_ascii_case("none") {
        return None;
    }
    let value = value.strip_prefix('#').unwrap_or(value);
    if value.len() != 6 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(value, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hidden(flags: &str) -> bool {
        let xml =
            format!(r#"<hh:head xmlns:hh="h"><hh:trackchageConfig flags="{flags}"/></hh:head>"#);
        let head = super::super::dom::parse(xml.as_bytes()).unwrap();
        let mut document = Document::default();
        parse_header(&head, &mut document, &mut Vec::new());
        document.track_markup_hidden
    }

    #[test]
    fn track_config_flag_four_hides_change_markup() {
        assert!(hidden("60"));
        assert!(!hidden("56"));
    }
}

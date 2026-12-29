use super::{invalid_xml, xml, Dialect, EditError, Edits, Part, Revision, Updated};
use hwp_model::{Document, ParagraphOrigin};
use std::collections::BTreeMap;
use std::ops::Range;

#[derive(Clone, Debug)]
pub struct TextSelection {
    pub origin: ParagraphOrigin,
    pub expected: String,
    pub chars: Range<usize>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CharacterStyle {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub size_points: Option<u16>,
    pub rgb: Option<[u8; 3]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alignment {
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ParagraphStyle {
    pub alignment: Option<Alignment>,
    pub line_spacing_percent: Option<u16>,
}

impl Revision {
    pub fn style_character(
        &self,
        selection: &TextSelection,
        style: CharacterStyle,
        model: &Document,
    ) -> Result<(Self, Updated), EditError> {
        if style.size_points.is_some_and(|n| !(1..=200).contains(&n)) {
            return Err(EditError::InvalidReplacement);
        }
        let dialect = self.dialect();
        let index = selection.origin.section;
        let part = self.part(Part::Section(index))?;
        let data = part.body();
        let root = self.section_root(data)?;
        let paragraph = paragraph(dialect, &root, selection.origin)?;
        let syntax = dialect.choose(super::super::HWPX_RUN, super::super::hml::RUN);
        let run_name = dialect.choose("run", "TEXT");
        let run_text = |run: &xml::Element| -> String {
            match dialect {
                Dialect::Hwpx => super::super::run_chars(run).collect(),
                Dialect::Hml => super::super::hml::chars(run).collect(),
            }
        };
        let current: String = paragraph.named(run_name).map(run_text).collect();
        if current != selection.expected
            || selection.chars.is_empty()
            || selection.chars.end > current.chars().count()
        {
            return Err(super::super::stale_selection());
        }

        let header_part = self.part(Part::Header)?;
        let header = header_part.body();
        let header_root = xml::parse(header)?;
        let names = dialect.choose(("charProperties", "charPr"), ("CHARSHAPELIST", "CHARSHAPE"));
        let list = property_list(&header_root, names.0)?;
        let mut additions = Vec::new();
        let mut replaced = BTreeMap::new();
        let mut edits = Edits::new(data);
        let mut position = 0;
        for run in paragraph.named(run_name) {
            let start = position;
            position += run_text(run).chars().count();
            if position <= selection.chars.start
                || start >= selection.chars.end
                || start == position
            {
                continue;
            }
            let original = run.number(syntax.style).unwrap_or(0);
            let destination = if let Some(&id) = replaced.get(&original) {
                id
            } else {
                let id = duplicate_property(
                    dialect,
                    list,
                    names.1,
                    original,
                    header,
                    &mut additions,
                    |property, edits| character_fields(dialect, property, edits, style),
                )?;
                replaced.insert(original, id);
                id
            };
            if destination != original {
                super::super::split_run(
                    run,
                    &selection.chars,
                    start,
                    destination,
                    &mut edits,
                    syntax,
                )?;
            }
        }
        if edits.patches.is_empty() {
            return Err(no_change());
        }
        super::super::remove_layout(paragraph, &mut edits);
        let header = finish_header(dialect, list, names.1, header, additions)
            .map(|header| header_part.with_body(&header));
        self.with_edit(index, part.with_body(&edits.finish()), header, model)
    }

    pub fn style_paragraph(
        &self,
        origin: ParagraphOrigin,
        style: ParagraphStyle,
        model: &Document,
    ) -> Result<(Self, Updated), EditError> {
        if style
            .line_spacing_percent
            .is_some_and(|n| !(50..=500).contains(&n))
        {
            return Err(EditError::InvalidReplacement);
        }
        let dialect = self.dialect();
        let part = self.part(Part::Section(origin.section))?;
        let data = part.body();
        let root = self.section_root(data)?;
        let target = paragraph(dialect, &root, origin)?;
        let header_part = self.part(Part::Header)?;
        let header = header_part.body();
        let header_root = xml::parse(header)?;
        let names = dialect.choose(
            ("paraProperties", "paraPr", "paraPrIDRef"),
            ("PARASHAPELIST", "PARASHAPE", "ParaShape"),
        );
        let list = property_list(&header_root, names.0)?;
        let previous = target.number(names.2).unwrap_or(0);
        let mut additions = Vec::new();
        let id = duplicate_property(
            dialect,
            list,
            names.1,
            previous,
            header,
            &mut additions,
            |property, edits| paragraph_fields(dialect, property, edits, style),
        )?;
        if id == previous {
            return Err(no_change());
        }
        let mut edits = Edits::new(data);
        target.set(&mut edits, names.2, &id.to_string());
        super::super::remove_layout(target, &mut edits);
        let header = finish_header(dialect, list, names.1, header, additions)
            .map(|header| header_part.with_body(&header));
        self.with_edit(
            origin.section,
            part.with_body(&edits.finish()),
            header,
            model,
        )
    }
}

fn paragraph(
    dialect: Dialect,
    root: &xml::Element,
    origin: ParagraphOrigin,
) -> Result<&xml::Element, EditError> {
    let tag = dialect.choose("p", "P");
    root.walk()
        .filter(|node| node.local() == tag)
        .nth(origin.ordinal as usize)
        .ok_or(EditError::NotFound)
}

fn property_list<'a>(root: &'a xml::Element, name: &str) -> Result<&'a xml::Element, EditError> {
    root.walk()
        .find(|node| node.local() == name)
        .ok_or_else(invalid_xml)
}

fn duplicate_property(
    dialect: Dialect,
    list: &xml::Element,
    tag: &str,
    previous: i32,
    data: &[u8],
    additions: &mut Vec<(i32, String)>,
    update: impl Fn(&xml::Element, &mut Edits<'_>) -> Result<(), EditError>,
) -> Result<i32, EditError> {
    let id_name = dialect.choose("id", "Id");
    let property = list
        .named(tag)
        .find(|node| node.number(id_name) == Some(previous))
        .ok_or_else(invalid_xml)?;
    let mut edits = Edits::new(data);
    update(property, &mut edits)?;
    if edits.patches.is_empty() {
        return Ok(previous);
    }

    property.set(&mut edits, id_name, "0");
    let normalized = edits.apply(property.range());
    for candidate in list.named(tag) {
        let Some(id) = candidate.number(id_name) else {
            continue;
        };
        let mut comparison = Edits::new(data);
        candidate.set(&mut comparison, id_name, "0");
        if comparison.apply(candidate.range()) == normalized {
            return Ok(id);
        }
    }

    let id = list
        .named(tag)
        .filter_map(|node| node.number(id_name))
        .chain(additions.iter().map(|(id, _)| *id))
        .max()
        .unwrap_or(-1)
        .checked_add(1)
        .filter(|id| *id < 4096)
        .ok_or_else(invalid_xml)?;
    let text = String::from_utf8(normalized).map_err(|_| invalid_xml())?;
    let normalized = xml::parse(text.as_bytes())?;
    let mut edits = Edits::new(text.as_bytes());
    normalized.set(&mut edits, id_name, &id.to_string());
    let text = String::from_utf8(edits.finish()).map_err(|_| invalid_xml())?;
    additions.push((id, text));
    Ok(id)
}

fn finish_header(
    dialect: Dialect,
    list: &xml::Element,
    tag: &str,
    data: &[u8],
    additions: Vec<(i32, String)>,
) -> Option<Vec<u8>> {
    if additions.is_empty() {
        return None;
    }
    let mut edits = Edits::new(data);
    let count = dialect.choose("itemCnt", "Count");
    if list.attr(count).is_some() {
        list.set(
            &mut edits,
            count,
            &(list.named(tag).count() + additions.len()).to_string(),
        );
    }
    list.append(
        &mut edits,
        additions.into_iter().map(|(_, xml)| xml).collect(),
    );
    Some(edits.finish())
}

fn character_fields(
    dialect: Dialect,
    property: &xml::Element,
    edits: &mut Edits<'_>,
    style: CharacterStyle,
) -> Result<(), EditError> {
    if let Some(size) = style.size_points {
        property.set(
            edits,
            dialect.choose("height", "Height"),
            &(u32::from(size) * 100).to_string(),
        );
    }
    if let Some([red, green, blue]) = style.rgb {
        let color = match dialect {
            Dialect::Hwpx => format!("#{red:02X}{green:02X}{blue:02X}"),
            Dialect::Hml => {
                ((u32::from(blue) << 16) | (u32::from(green) << 8) | u32::from(red)).to_string()
            }
        };
        property.set(edits, dialect.choose("textColor", "TextColor"), &color);
    }
    let mut appended = String::new();
    for (name, value) in [
        (dialect.choose("bold", "BOLD"), style.bold),
        (dialect.choose("italic", "ITALIC"), style.italic),
    ] {
        match (value, property.named(name).next()) {
            (Some(false), Some(node)) => edits.replace(node.range(), ""),
            (Some(true), None) => {
                let tag = property.qualified(name);
                let following = property.elements().find(|child| {
                    matches!(
                        child.local(),
                        "underline"
                            | "strikeout"
                            | "outline"
                            | "shadow"
                            | "emboss"
                            | "engrave"
                            | "supscript"
                            | "subscript"
                            | "UNDERLINE"
                            | "STRIKEOUT"
                            | "OUTLINE"
                            | "SHADOW"
                            | "EMBOSS"
                            | "ENGRAVE"
                            | "SUPERSCRIPT"
                            | "SUBSCRIPT"
                    ) || name.eq_ignore_ascii_case("bold")
                        && child.local().eq_ignore_ascii_case("italic")
                });
                if let Some(node) = following {
                    let at = node.opening.start;
                    edits.replace(at..at, format!("<{tag}/>"));
                } else {
                    appended.push_str(&format!("<{tag}/>"));
                }
            }
            _ => {}
        }
    }
    if !appended.is_empty() {
        property.append(edits, appended);
    }
    Ok(())
}

fn paragraph_fields(
    dialect: Dialect,
    property: &xml::Element,
    edits: &mut Edits<'_>,
    style: ParagraphStyle,
) -> Result<(), EditError> {
    let mut appended = String::new();
    if let Some(align) = style.alignment {
        let align = match align {
            Alignment::Left => "Left",
            Alignment::Center => "Center",
            Alignment::Right => "Right",
            Alignment::Justify => "Justify",
        };
        match dialect {
            Dialect::Hwpx => {
                let value = align.to_ascii_uppercase();
                if let Some(node) = property.named("align").next() {
                    node.set(edits, "horizontal", &value);
                } else {
                    let tag = property.qualified("align");
                    let markup = format!("<{tag} horizontal=\"{value}\" vertical=\"BASELINE\"/>");
                    if property.closing.is_empty() {
                        appended.push_str(&markup);
                    } else {
                        edits.replace(property.opening.end..property.opening.end, markup);
                    }
                }
            }
            Dialect::Hml => property.set(edits, "Align", align),
        }
    }
    if let Some(value) = style.line_spacing_percent {
        let value = value.to_string();
        match dialect {
            Dialect::Hwpx => {
                let nodes: Vec<_> = property
                    .walk()
                    .filter(|node| node.local() == "lineSpacing")
                    .collect();
                if nodes.is_empty() {
                    let tag = property.qualified("lineSpacing");
                    appended.push_str(&format!(
                        "<{tag} type=\"PERCENT\" value=\"{value}\" unit=\"HWPUNIT\"/>"
                    ));
                }
                for node in nodes {
                    node.set(edits, "type", "PERCENT");
                    node.set(edits, "value", &value);
                }
            }
            Dialect::Hml => {
                if let Some(node) = property.named("PARAMARGIN").next() {
                    node.set(edits, "LineSpacingType", "Percent");
                    node.set(edits, "LineSpacing", &value);
                } else {
                    property.append(
                        edits,
                        format!(
                            "<PARAMARGIN LineSpacingType=\"Percent\" LineSpacing=\"{value}\"/>"
                        ),
                    );
                }
            }
        }
    }
    if !appended.is_empty() {
        property.append(edits, appended);
    }
    Ok(())
}

pub(super) fn no_change() -> EditError {
    EditError::Write("바뀐 것이 없어요".into())
}

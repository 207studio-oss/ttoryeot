use super::{
    invalid_ids, invalid_xml, preservation_error, split_run, stale_selection, xml, Change, Check,
    Child, EditError, Edits, Element, RunSyntax, Selection,
};
use crate::edit::XmlFormat;
use crate::xml_part::XmlPart;
use hwp_hwpml as hwpml;
use hwp_model::ParseOptions;
use std::collections::{BTreeMap, BTreeSet};

pub(super) const RUN: RunSyntax = RunSyntax {
    style: "CharShape",
    text: "CHAR",
    child_text,
};

pub(super) fn font_names(
    bytes: &[u8],
    key: impl Fn(&str) -> String,
) -> Result<Vec<String>, EditError> {
    let parsed = hwpml::parse(bytes, &ParseOptions::default()).map_err(|_| invalid_xml())?;
    let mut seen = BTreeSet::new();
    Ok(parsed
        .document
        .font_faces
        .values()
        .flatten()
        .filter(|face| !face.name.is_empty() && seen.insert(key(&face.name)))
        .map(|face| face.name.clone())
        .collect())
}

pub(super) fn apply(
    bytes: &[u8],
    change: &Change,
    key: impl Fn(&str) -> String,
    check: Check,
) -> Result<Vec<u8>, EditError> {
    let part = XmlPart::new(
        hwpml::decode(bytes)
            .map_err(|_| invalid_xml())?
            .into_owned(),
    );
    let data = part.body();
    let face_offsets: BTreeSet<_> = {
        let root = hwpml::read_root(data).map_err(|_| invalid_xml())?;
        let mapping = root
            .first("HEAD")
            .and_then(|head| head.first("MAPPINGTABLE"))
            .ok_or_else(invalid_xml)?;
        hwpml::font_faces(mapping)
            .into_iter()
            .map(|face| face.source_range.start)
            .collect()
    };
    let root = xml::parse(data)?;
    let mapping = root
        .named("HEAD")
        .next()
        .and_then(|head| head.named("MAPPINGTABLE").next())
        .ok_or_else(invalid_xml)?;
    let faces: Vec<_> = mapping
        .walk()
        .filter(|node| face_offsets.contains(&node.opening.start))
        .collect();
    if faces.is_empty() {
        return Err(invalid_xml());
    }
    let mut edits = Edits::new(data);
    match change {
        Change::Replace { from, to } => {
            let from = key(from);
            if from != key(to) {
                for font in faces.iter().flat_map(|group| group.named("FONT")) {
                    if font.attr("Name").is_some_and(|name| key(name) == from) {
                        font.set(&mut edits, "Name", to);
                    }
                }
            }
        }
        Change::Selection(selection) => {
            select(&root, mapping, &faces, selection, &key, &mut edits)?
        }
    }
    if edits.patches.is_empty() {
        return Ok(bytes.to_vec());
    }
    let revised = part.with_body(&edits.finish()).into_bytes();
    let output = hwpml::encode_like(&revised, bytes).map_err(|_| invalid_xml())?;
    if check == Check::Full {
        hwpml::parse(&output, &ParseOptions::default()).map_err(|_| preservation_error())?;
    }
    Ok(output)
}

fn child_text(child: &Child) -> String {
    match child {
        Child::Text { value, .. } => value.clone(),
        Child::Markup(_) => String::new(),
        Child::Element(node) => XmlFormat::Hml
            .element_char(node.local())
            .map_or_else(String::new, String::from),
    }
}

pub(super) fn chars(run: &Element) -> impl Iterator<Item = char> + '_ {
    run.named(RUN.text)
        .flat_map(|text| &text.children)
        .flat_map(|child| child_text(child).chars().collect::<Vec<_>>())
}

fn next_id<'a>(nodes: impl Iterator<Item = &'a Element>) -> Result<i32, EditError> {
    let id = nodes
        .filter_map(|node| node.number("Id"))
        .max()
        .unwrap_or(-1)
        .checked_add(1)
        .ok_or_else(invalid_ids)?;
    if (0..hwpml::MAX_ID as i32).contains(&id) {
        Ok(id)
    } else {
        Err(invalid_ids())
    }
}

fn update_count(node: &Element, tag: &str, added: usize, edits: &mut Edits<'_>) {
    if node.attr("Count").is_some() {
        node.set(
            edits,
            "Count",
            &(node.named(tag).count() + added).to_string(),
        );
    }
}

fn select(
    root: &Element,
    mapping: &Element,
    faces: &[&Element],
    selection: &Selection,
    key: &impl Fn(&str) -> String,
    edits: &mut Edits<'_>,
) -> Result<(), EditError> {
    let paragraph = root
        .named("BODY")
        .next()
        .and_then(|body| body.named("SECTION").nth(selection.origin.section as usize))
        .and_then(|section| {
            section
                .walk()
                .filter(|node| node.local() == "P")
                .nth(selection.origin.ordinal as usize)
        })
        .ok_or_else(stale_selection)?;
    let run_text: String = paragraph.named("TEXT").flat_map(chars).collect();
    if run_text != selection.expected
        || selection.chars.is_empty()
        || selection.chars.end > run_text.chars().count()
    {
        return Err(stale_selection());
    }

    let mut targets = BTreeMap::new();
    let wanted = key(&selection.face);
    for group in faces {
        let known = group
            .named("FONT")
            .find(|node| node.attr("Name").is_some_and(|name| key(name) == wanted));
        let id = if let Some(font) = known {
            font.number("Id").ok_or_else(invalid_ids)?
        } else {
            let id = next_id(group.named("FONT"))?;
            let name = xml::escape(&selection.face);
            group.append(
                edits,
                format!("<FONT Id=\"{id}\" Type=\"TTF\" Name=\"{name}\"/>"),
            );
            update_count(group, "FONT", 1, edits);
            id
        };
        let lang = group.attr("Lang").unwrap_or("Hangul");
        for canonical in [
            "Hangul", "Latin", "Hanja", "Japanese", "Other", "Symbol", "User",
        ] {
            if lang.eq_ignore_ascii_case(canonical) {
                targets.insert(canonical, id);
            }
        }
    }
    if targets.is_empty() {
        return Err(invalid_xml());
    }

    let properties = mapping
        .named("CHARSHAPELIST")
        .next()
        .ok_or_else(invalid_xml)?;
    let mut next = next_id(properties.named("CHARSHAPE"))?;
    let mut resolved = BTreeMap::new();
    let mut added = String::new();
    let mut position = 0;
    for run in paragraph.named("TEXT") {
        let start = position;
        position += chars(run).count();
        if position == start || position <= selection.chars.start || start >= selection.chars.end {
            continue;
        }
        let source = run.number(RUN.style).unwrap_or_default();
        let target = if let Some(&target) = resolved.get(&source) {
            target
        } else {
            let property = properties
                .named("CHARSHAPE")
                .find(|node| node.number("Id") == Some(source))
                .ok_or_else(invalid_ids)?;
            let refs = property.named("FONTID").next().ok_or_else(invalid_xml)?;
            let target = if targets
                .iter()
                .all(|(lang, id)| refs.number(lang) == Some(*id))
            {
                source
            } else {
                if next >= hwpml::MAX_ID as i32 {
                    return Err(invalid_ids());
                }
                let mut copy = Edits::new(edits.data);
                for (lang, id) in &targets {
                    refs.set(&mut copy, lang, &id.to_string());
                }
                property.set(&mut copy, "Id", &next.to_string());
                added.push_str(
                    std::str::from_utf8(&copy.apply(property.range()))
                        .map_err(|_| invalid_xml())?,
                );
                next += 1;
                next - 1
            };
            resolved.insert(source, target);
            target
        };
        if target != source {
            split_run(run, &selection.chars, start, target, edits, RUN)?;
        }
    }
    if added.is_empty() {
        edits.patches.clear();
    } else {
        properties.append(edits, added);
        update_count(
            properties,
            "CHARSHAPE",
            resolved.iter().filter(|(old, new)| old != new).count(),
            edits,
        );
    }
    Ok(())
}

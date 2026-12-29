mod hml;
pub mod native;
mod xml;

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use hwp_model::model::{Document, ParagraphOrigin};
use hwp_model::ParseOptions;

use super::edit::{Check, EditError, XmlFormat};
use super::zip::MiniZip;
use super::{crypt, section_entries, Package, HEADER_PATH, MASTER_PAGE_PREFIX};
use xml::{escape, Child, Element, Signature};

const LANGUAGES: [&str; 7] = [
    "hangul", "latin", "hanja", "japanese", "other", "symbol", "user",
];

#[derive(Debug, Clone)]
pub struct Selection {
    pub origin: ParagraphOrigin,
    pub expected: String,
    pub chars: Range<usize>,
    pub face: String,
}

#[derive(Debug, Clone)]
pub enum Change {
    Selection(Selection),
    Replace { from: String, to: String },
}

fn invalid_xml() -> EditError {
    EditError::Write("문서의 XML을 읽지 못했어요".into())
}

fn invalid_ids() -> EditError {
    EditError::Write("이 문서는 글꼴이나 글자 모양 번호가 이어져 있지 않아요".into())
}

fn stale_selection() -> EditError {
    EditError::Write("이 문단이 바뀌었어요. 다시 골라 주세요".into())
}

#[derive(Default)]
struct Edits<'a> {
    patches: Vec<(Range<usize>, String)>,
    data: &'a [u8],
}

impl<'a> Edits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            patches: Vec::new(),
        }
    }

    fn replace(&mut self, span: Range<usize>, text: impl Into<String>) {
        self.patches.push((span, text.into()));
    }

    fn apply(mut self, span: Range<usize>) -> Vec<u8> {
        self.patches.sort_by_key(|(range, _)| range.start);
        let mut cursor = span.start;
        let mut output = Vec::with_capacity(span.len());
        for (range, new) in self.patches {
            debug_assert!(cursor <= range.start && range.end <= span.end);
            output.extend_from_slice(&self.data[cursor..range.start]);
            output.extend_from_slice(new.as_bytes());
            cursor = range.end;
        }
        output.extend_from_slice(&self.data[cursor..span.end]);
        output
    }

    fn finish(self) -> Vec<u8> {
        let len = self.data.len();
        self.apply(0..len)
    }
}

fn open(bytes: &[u8]) -> Result<Package<'_>, EditError> {
    let zip = MiniZip::new(bytes).ok_or(EditError::NotHwpx)?;
    match crypt::unlock(&zip, None, &mut Vec::new()) {
        Ok(opened) if opened.is_empty() => Ok(Package::new(zip, opened)),
        Err(hwp_model::Fatal::CorruptDocument(_)) => Err(EditError::NotHwpx),
        _ => Err(EditError::Encrypted),
    }
}

struct FontTable<'a> {
    node: &'a Element,
    faces: Vec<&'a Element>,
}

struct Header<'a> {
    tables: BTreeMap<&'static str, FontTable<'a>>,
    property_list: &'a Element,
    properties: Vec<&'a Element>,
}

fn only<'a>(nodes: impl Iterator<Item = &'a Element>) -> Result<&'a Element, EditError> {
    let collected: Vec<_> = nodes.collect();
    match collected.as_slice() {
        [item] => Ok(item),
        _ => Err(invalid_xml()),
    }
}

fn contiguous(nodes: &[&Element]) -> Result<(), EditError> {
    for (index, node) in nodes.iter().enumerate() {
        if node.number("id").and_then(|id| usize::try_from(id).ok()) != Some(index) {
            return Err(invalid_ids());
        }
    }
    Ok(())
}

impl<'a> Header<'a> {
    fn face(&self, language: &str, id: i32) -> Option<&Element> {
        let index = usize::try_from(id).ok()?;
        let face = |language| self.tables.get(language)?.faces.get(index).copied();
        face(language).or_else(|| face("hangul"))
    }

    fn read(root: &'a Element) -> Result<Self, EditError> {
        let mut tables = BTreeMap::new();
        let fontfaces = only(root.walk().filter(|node| node.local() == "fontfaces"))?;
        for table in fontfaces.named("fontface") {
            let lang = table.attr("lang").unwrap_or("HANGUL");
            let Some(language) = LANGUAGES
                .into_iter()
                .find(|group| lang.eq_ignore_ascii_case(group))
            else {
                continue;
            };
            let faces: Vec<_> = table.named("font").collect();
            contiguous(&faces)?;
            if tables
                .insert(language, FontTable { node: table, faces })
                .is_some()
            {
                return Err(invalid_ids());
            }
        }
        let property_list = only(root.walk().filter(|node| node.local() == "charProperties"))?;
        let properties: Vec<_> = property_list.named("charPr").collect();
        contiguous(&properties)?;
        Ok(Self {
            tables,
            property_list,
            properties,
        })
    }
}

fn font_refs(property: &Element) -> impl Iterator<Item = &Element> {
    let mut pending = vec![property];
    std::iter::from_fn(move || {
        while let Some(node) = pending.pop() {
            if node.local() == "fontRef" {
                return Some(node);
            }
            pending.extend(
                node.elements().filter(|node| {
                    matches!(node.local(), "fontRef" | "switch" | "case" | "default")
                }),
            );
        }
        None
    })
}

pub fn font_names(bytes: &[u8], key: impl Fn(&str) -> String) -> Result<Vec<String>, EditError> {
    if hwp_hwpml::has_signature(bytes) {
        return hml::font_names(bytes, key);
    }
    let package = open(bytes)?;
    let data = package.xml(HEADER_PATH).ok_or_else(invalid_xml)?;
    let root = xml::parse(data.body())?;
    let header = Header::read(&root)?;
    let refs: Vec<_> = header
        .properties
        .iter()
        .flat_map(|property| font_refs(property))
        .collect();
    let mut names = Vec::new();
    let mut seen = BTreeSet::new();
    for language in LANGUAGES {
        for reference in &refs {
            let id = reference
                .number(language)
                .or_else(|| reference.number("hangul"))
                .unwrap_or(0);
            let face = header.face(language, id).and_then(|face| face.attr("face"));
            if let Some(face) = face.filter(|face| seen.insert(key(face))) {
                names.push(face.to_owned());
            }
        }
    }
    Ok(names)
}

impl FontTable<'_> {
    fn find(&self, face: &str, key: &impl Fn(&str) -> String) -> Option<i32> {
        let wanted = key(face);
        self.faces
            .iter()
            .find(|font| font.attr("face") == Some(face))
            .or_else(|| {
                self.faces
                    .iter()
                    .find(|font| font.attr("face").is_some_and(|name| key(name) == wanted))
            })?
            .number("id")
    }

    fn resolve(
        &self,
        face: &str,
        key: &impl Fn(&str) -> String,
        edits: &mut Edits<'_>,
    ) -> Result<i32, EditError> {
        if let Some(id) = self.find(face, key) {
            return Ok(id);
        }
        let id = i32::try_from(self.faces.len()).map_err(|_| invalid_ids())?;
        let tag = self.faces.first().unwrap_or(&self.node).qualified("font");
        self.node.set(edits, "fontCnt", &(id + 1).to_string());
        self.node.append(
            edits,
            format!(
                "<{tag} id=\"{id}\" face=\"{}\" type=\"TTF\" isEmbedded=\"0\"/>",
                escape(face)
            ),
        );
        Ok(id)
    }
}

type RefChanges = BTreeMap<usize, BTreeMap<&'static str, i32>>;

fn change_refs(property: &Element, updates: &RefChanges, edits: &mut Edits<'_>) {
    for reference in font_refs(property) {
        if let Some(fonts) = updates.get(&reference.opening.start) {
            for (language, id) in fonts {
                reference.set(edits, language, &id.to_string());
            }
        }
    }
}

fn read_section(data: &[u8]) -> Result<Element, EditError> {
    let root = xml::parse(data)?;
    if root.walk().any(|node| {
        matches!(
            node.local(),
            "insertBegin" | "deleteBegin" | "insertEnd" | "deleteEnd"
        )
    }) {
        return Err(EditError::TrackedChanges);
    }
    Ok(root)
}

fn paragraphs(root: &Element) -> impl Iterator<Item = &Element> {
    root.walk().filter(|element| element.local() == "p")
}

fn remove_layout(paragraph: &Element, edits: &mut Edits<'_>) {
    for layout in paragraph.named("linesegarray") {
        edits.replace(layout.range(), "");
    }
}

pub fn apply(
    bytes: &[u8],
    change: &Change,
    key: impl Fn(&str) -> String,
    check: Check,
) -> Result<Vec<u8>, EditError> {
    let target = match change {
        Change::Selection(selection) => &selection.face,
        Change::Replace { to, .. } => to,
    };
    if target.trim().is_empty()
        || target
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '\u{FFFE}' | '\u{FFFF}'))
    {
        return Err(EditError::InvalidReplacement);
    }
    if hwp_hwpml::has_signature(bytes) {
        return hml::apply(bytes, change, key, check);
    }
    let package = open(bytes)?;
    package.zip.verify().map_err(|_| EditError::Corrupt)?;
    let sections = section_entries(&package);
    if sections.is_empty() {
        return Err(EditError::NotHwpx);
    }
    let header_part = package.xml(HEADER_PATH).ok_or_else(invalid_xml)?;
    let header_data = header_part.body();
    let root = xml::parse(header_data)?;
    let header = Header::read(&root)?;
    let mut header_edits = Edits::new(header_data);

    let mut replacements = BTreeMap::new();
    let mut changed_properties = BTreeSet::new();
    let mut ref_changes = RefChanges::new();
    let mut new_properties = Vec::new();
    if let Change::Replace { from, to } = change {
        changed_properties =
            replace_fonts(&header, from, to, &key, &mut header_edits, &mut ref_changes)?;
    }

    let mut header_doc = Document::default();
    let mut outlines = BTreeSet::new();
    if !changed_properties.is_empty() {
        let parsed = super::dom::parse(header_data).ok_or_else(invalid_xml)?;
        super::header::parse_header(&parsed, &mut header_doc, &mut Vec::new());
    }
    let masters = package
        .entries()
        .iter()
        .filter(|entry| entry.name.starts_with(MASTER_PAGE_PREFIX) && entry.name.ends_with(".xml"));
    let mut found_selection = false;
    for (index, name) in sections
        .into_iter()
        .map(|(i, n)| (Some(i), n))
        .chain(masters.map(|entry| (None, entry.name.clone())))
    {
        let part = package.xml(&name).ok_or_else(invalid_xml)?;
        let root = read_section(part.body())?;
        let mut edits = Edits::new(part.body());
        let mut expected_selection = None;
        match change {
            Change::Selection(selection) if index == Some(selection.origin.section) => {
                let paragraph = paragraphs(&root)
                    .nth(selection.origin.ordinal as usize)
                    .ok_or_else(stale_selection)?;
                let destinations = edit_selection(
                    &header,
                    paragraph,
                    selection,
                    &key,
                    &mut header_edits,
                    &mut edits,
                    &mut new_properties,
                )?;
                expected_selection = Some((selection, destinations));
                found_selection = true;
            }
            Change::Replace { .. } if !changed_properties.is_empty() => {
                let section_outlines: BTreeSet<_> = root
                    .walk()
                    .filter(|node| node.local() == "secPr")
                    .filter_map(|node| node.number("outlineShapeIDRef"))
                    .collect();
                outlines.extend(&section_outlines);
                let relevant_outlines = if index.is_some() {
                    &section_outlines
                } else {
                    &outlines
                };
                invalidate_layout(
                    &root,
                    &header_doc,
                    &changed_properties,
                    relevant_outlines,
                    &mut edits,
                );
            }
            _ => {}
        }
        if !edits.patches.is_empty() {
            let updated = edits.finish();
            if check == Check::Full {
                verify_paragraphs(&root, &xml::parse(&updated)?, expected_selection.as_ref())?;
            }
            replacements.insert(name, part.with_body(&updated).into_bytes());
        }
    }
    if matches!(change, Change::Selection(_)) && !found_selection {
        return Err(stale_selection());
    }
    if !header_edits.patches.is_empty() {
        let new_header = header_edits.finish();
        if check == Check::Full {
            let updated = xml::parse(&new_header)?;
            let updated = Header::read(&updated)?;
            verify_properties(&header, &updated, &ref_changes, &new_properties)?;
        }
        replacements.insert(
            HEADER_PATH.to_owned(),
            header_part.with_body(&new_header).into_bytes(),
        );
    }
    if replacements.is_empty() {
        return Ok(bytes.to_vec());
    }
    let output = package
        .zip
        .rewrite(&replacements)
        .map_err(|error| EditError::Write(format!("{error:?}")))?;
    if check == Check::Full {
        super::parse(&output, &ParseOptions::default()).map_err(|error| {
            EditError::Write(format!("고친 문서를 다시 읽지 못했어요: {error:?}"))
        })?;
    }
    Ok(output)
}

fn replace_fonts(
    header: &Header<'_>,
    from: &str,
    to: &str,
    key: &impl Fn(&str) -> String,
    edits: &mut Edits<'_>,
    changes: &mut RefChanges,
) -> Result<BTreeSet<i32>, EditError> {
    let mut changed = BTreeSet::new();
    let from_key = key(from);
    if from_key == key(to) {
        return Ok(changed);
    }
    let mut targets = BTreeMap::new();
    for (property_id, property) in header.properties.iter().enumerate() {
        for reference in font_refs(property) {
            let old_hangul = reference.number("hangul").unwrap_or(0);
            let mut new_hangul = old_hangul;
            let mut updates = BTreeMap::new();
            for language in LANGUAGES {
                let explicit = reference.number(language);
                let old_id = explicit.unwrap_or(old_hangul);
                let table = header.tables.get(language);
                let replacing = header
                    .face(language, old_id)
                    .and_then(|font| font.attr("face"))
                    .is_some_and(|face| key(face) == from_key);
                let desired = if replacing {
                    let target_language = if table.is_some() { language } else { "hangul" };
                    if let Some(&id) = targets.get(target_language) {
                        id
                    } else {
                        let id = header.tables[target_language].resolve(to, key, edits)?;
                        targets.insert(target_language, id);
                        id
                    }
                } else {
                    old_id
                };
                if language == "hangul" {
                    new_hangul = desired;
                }
                let inherited = if language == "hangul" { 0 } else { new_hangul };
                if explicit.unwrap_or(inherited) != desired {
                    updates.insert(language, desired);
                }
            }
            if !updates.is_empty() {
                changed.insert(property_id as i32);
                changes.insert(reference.opening.start, updates);
            }
        }
    }
    for property in &header.properties {
        change_refs(property, changes, edits);
    }
    Ok(changed)
}

fn invalidate_layout(
    root: &Element,
    header: &Document,
    changed: &BTreeSet<i32>,
    outlines: &BTreeSet<i32>,
    edits: &mut Edits<'_>,
) {
    let changed_headings: BTreeSet<_> = header
        .para_prs
        .iter()
        .filter(|property| match property.heading_type.as_str() {
            "BULLET" => header.bullets.iter().any(|bullet| {
                bullet.id == property.heading_id_ref
                    && bullet.char_pr_id.is_some_and(|id| changed.contains(&id))
            }),
            "NUMBER" | "OUTLINE" => header.numberings.iter().any(|numbering| {
                let applies = numbering.id == property.heading_id_ref
                    || property.heading_type == "OUTLINE" && outlines.contains(&numbering.id);
                applies
                    && numbering.heads.iter().any(|head| {
                        head.level == property.heading_level.saturating_add(1).max(1)
                            && head.char_pr_id.is_some_and(|id| changed.contains(&id))
                    })
            }),
            _ => false,
        })
        .map(|property| property.id)
        .collect();
    for paragraph in paragraphs(root) {
        if changed_headings.contains(&paragraph.number("paraPrIDRef").unwrap_or(0))
            || paragraph
                .named("run")
                .any(|run| changed.contains(&run.number("charPrIDRef").unwrap_or(0)))
        {
            remove_layout(paragraph, edits);
        }
    }
}

fn run_text(child: &Child) -> String {
    match child {
        Child::Text { value, .. } => value.clone(),
        Child::Markup(_) => String::new(),
        Child::Element(node) => match node.local() {
            "tab" | "markpenBegin" | "markpenEnd" => String::new(),
            name => XmlFormat::Hwpx
                .element_char(name)
                .map_or_else(|| node.text(), String::from),
        },
    }
}

fn paragraph_text(paragraph: &Element) -> String {
    paragraph
        .named("run")
        .flat_map(|run| run.named("t"))
        .flat_map(|text| text.children.iter().map(run_text))
        .collect()
}

fn preservation_error() -> EditError {
    EditError::Write("고친 문서의 글과 서식을 확인하지 못했어요".into())
}

fn verify_properties(
    before: &Header<'_>,
    after: &Header<'_>,
    updates: &RefChanges,
    added: &[Signature],
) -> Result<(), EditError> {
    let empty = RefChanges::new();
    let existing = before.properties.len();
    if after.properties.len() != existing + added.len()
        || !before
            .properties
            .iter()
            .zip(&after.properties)
            .all(|(old, new)| old.signature(true, updates) == new.signature(true, &empty))
        || !added
            .iter()
            .zip(&after.properties[existing..])
            .all(|(expected, new)| *expected == new.signature(true, &empty))
    {
        return Err(preservation_error());
    }
    Ok(())
}

fn run_chars(run: &Element) -> impl Iterator<Item = char> + '_ {
    run.named("t")
        .flat_map(|text| &text.children)
        .flat_map(|child| run_text(child).chars().collect::<Vec<_>>())
}

fn styled_chars(paragraph: &Element) -> impl Iterator<Item = (char, i32)> + '_ {
    paragraph.named("run").flat_map(|run| {
        let id = run.number("charPrIDRef").unwrap_or(0);
        run_chars(run).map(move |ch| (ch, id))
    })
}

type ExpectedSelection<'a> = (&'a Selection, BTreeMap<i32, i32>);

fn verify_paragraphs(
    before: &Element,
    after: &Element,
    selected: Option<&ExpectedSelection<'_>>,
) -> Result<(), EditError> {
    let mut before = paragraphs(before);
    let mut after = paragraphs(after);
    let mut ordinal = 0;
    loop {
        let (old, new) = match (before.next(), after.next()) {
            (Some(old), Some(new)) => (old, new),
            (None, None) => return Ok(()),
            _ => return Err(preservation_error()),
        };
        if old.attr("paraPrIDRef") != new.attr("paraPrIDRef")
            || old.attr("styleIDRef") != new.attr("styleIDRef")
        {
            return Err(preservation_error());
        }
        let applicable = selected.filter(|(selection, _)| selection.origin.ordinal == ordinal);
        let expected = styled_chars(old).enumerate().map(|(index, (ch, id))| {
            let mapped = applicable
                .filter(|(selection, _)| selection.chars.contains(&index))
                .and_then(|(_, destinations)| destinations.get(&id))
                .copied()
                .unwrap_or(id);
            (ch, mapped)
        });
        if !expected.eq(styled_chars(new)) {
            return Err(preservation_error());
        }
        ordinal += 1;
    }
}

fn edit_selection(
    header: &Header<'_>,
    paragraph: &Element,
    selection: &Selection,
    key: &impl Fn(&str) -> String,
    header_edits: &mut Edits<'_>,
    section_edits: &mut Edits<'_>,
    new_properties: &mut Vec<Signature>,
) -> Result<BTreeMap<i32, i32>, EditError> {
    let chars = &selection.chars;
    if chars.is_empty()
        || chars.end > selection.expected.chars().count()
        || paragraph_text(paragraph) != selection.expected
    {
        return Err(stale_selection());
    }

    let mut targets = header
        .tables
        .iter()
        .map(|(&language, table)| {
            Ok((language, table.resolve(&selection.face, key, header_edits)?))
        })
        .collect::<Result<BTreeMap<_, _>, EditError>>()?;
    if let Some(id) = targets.get("hangul").copied() {
        for language in LANGUAGES {
            targets.entry(language).or_insert(id);
        }
    }
    if targets.is_empty() {
        return Err(invalid_xml());
    }
    let mut known: BTreeMap<Signature, i32> = BTreeMap::new();
    for (id, property) in header.properties.iter().enumerate() {
        known
            .entry(property.signature(true, &BTreeMap::new()))
            .or_insert(id as i32);
    }
    let mut resolved = BTreeMap::new();
    let mut next_id = header.properties.len();
    let mut added = String::new();
    let mut position = 0;
    for run in paragraph.named("run") {
        let start = position;
        position += run_chars(run).count();
        if start == position || position <= chars.start || start >= chars.end {
            continue;
        }
        let source_id = run.number("charPrIDRef").unwrap_or(0);
        let destination = if let Some(id) = resolved.get(&source_id) {
            *id
        } else {
            let source = header
                .properties
                .get(source_id as usize)
                .ok_or_else(invalid_ids)?;
            let refs: Vec<_> = font_refs(source).collect();
            if refs.is_empty() || source.named("fontRef").next().is_none() {
                return Err(invalid_xml());
            }
            let updates: RefChanges = refs
                .iter()
                .filter_map(|reference| {
                    let fonts: BTreeMap<_, _> = targets
                        .iter()
                        .filter(|(language, id)| reference.number(language) != Some(**id))
                        .map(|(&language, &id)| (language, id))
                        .collect();
                    (!fonts.is_empty()).then_some((reference.opening.start, fonts))
                })
                .collect();
            let id = if updates.is_empty() {
                source_id
            } else {
                let signature = source.signature(true, &updates);
                if let Some(id) = known.get(&signature) {
                    *id
                } else {
                    let id = i32::try_from(next_id).map_err(|_| invalid_ids())?;
                    let mut edits = Edits::new(header_edits.data);
                    change_refs(source, &updates, &mut edits);
                    source.set(&mut edits, "id", &id.to_string());
                    added.push_str(
                        &String::from_utf8(edits.apply(source.range()))
                            .map_err(|_| invalid_xml())?,
                    );
                    new_properties.push(source.signature(true, &updates));
                    known.insert(signature, id);
                    next_id += 1;
                    id
                }
            };
            resolved.insert(source_id, id);
            id
        };
        if destination != source_id {
            split_run(run, chars, start, destination, section_edits, HWPX_RUN)?;
        }
    }

    if section_edits.patches.is_empty() {
        header_edits.patches.clear();
    } else {
        remove_layout(paragraph, section_edits);
        if !added.is_empty() {
            header.property_list.append(header_edits, added);
            header
                .property_list
                .set(header_edits, "itemCnt", &next_id.to_string());
        }
    }
    Ok(resolved)
}

#[derive(Clone, Copy)]
struct RunSyntax {
    style: &'static str,
    text: &'static str,
    child_text: fn(&Child) -> String,
}

const HWPX_RUN: RunSyntax = RunSyntax {
    style: "charPrIDRef",
    text: "t",
    child_text: run_text,
};

fn split_run(
    run: &Element,
    selection: &Range<usize>,
    mut position: usize,
    destination: i32,
    edits: &mut Edits<'_>,
    syntax: RunSyntax,
) -> Result<(), EditError> {
    let mut parts: [String; 3] = Default::default();
    for child in &run.children {
        if let Child::Element(text) = child {
            if text.local() == syntax.text && !text.closing.is_empty() {
                split_text(
                    text,
                    selection,
                    &mut position,
                    edits.data,
                    &mut parts,
                    syntax.child_text,
                )?;
                continue;
            }
        }
        parts[marker_part(position, selection)].push_str(raw(edits.data, child.range())?);
    }
    if parts[0].is_empty() && parts[2].is_empty() {
        run.set(edits, syntax.style, &destination.to_string());
        return Ok(());
    }
    let mut opening = Edits::new(edits.data);
    run.set(&mut opening, syntax.style, &destination.to_string());
    let updated_opening =
        String::from_utf8(opening.apply(run.opening.clone())).map_err(|_| invalid_xml())?;
    let unchanged_opening = raw(edits.data, run.opening.clone())?;
    let closing = raw(edits.data, run.closing.clone())?;
    let mut result = String::new();
    for (index, part) in parts.iter().enumerate() {
        if !part.is_empty() {
            let tag = if index == 1 {
                &updated_opening
            } else {
                unchanged_opening
            };
            result.push_str(tag);
            result.push_str(part);
            result.push_str(closing);
        }
    }
    edits.replace(run.range(), result);
    Ok(())
}

fn marker_part(position: usize, selection: &Range<usize>) -> usize {
    if position <= selection.start {
        0
    } else if position >= selection.end {
        2
    } else {
        1
    }
}

fn raw(data: &[u8], range: Range<usize>) -> Result<&str, EditError> {
    std::str::from_utf8(&data[range]).map_err(|_| invalid_xml())
}

fn split_text(
    text: &Element,
    selection: &Range<usize>,
    position: &mut usize,
    data: &[u8],
    output: &mut [String; 3],
    child_text: fn(&Child) -> String,
) -> Result<(), EditError> {
    let mut parts: [String; 3] = Default::default();
    let chars_before = *position;
    for child in &text.children {
        let value = child_text(child);
        let len = value.chars().count();
        let start = *position;
        let end = start + len;
        *position = end;
        if len == 0 {
            parts[marker_part(start, selection)].push_str(raw(data, child.range())?);
            continue;
        }
        let counts = [
            selection.start.clamp(start, end) - start,
            selection.end.clamp(start, end) - selection.start.clamp(start, end),
            end - selection.end.clamp(start, end),
        ];
        if let Some(index) = counts.iter().position(|count| *count == len) {
            parts[index].push_str(raw(data, child.range())?);
            continue;
        }
        if !matches!(
            child,
            Child::Text {
                splittable: true,
                ..
            }
        ) {
            return Err(EditError::SpansRuns);
        }
        let mut remaining = value.chars();
        for (part, count) in parts.iter_mut().zip(counts) {
            let piece: String = remaining.by_ref().take(count).collect();
            part.push_str(&escape(&piece));
        }
    }
    if parts.iter().all(String::is_empty) {
        output[marker_part(chars_before, selection)].push_str(raw(data, text.range())?);
    } else {
        let opening = raw(data, text.opening.clone())?;
        let closing = raw(data, text.closing.clone())?;
        for (out, part) in output.iter_mut().zip(parts) {
            if !part.is_empty() {
                out.push_str(opening);
                out.push_str(&part);
                out.push_str(closing);
            }
        }
    }
    Ok(())
}

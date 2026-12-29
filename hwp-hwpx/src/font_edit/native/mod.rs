mod objects;
mod styles;

pub use objects::{Alignment as CellAlignment, Object, ObjectChange, ObjectId, ObjectKind};
pub use styles::{Alignment, CharacterStyle, ParagraphStyle, TextSelection};

use super::{invalid_xml, open, read_section, xml, EditError, Edits};
use crate as hwpx;
use crate::edit::{scan_section, PreviewChange, TextIndex, XmlFormat};
use crate::xml_part::XmlPart;
use crate::{dom, section_entries, Package, HEADER_PATH};
use hwp_hwpml::{self as hwpml, NoteCounters};
use hwp_model::{Document, ParseOptions, Section};
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

#[derive(Clone)]
pub struct Revision {
    source: Arc<Source>,
    parts: BTreeMap<Part, Arc<XmlPart>>,
}

struct Source {
    original: Arc<Vec<u8>>,
    kind: Kind,
    sections: Vec<u32>,
}
enum Kind {
    Hwpx,
    Hml {
        decoded: XmlPart,
        ranges: BTreeMap<Part, Range<usize>>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Header,
    Section(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dialect {
    Hwpx,
    Hml,
}

impl Dialect {
    fn choose<T>(self, hwpx: T, hml: T) -> T {
        match self {
            Self::Hwpx => hwpx,
            Self::Hml => hml,
        }
    }
}

pub struct Updated {
    pub section_position: usize,
    pub section_index: u32,
    pub section: Section,
    pub styles: Option<Document>,
}

impl Updated {
    pub fn apply(self, model: &mut Document) {
        self.splice(model);
        hwp_model::num::resolve_heads(model);
    }

    fn splice(self, model: &mut Document) {
        model.sections[self.section_position] = self.section;
        if let Some(styles) = self.styles {
            model.char_prs = styles.char_prs;
            model.para_prs = styles.para_prs;
        }
    }
}

impl Revision {
    pub fn open(original: Arc<Vec<u8>>) -> Result<Self, EditError> {
        let (kind, sections) = if hwpx::zip::has_signature(&original) {
            let package = open(&original)?;
            package.zip.verify().map_err(|_| EditError::Corrupt)?;
            let sections: Vec<_> = section_entries(&package)
                .into_iter()
                .map(|(index, _)| index)
                .collect();
            (Kind::Hwpx, sections)
        } else if hwpml::has_signature(&original) {
            let decoded = XmlPart::new(
                hwpml::decode(&original)
                    .map_err(|_| invalid_xml())?
                    .into_owned(),
            );
            let root = hwpml::read_root(decoded.body()).map_err(|_| invalid_xml())?;
            let body = root.first("BODY").ok_or_else(invalid_xml)?;
            let mut ranges = BTreeMap::new();
            if let Some(head) = root.first("HEAD") {
                ranges.insert(Part::Header, head.source_range.clone());
            }
            let mut sections = Vec::new();
            for (index, section) in body.all("SECTION").enumerate() {
                let index = index as u32;
                sections.push(index);
                ranges.insert(Part::Section(index), section.source_range.clone());
            }
            (Kind::Hml { decoded, ranges }, sections)
        } else {
            return Err(EditError::NotHwpx);
        };
        if sections.is_empty() {
            return Err(invalid_xml());
        }
        Ok(Self {
            source: Arc::new(Source {
                original,
                kind,
                sections,
            }),
            parts: BTreeMap::new(),
        })
    }

    pub fn sources(&self) -> &[u8] {
        &self.source.original
    }

    fn dialect(&self) -> Dialect {
        match self.source.kind {
            Kind::Hwpx => Dialect::Hwpx,
            Kind::Hml { .. } => Dialect::Hml,
        }
    }

    fn package(&self) -> Result<Package<'_>, EditError> {
        open(&self.source.original)
    }

    fn part(&self, part: Part) -> Result<XmlPart, EditError> {
        if let Some(data) = self.parts.get(&part) {
            return Ok((**data).clone());
        }
        match &self.source.kind {
            Kind::Hwpx => self
                .package()?
                .xml(&entry_name(part))
                .ok_or_else(invalid_xml),
            Kind::Hml { decoded, ranges } => {
                let range = ranges.get(&part).ok_or_else(invalid_xml)?;
                Ok(XmlPart::new(decoded.body()[range.clone()].to_vec()))
            }
        }
    }

    fn section_root(&self, data: &[u8]) -> Result<xml::Element, EditError> {
        match self.dialect() {
            Dialect::Hwpx => read_section(data),
            Dialect::Hml => xml::parse(data),
        }
    }

    fn scan(&self, index: u32) -> Result<crate::edit::SectionScan, EditError> {
        let format = self.dialect().choose(XmlFormat::Hwpx, XmlFormat::Hml);
        let part = Part::Section(index);
        scan_section(format, index, entry_name(part), self.part(part)?)
    }

    pub fn text_index(&self) -> Result<TextIndex, EditError> {
        let scans = self
            .source
            .sections
            .iter()
            .map(|&index| self.scan(index))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(TextIndex::from_scans(scans))
    }

    pub fn update_text_index(&self, section: u32, index: &mut TextIndex) -> Result<(), EditError> {
        index.update_scan(self.scan(section)?)
    }

    pub fn apply_text(
        &self,
        edit: PreviewChange<'_>,
        document: &Document,
    ) -> Result<(Self, Updated), EditError> {
        let index = edit.origin.section;
        let patched = edit.patched(&self.part(Part::Section(index))?)?;
        self.with_edit(index, patched, None, document)
    }

    pub fn model(&self) -> Result<Document, EditError> {
        let parser = match self.source.kind {
            Kind::Hwpx => hwpx::parse,
            Kind::Hml { .. } => hwpml::parse,
        };
        let mut model = hwp_model::on_parser_stack(|| {
            parser(&self.source.original, &ParseOptions::default()).map(|parsed| parsed.document)
        })
        .flatten()
        .map_err(|error| EditError::Write(error.to_string()))?;
        let mut header = self.parts.get(&Part::Header).map(|data| (**data).clone());
        for (&part, data) in &self.parts {
            if let Part::Section(index) = part {
                let (_, updated) =
                    self.with_edit(index, (**data).clone(), header.take(), &model)?;
                updated.splice(&mut model);
            }
        }
        hwp_model::num::resolve_heads(&mut model);
        Ok(model)
    }

    pub fn save(&self) -> Result<Vec<u8>, EditError> {
        if self.parts.is_empty() {
            return Ok((**self.source.original).to_vec());
        }
        match &self.source.kind {
            Kind::Hwpx => {
                let replacements = self
                    .parts
                    .iter()
                    .map(|(&part, data)| (entry_name(part), (**data).clone().into_bytes()))
                    .collect();
                self.package()?
                    .zip
                    .rewrite(&replacements)
                    .map_err(|error| EditError::Write(format!("{error:?}")))
            }
            Kind::Hml { decoded, ranges } => {
                let mut edits = Edits::new(decoded.body());
                for (part, data) in &self.parts {
                    let range = ranges.get(part).ok_or_else(invalid_xml)?;
                    let text = std::str::from_utf8(data.body()).map_err(|_| invalid_xml())?;
                    edits.replace(range.clone(), text);
                }
                let revised = decoded.with_body(&edits.finish()).into_bytes();
                hwpml::encode_like(&revised, &self.source.original).map_err(|_| invalid_xml())
            }
        }
    }

    fn with_edit(
        &self,
        index: u32,
        data: XmlPart,
        header: Option<XmlPart>,
        model: &Document,
    ) -> Result<(Self, Updated), EditError> {
        let section_position = model
            .sections
            .iter()
            .position(|section| {
                section
                    .paragraphs
                    .iter()
                    .any(|p| p.origin.is_some_and(|o| o.section == index))
            })
            .ok_or(EditError::NotFound)?;
        let mut warnings = Vec::new();
        let depth = ParseOptions::default().max_depth;
        let section = match self.dialect() {
            Dialect::Hwpx => {
                let mut state = hwpx::section::DocumentState::read(
                    &self.package()?,
                    usize::from(depth),
                    &mut warnings,
                );
                hwpx::section::read_section(
                    data.body(),
                    Some(index),
                    usize::from(depth),
                    &mut state,
                    &mut warnings,
                )
                .map(|(section, _)| section)
                .ok_or_else(invalid_xml)?
            }
            Dialect::Hml => {
                let root = dom::parse_hml(data.body())
                    .filter(|root| !root.depth_limited)
                    .ok_or_else(invalid_xml)?;
                let notes = NoteCounters::after(&model.sections[..section_position]);
                hwpml::parse_section(&root, index, notes, depth, &mut warnings)
            }
        };
        let mut sanitized = Document {
            sections: vec![section],
            ..Document::default()
        };
        sanitized.sanitize_non_finite();
        let section = sanitized.sections.pop().expect("one section");
        let styles = header
            .as_ref()
            .map(|data| match self.dialect() {
                Dialect::Hwpx => {
                    let root = dom::parse(data.body())
                        .filter(|root| !root.depth_limited)
                        .ok_or_else(invalid_xml)?;
                    let mut doc = Document::default();
                    hwpx::header::parse_header(&root, &mut doc, &mut warnings);
                    Ok(doc)
                }
                Dialect::Hml => {
                    let root = dom::parse_hml(data.body())
                        .filter(|root| !root.depth_limited)
                        .ok_or_else(invalid_xml)?;
                    Ok(hwpml::read_style_header(root))
                }
            })
            .transpose()?;

        let mut next = self.clone();
        next.parts.insert(Part::Section(index), Arc::new(data));
        if let Some(header) = header {
            next.parts.insert(Part::Header, Arc::new(header));
        }
        Ok((
            next,
            Updated {
                section_position,
                section_index: index,
                section,
                styles,
            },
        ))
    }
}

fn entry_name(part: Part) -> String {
    match part {
        Part::Header => HEADER_PATH.to_owned(),
        Part::Section(index) => format!("Contents/section{index}.xml"),
    }
}

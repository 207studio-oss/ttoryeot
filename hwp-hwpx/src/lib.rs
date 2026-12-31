#![forbid(unsafe_code)]

mod columns;
mod crypt;
pub use crypt::{protection, Protection};
pub use hwp_hwpml::dom;
pub mod edit;
pub mod font_edit;
pub mod header;
mod markpen;
mod page_border_fill;
#[cfg(test)]
mod regression_tests;
pub mod section;
mod text_copy;
pub use text_copy::{text_copy, TextCopyError};
mod shape;
mod xml_part;
pub mod zip;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use hwp_model::info::{non_empty, DocumentInfo, Metadata};
use hwp_model::model::{Blob, BlobKind, Document};
use hwp_model::report::{Fatal, Warning, WarningKind};
use hwp_model::{ParseOptions, Parsed};
use xml_part::XmlPart;

const HEADER_PATH: &str = "Contents/header.xml";
const CONTENT_PATH: &str = "Contents/content.hpf";
const SECTION_PREFIX: &str = "Contents/section";
const MASTER_PAGE_PREFIX: &str = "Contents/masterpage";
const BIN_DATA_PREFIX: &str = "BinData/";
const VERSION_PATH: &str = "version.xml";
const MAX_XML_PART_SIZE: u64 = 128 * 1024 * 1024;

pub fn parse(bytes: &[u8], options: &ParseOptions) -> Result<Parsed, Fatal> {
    let zip = zip::MiniZip::new(bytes).ok_or(Fatal::NotHwp)?;
    let mut warnings = Vec::new();
    let opened = crypt::unlock(&zip, options.password.as_deref(), &mut warnings)?;
    let encrypted = !opened.is_empty();
    let zip = Package::transient(zip, opened);
    let mut document = Document {
        wchar_positions: true,
        ..Document::default()
    };
    let mut declared_sections = None;
    match zip.part(HEADER_PATH).map(|data| dom::parse(&data)) {
        Some(Some(root)) => {
            if root.depth_limited {
                warnings.push(Warning::new(
                    WarningKind::NestingTooDeep,
                    None,
                    "header XML depth limit reached; nested content omitted",
                ));
            }
            header::parse_header(&root, &mut document, &mut warnings);
            declared_sections = root.int("secCnt");
        }
        Some(None) => warnings.push(Warning::new(
            WarningKind::DocInfoUnreadable,
            None,
            "Contents/header.xml is not valid XML",
        )),
        None => warnings.push(Warning::new(
            WarningKind::DocInfoUnreadable,
            None,
            "Contents/header.xml is missing or unreadable",
        )),
    }

    let sections = section_entries(&zip);
    if sections.is_empty() {
        return Err(Fatal::NoReadableSection);
    }
    warn_section_gaps(&sections, &mut warnings);
    check_section_count(declared_sections, sections.len(), &mut warnings);
    let content = read_content(&zip);
    check_manifest(&content.items, &sections, &mut warnings);
    load_bin_data(&zip, &content.items, &mut document, &mut warnings);

    let max_depth = usize::from(options.max_depth);
    let mut state = section::DocumentState::read(&zip, max_depth, &mut warnings);
    let mut parsed_sections = Vec::new();
    for (index, name) in &sections {
        let section = Some(*index);
        let Some(data) = zip.part(name) else {
            warnings.push(Warning::new(
                WarningKind::SectionUnreadable,
                section,
                format!("{name} is unreadable"),
            ));
            continue;
        };
        let Some((parsed, track_changes)) =
            section::read_section(&data, section, max_depth, &mut state, &mut warnings)
        else {
            warnings.push(Warning::new(
                WarningKind::InvalidXml,
                section,
                format!("{name} is not valid XML"),
            ));
            continue;
        };
        document.track_changes |= track_changes;
        parsed_sections.push(parsed);
    }
    if parsed_sections.is_empty() {
        return Err(Fatal::NoReadableSection);
    }
    document.sections = parsed_sections;
    warnings.extend(state.budget_warning());
    let info = DocumentInfo {
        version: read_version(&zip),
        encrypted,
        distribution: false,
        metadata: content.metadata,
    };
    warnings.extend(zip.zip.mismatched().into_iter().map(|name| {
        Warning::new(
            WarningKind::StreamChecksumMismatch,
            None,
            format!("{name} does not match its CRC-32"),
        )
    }));
    Ok(Parsed {
        document,
        warnings,
        info,
    })
}

fn read_version(zip: &Package<'_>) -> Option<String> {
    let data = zip.part(VERSION_PATH)?;
    let root = dom::parse(&data)?;
    let part = |name: &str| root.attr(name).unwrap_or("0").to_string();
    root.attr("major")?;
    Some(
        ["major", "minor", "micro", "buildNumber"]
            .map(part)
            .join("."),
    )
}

fn read_metadata(root: &dom::Node) -> Metadata {
    let mut metadata = Metadata {
        title: root
            .find("title")
            .and_then(|node| non_empty(&node.all_text())),
        ..Metadata::default()
    };
    let mut nodes = Vec::new();
    root.find_all("meta", &mut nodes);
    for node in nodes {
        let slot = match node.attr("name") {
            Some("subject") => &mut metadata.subject,
            Some("creator") => &mut metadata.author,
            Some("keyword") => &mut metadata.keywords,
            Some("description") => &mut metadata.comments,
            Some("lastsaveby") => &mut metadata.last_author,
            Some("CreatedDate") => &mut metadata.created,
            Some("ModifiedDate") => &mut metadata.modified,
            _ => continue,
        };
        *slot = non_empty(&node.all_text());
    }
    metadata
}

struct Package<'a> {
    zip: zip::MiniZip<'a>,
    parts: RefCell<BTreeMap<String, Option<Arc<Vec<u8>>>>>,
    transient: bool,
}

impl<'a> Package<'a> {
    fn new(zip: zip::MiniZip<'a>, opened: BTreeMap<String, Option<Vec<u8>>>) -> Self {
        let parts = opened
            .into_iter()
            .map(|(name, data)| (name, data.map(Arc::new)))
            .collect();
        Self {
            zip,
            parts: RefCell::new(parts),
            transient: false,
        }
    }

    fn transient(zip: zip::MiniZip<'a>, opened: BTreeMap<String, Option<Vec<u8>>>) -> Self {
        Self {
            transient: true,
            ..Self::new(zip, opened)
        }
    }

    fn limit(name: &str) -> u64 {
        if [HEADER_PATH, CONTENT_PATH, VERSION_PATH].contains(&name)
            || name.starts_with(MASTER_PAGE_PREFIX)
        {
            MAX_XML_PART_SIZE
        } else {
            u64::MAX
        }
    }

    fn part(&self, name: &str) -> Option<Arc<Vec<u8>>> {
        if !self.transient {
            return self.read(name);
        }
        let limit = Self::limit(name);
        let opened = self.parts.borrow_mut().remove(name);
        opened
            .unwrap_or_else(|| self.zip.read_within(name, limit).map(Arc::new))
            .filter(|data| data.len() as u64 <= limit)
    }

    fn read(&self, name: &str) -> Option<Arc<Vec<u8>>> {
        let limit = Self::limit(name);
        self.parts
            .borrow_mut()
            .entry(name.to_string())
            .or_insert_with(|| self.zip.read_within(name, limit).map(Arc::new))
            .clone()
            .filter(|data| data.len() as u64 <= limit)
    }

    fn xml(&self, name: &str) -> Option<XmlPart> {
        self.read(name)
            .map(|data| XmlPart::new(Arc::unwrap_or_clone(data)))
    }

    fn entries(&self) -> &[zip::Entry] {
        self.zip.entries()
    }
}

fn section_entries(zip: &Package<'_>) -> Vec<(u32, String)> {
    let mut sections: Vec<(u32, String)> = zip
        .entries()
        .iter()
        .filter_map(|entry| {
            let suffix = entry.name.strip_prefix(SECTION_PREFIX)?;
            let suffix = suffix.strip_suffix(".xml")?;
            if suffix.is_empty() || !suffix.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            let index = suffix.parse::<u32>().ok()?;
            if entry.name != format!("{SECTION_PREFIX}{index}.xml") {
                return None;
            }
            Some((index, entry.name.clone()))
        })
        .collect();
    sections.sort_by_key(|(index, _)| *index);
    sections
}

fn warn_section_gaps(sections: &[(u32, String)], warnings: &mut Vec<Warning>) {
    let mut next = 0u32;
    for (index, _) in sections {
        if *index > next {
            let last = index.saturating_sub(1);
            let missing = u64::from(*index) - u64::from(next);
            warnings.push(Warning::new(
                WarningKind::SectionMissing,
                Some(next),
                format!("Contents/section{next}.xml..section{last}.xml missing ({missing})"),
            ));
        }
        next = index.saturating_add(1);
    }
}

fn check_section_count(declared: Option<i64>, actual: usize, warnings: &mut Vec<Warning>) {
    let Some(declared) = declared else {
        return;
    };
    if usize::try_from(declared) != Ok(actual) {
        warnings.push(Warning::new(
            WarningKind::CountMismatch,
            None,
            format!("header.xml declares {declared} section(s), found {actual}"),
        ));
    }
}

struct ManifestItem {
    id: String,
    href: String,
    media_type: Option<String>,
}

#[derive(Default)]
struct Content {
    items: Vec<ManifestItem>,
    metadata: Metadata,
}

fn read_content(zip: &Package<'_>) -> Content {
    let Some(root) = zip.part(CONTENT_PATH).and_then(|data| dom::parse(&data)) else {
        return Content::default();
    };
    let mut nodes = Vec::new();
    root.find_all("item", &mut nodes);
    let items = nodes
        .into_iter()
        .filter_map(|node| {
            Some(ManifestItem {
                id: node.attr("id")?.to_string(),
                href: node.attr("href")?.to_string(),
                media_type: node.attr("media-type").map(str::to_string),
            })
        })
        .collect();
    Content {
        items,
        metadata: read_metadata(&root),
    }
}

fn check_manifest(items: &[ManifestItem], sections: &[(u32, String)], warnings: &mut Vec<Warning>) {
    let declared: Vec<String> = items
        .iter()
        .filter_map(|item| {
            let href = &item.href;
            if href.starts_with(SECTION_PREFIX) && href.ends_with(".xml") {
                Some(href.clone())
            } else if href.starts_with("section") && href.ends_with(".xml") {
                Some(format!("Contents/{href}"))
            } else {
                None
            }
        })
        .collect();
    if declared.is_empty() {
        return;
    }
    let mut declared = declared;
    declared.sort();
    let mut found: Vec<String> = sections.iter().map(|(_, name)| name.clone()).collect();
    found.sort();
    if declared != found {
        warnings.push(Warning::new(
            WarningKind::CountMismatch,
            None,
            format!(
                "content.hpf declares {} section(s), found {}",
                declared.len(),
                found.len()
            ),
        ));
    }
}

fn load_bin_data(
    zip: &Package<'_>,
    items: &[ManifestItem],
    document: &mut Document,
    warnings: &mut Vec<Warning>,
) {
    let mut pictures = BTreeMap::new();
    let linked_refs: BTreeSet<String> = document
        .font_faces
        .values()
        .flatten()
        .filter_map(|face| face.binary_ref.clone())
        .collect();
    let font_refs: BTreeSet<String> = document
        .font_faces
        .values()
        .flatten()
        .filter(|face| face.embedded)
        .filter_map(|face| face.binary_ref.clone())
        .collect();
    let mut loaded = BTreeSet::new();
    let mut loaded_hrefs = BTreeSet::new();
    for item in items {
        if !item.href.starts_with(BIN_DATA_PREFIX) {
            continue;
        }
        let Some(data) = zip.read(&item.href) else {
            warnings.push(Warning::new(
                WarningKind::MissingBinData,
                None,
                format!("{} is missing", item.href),
            ));
            continue;
        };
        if loaded.insert(item.id.clone()) {
            let is_font = if linked_refs.contains(&item.id) {
                font_refs.contains(&item.id)
            } else {
                item.media_type
                    .as_deref()
                    .is_some_and(|media_type| media_type.to_ascii_lowercase().contains("font"))
                    || hwp_model::model::is_font_file(&item.href)
            };
            let (kind, data) = if is_font {
                (BlobKind::Font, data)
            } else {
                (
                    BlobKind::Picture,
                    shared_picture(&mut pictures, data, &item.href, &item.id, warnings),
                )
            };
            document.bins.push(Blob {
                id: item.id.clone(),
                kind,
                data,
            });
            loaded_hrefs.insert(item.href.clone());
        }
    }
    for entry in zip.entries() {
        if !entry.name.starts_with(BIN_DATA_PREFIX) || loaded_hrefs.contains(&entry.name) {
            continue;
        }
        let Some(base) = entry.name.rsplit('/').next() else {
            continue;
        };
        let stem = base.rsplit_once('.').map_or(base, |(stem, _)| stem);
        if stem.is_empty() || loaded.contains(stem) {
            continue;
        }
        let Some(data) = zip.read(&entry.name) else {
            continue;
        };
        loaded.insert(stem.to_string());
        let is_font = font_refs.contains(stem)
            || (linked_refs.is_empty() && hwp_model::model::is_font_file(&entry.name));
        let (kind, data) = if is_font {
            (BlobKind::Font, data)
        } else {
            (
                BlobKind::Picture,
                shared_picture(&mut pictures, data, &entry.name, stem, warnings),
            )
        };
        document.bins.push(Blob {
            id: stem.to_string(),
            kind,
            data,
        });
    }
}

fn shared_picture(
    pictures: &mut BTreeMap<String, Arc<Vec<u8>>>,
    data: Arc<Vec<u8>>,
    href: &str,
    id: &str,
    warnings: &mut Vec<Warning>,
) -> Arc<Vec<u8>> {
    pictures
        .entry(href.to_string())
        .or_insert_with(|| {
            if !is_metafile(href, &data) {
                return data;
            }
            let picture = hwp_model::wmf::picture_data((*data).clone(), href, id, warnings);
            if picture == *data {
                data
            } else {
                Arc::new(picture)
            }
        })
        .clone()
}

fn is_metafile(href: &str, data: &[u8]) -> bool {
    let named = href.rsplit_once('.').is_some_and(|(_, extension)| {
        extension.eq_ignore_ascii_case("wmf") || extension.eq_ignore_ascii_case("emf")
    });
    named
        || data.starts_with(&[0xd7, 0xcd, 0xc6, 0x9a])
        || data.starts_with(&[0x01, 0x00, 0x09, 0x00])
        || data.starts_with(&[0x02, 0x00, 0x09, 0x00])
        || (data.starts_with(&[0x01, 0x00, 0x00, 0x00]) && data.get(40..44) == Some(b" EMF"))
}

pub(crate) fn narrow(value: i64) -> i32 {
    value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

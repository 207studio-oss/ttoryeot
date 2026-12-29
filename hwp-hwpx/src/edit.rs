use std::collections::BTreeMap;
use std::fmt;

use quick_xml::events::Event;
use quick_xml::name::QName;
use quick_xml::Reader;

use super::dom;
use super::xml_part::XmlPart;
use super::zip::MiniZip;
use super::{crypt, section_entries, Package};
use hwp_hwpml::NoteCounters;
use hwp_model::report::Fatal;
use hwp_model::{ParseOptions, FIXED_SPACE, NO_BREAK_SPACE};

const MAX_DEPTH: usize = 1024;
const CONTEXT_CHARS: usize = 12;
const PARAGRAPH_CHARS: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    NotHwpx,
    InvalidHml,
    Encrypted,
    Corrupt,
    TrackedChanges,
    EmptySearch,
    InvalidReplacement,
    NotEmpty,
    NotFound,
    SpansRuns,
    AlsoSpansRuns,
    Ambiguous { count: usize },
    OccurrenceOutOfRange { occurrence: usize, count: usize },
    Write(String),
}

impl fmt::Display for EditError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditError::NotHwpx => write!(
                formatter,
                "HWPX 문서가 아니거나 읽을 수 있는 구역이 없습니다"
            ),
            EditError::InvalidHml => write!(formatter, "고칠 수 있는 한글 XML 문서가 아닙니다"),
            EditError::Encrypted => write!(formatter, "암호 문서는 글을 바꿀 수 없습니다"),
            EditError::Corrupt => write!(formatter, "손상된 문서는 글을 바꿀 수 없습니다"),
            EditError::TrackedChanges => {
                write!(
                    formatter,
                    "변경 추적 표시가 있는 문서는 글을 바꿀 수 없습니다"
                )
            }
            EditError::EmptySearch => write!(formatter, "찾을 글이 비어 있습니다"),
            EditError::NotEmpty => write!(formatter, "이 문단에는 이미 글이 있습니다"),
            EditError::InvalidReplacement => {
                write!(formatter, "바꿀 글에 탭 같은 제어 문자가 있습니다")
            }
            EditError::NotFound => write!(formatter, "찾을 글이 문서에 없습니다"),
            EditError::SpansRuns => write!(
                formatter,
                "찾을 글이 서식이 다른 조각이나 탭·줄 바꿈에 걸쳐 있습니다. 한 조각 안의 더 짧은 글로 찾아 주세요"
            ),
            EditError::AlsoSpansRuns => write!(
                formatter,
                "같은 글이 서식이 나뉜 곳에도 더 있어 하나만 바꾸면 나머지를 놓칩니다. 앞뒤를 붙인 더 긴 글로 좁히거나 occurrence를 정해 주세요"
            ),
            EditError::Ambiguous { count } => write!(
                formatter,
                "같은 글이 {count}군데 있습니다. 몇 번째인지 정해 주세요 (occurrence 1~{count})"
            ),
            EditError::OccurrenceOutOfRange { occurrence, count } => write!(
                formatter,
                "{occurrence}번째 글은 없습니다. 같은 글은 {count}군데입니다"
            ),
            EditError::Write(detail) => {
                write!(formatter, "고친 문서를 만들지 못했습니다: {detail}")
            }
        }
    }
}

impl std::error::Error for EditError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextMatch {
    pub section: u32,
    pub occurrence: usize,
    pub before: String,
    pub after: String,
    pub paragraph: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub total: usize,
    pub matches: Vec<TextMatch>,
}

struct Segment {
    start: usize,
    end: usize,
    text: String,
    cdata: bool,
}

struct Unit {
    segments: Vec<Segment>,
    text: String,
    paragraph: usize,
    prefix: String,
}

#[derive(Clone, Copy)]
enum RunSlot {
    Empty { start: usize, end: usize },
    Open { close: usize },
}

#[derive(Default)]
struct Paragraph {
    text: String,
    units: Vec<usize>,
    layout: Option<(usize, usize)>,
    run: Option<RunSlot>,
    close: Option<usize>,
    range: std::ops::Range<usize>,
    prefix: String,
}

#[derive(Clone, Copy)]
pub(crate) enum XmlFormat {
    Hwpx,
    Hml,
}

impl XmlFormat {
    fn paragraph(self) -> &'static str {
        match self {
            Self::Hwpx => "p",
            Self::Hml => "P",
        }
    }

    fn run(self) -> &'static str {
        match self {
            Self::Hwpx => "run",
            Self::Hml => "TEXT",
        }
    }

    fn text(self) -> &'static str {
        match self {
            Self::Hwpx => "t",
            Self::Hml => "CHAR",
        }
    }

    fn text_elements(self) -> [(&'static str, char); 4] {
        match self {
            Self::Hwpx => [
                ("lineBreak", '\n'),
                ("nbSpace", NO_BREAK_SPACE),
                ("fwSpace", FIXED_SPACE),
                ("hyphen", '-'),
            ],
            Self::Hml => [
                ("LINEBREAK", '\n'),
                ("NBSPACE", NO_BREAK_SPACE),
                ("FWSPACE", FIXED_SPACE),
                ("HYPEN", '\u{00ad}'),
            ],
        }
    }

    pub(crate) fn element_char(self, name: &str) -> Option<char> {
        self.text_elements()
            .into_iter()
            .find_map(|(element, ch)| (element == name).then_some(ch))
    }

    fn char_element(self, ch: char) -> Option<&'static str> {
        self.text_elements()
            .into_iter()
            .find_map(|(element, mapped)| (mapped == ch && ch != '-').then_some(element))
    }

    fn default_run_attribute(self) -> &'static str {
        match self {
            Self::Hwpx => "charPrIDRef",
            Self::Hml => "CharShape",
        }
    }

    fn malformed(self) -> EditError {
        match self {
            Self::Hwpx => EditError::NotHwpx,
            Self::Hml => EditError::InvalidHml,
        }
    }
}

pub(crate) struct SectionScan {
    format: XmlFormat,
    source_start: usize,
    index: u32,
    name: String,
    data: XmlPart,
    units: Vec<Unit>,
    paragraphs: Vec<Paragraph>,
    tracked: bool,
}

struct Hit {
    scan: usize,
    unit: usize,
    offset: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Frame {
    Paragraph,
    Run,
    Text,
    Layout(usize),
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    Full,
    Skip,
}

pub struct Editor<'a> {
    storage: Storage<'a>,
    index: TextIndex,
}

enum Storage<'a> {
    Hwpx(MiniZip<'a>),
    Hml { original: &'a [u8], xml: XmlPart },
}

pub struct TextIndex {
    scans: Vec<SectionScan>,
}

impl<'a> Editor<'a> {
    pub fn open_native(bytes: &'a [u8]) -> Result<Self, EditError> {
        if hwp_hwpml::has_signature(bytes) {
            let xml = XmlPart::new(
                hwp_hwpml::decode(bytes)
                    .map_err(|_| EditError::InvalidHml)?
                    .into_owned(),
            );
            let index = TextIndex::read_hml(xml.body())?;
            return Ok(Self {
                storage: Storage::Hml {
                    original: bytes,
                    xml,
                },
                index,
            });
        }
        Self::open(bytes)
    }

    pub fn open(bytes: &'a [u8]) -> Result<Self, EditError> {
        let (zip, scans) = open(bytes)?;
        Ok(Self {
            storage: Storage::Hwpx(zip),
            index: TextIndex { scans },
        })
    }

    pub fn has_tracked_changes(&self) -> bool {
        self.index.has_tracked_changes()
    }

    pub fn replace(
        &self,
        needle: &str,
        replacement: &str,
        occurrence: Option<usize>,
        check: Check,
    ) -> Result<Vec<u8>, EditError> {
        let (scan, hit) = self.index.replacement(needle, replacement, occurrence)?;
        let patched = apply_patches(
            scan.data.body(),
            section_patches(scan, &hit, needle, replacement),
        );
        self.finish(scan, patched, check)
    }

    pub fn replace_at(
        &self,
        origin: hwp_model::ParagraphOrigin,
        old: &str,
        range: std::ops::Range<usize>,
        replacement: &str,
        check: Check,
    ) -> Result<Option<Vec<u8>>, EditError> {
        let Some((scan, hit)) = self.index.hit_at(origin, old, range.clone(), replacement)? else {
            return Ok(None);
        };
        let patched = apply_patches(
            scan.data.body(),
            section_patches(scan, &hit, &old[range], replacement),
        );
        self.finish(scan, patched, check).map(Some)
    }

    pub fn fill_empty_paragraph(
        &self,
        section: u32,
        ordinal: u32,
        text: &str,
        check: Check,
    ) -> Result<Vec<u8>, EditError> {
        let (scan, patches) = self.index.empty_patches(section, ordinal, text)?;
        let patched = apply_patches(scan.data.body(), patches);
        self.finish(scan, patched, check)
    }

    fn finish(
        &self,
        scan: &SectionScan,
        patched: Vec<u8>,
        check: Check,
    ) -> Result<Vec<u8>, EditError> {
        match &self.storage {
            Storage::Hwpx(zip) => finish(zip, scan, patched, check),
            Storage::Hml { original, xml } => {
                let revised = xml.with_body(&apply_patches(
                    xml.body(),
                    vec![(
                        scan.source_start,
                        scan.source_start + scan.data.body().len(),
                        patched,
                    )],
                ));
                let output = hwp_hwpml::encode_like(&revised.into_bytes(), original)
                    .map_err(|_| EditError::InvalidHml)?;
                if check == Check::Full {
                    hwp_hwpml::parse(&output, &ParseOptions::default())
                        .map_err(|error| EditError::Write(format!("{error:?}")))?;
                }
                Ok(output)
            }
        }
    }
}

impl TextIndex {
    pub(crate) fn from_scans(scans: Vec<SectionScan>) -> Self {
        Self { scans }
    }

    pub(crate) fn update_scan(&mut self, revised: SectionScan) -> Result<(), EditError> {
        let current = self
            .scans
            .iter_mut()
            .find(|scan| scan.index == revised.index)
            .ok_or(EditError::NotFound)?;
        *current = revised;
        Ok(())
    }

    pub fn open_native(bytes: &[u8]) -> Result<Self, EditError> {
        Ok(Editor::open_native(bytes)?.index)
    }

    pub fn is_hml(&self) -> bool {
        self.scans
            .first()
            .is_some_and(|scan| matches!(scan.format, XmlFormat::Hml))
    }

    fn read_hml(xml: &[u8]) -> Result<Self, EditError> {
        let root = hwp_hwpml::read_root(xml).map_err(|_| EditError::InvalidHml)?;
        let body = root.first("BODY").ok_or(EditError::InvalidHml)?;
        let mut scans = Vec::new();
        for (index, section) in body.all("SECTION").enumerate() {
            let mut scan = scan_section(
                XmlFormat::Hml,
                index as u32,
                String::new(),
                XmlPart::new(xml[section.source_range.clone()].to_vec()),
            )?;
            scan.source_start = section.source_range.start;
            scans.push(scan);
        }
        if scans.is_empty() {
            return Err(EditError::InvalidHml);
        }
        Ok(Self { scans })
    }

    pub fn has_tracked_changes(&self) -> bool {
        self.scans.iter().any(|scan| scan.tracked)
    }

    fn search(&self, needle: &str, limit: usize) -> Result<Found, EditError> {
        if needle.is_empty() {
            return Err(EditError::EmptySearch);
        }
        let hits = collect(&self.scans, needle);
        if hits.is_empty() {
            return Err(missing(&self.scans, needle));
        }
        Ok(Found {
            total: hits.len(),
            matches: hits
                .iter()
                .take(limit)
                .enumerate()
                .map(|(index, hit)| describe(&self.scans, hit, needle, index + 1))
                .collect(),
        })
    }

    fn replacement(
        &self,
        needle: &str,
        replacement: &str,
        occurrence: Option<usize>,
    ) -> Result<(&SectionScan, Hit), EditError> {
        if needle.is_empty() {
            return Err(EditError::EmptySearch);
        }
        check_replacement(replacement)?;
        let scans = &self.scans;
        if self.has_tracked_changes() {
            return Err(EditError::TrackedChanges);
        }
        let hits = collect(scans, needle);
        let count = hits.len();
        if count == 0 {
            return Err(missing(scans, needle));
        }
        let chosen = match occurrence {
            None if count == 1 && spanning_matches(scans, needle) > count => {
                return Err(EditError::AlsoSpansRuns);
            }
            None if count == 1 => 0,
            None => return Err(EditError::Ambiguous { count }),
            Some(number) if (1..=count).contains(&number) => number - 1,
            Some(number) => {
                return Err(EditError::OccurrenceOutOfRange {
                    occurrence: number,
                    count,
                });
            }
        };
        let hit = hits.into_iter().nth(chosen).expect("validated occurrence");
        Ok((&scans[hit.scan], hit))
    }

    fn hit_at(
        &self,
        origin: hwp_model::ParagraphOrigin,
        old: &str,
        range: std::ops::Range<usize>,
        replacement: &str,
    ) -> Result<Option<(&SectionScan, Hit)>, EditError> {
        let Some(scan) = self.scans.iter().find(|scan| scan.index == origin.section) else {
            return Ok(None);
        };
        let Some(para) = scan.paragraphs.get(origin.ordinal as usize) else {
            return Ok(None);
        };
        if para.text != old || old.get(range.clone()).is_none_or(str::is_empty) {
            return Ok(None);
        }
        check_replacement(replacement)?;
        if self.has_tracked_changes() {
            return Err(EditError::TrackedChanges);
        }
        let mut start = 0;
        for &unit in &para.units {
            let end = start + scan.units[unit].text.len();
            if range.start >= start && range.end <= end {
                return Ok(Some((
                    scan,
                    Hit {
                        scan: 0,
                        unit,
                        offset: range.start - start,
                    },
                )));
            }
            start = end;
        }
        Ok(None)
    }

    pub fn preview_at(
        &self,
        origin: hwp_model::ParagraphOrigin,
        old: &str,
        range: std::ops::Range<usize>,
        replacement: &str,
    ) -> Result<Option<PreviewChange<'_>>, EditError> {
        let Some((scan, hit)) = self.hit_at(origin, old, range.clone(), replacement)? else {
            return Ok(None);
        };
        let patches = section_patches(scan, &hit, &old[range], replacement);
        Ok(Some(PreviewChange::new(scan, origin, patches)))
    }

    pub fn preview_empty(
        &self,
        origin: hwp_model::ParagraphOrigin,
        text: &str,
    ) -> Result<PreviewChange<'_>, EditError> {
        let (scan, patches) = self.empty_patches(origin.section, origin.ordinal, text)?;
        Ok(PreviewChange::new(scan, origin, patches))
    }

    fn empty_patches(
        &self,
        section: u32,
        ordinal: u32,
        text: &str,
    ) -> Result<(&SectionScan, Vec<Patch>), EditError> {
        check_replacement(text)?;
        if self.has_tracked_changes() {
            return Err(EditError::TrackedChanges);
        }
        let scan = self
            .scans
            .iter()
            .find(|scan| scan.index == section)
            .ok_or(EditError::NotFound)?;
        let index = ordinal as usize;
        let paragraph = scan.paragraphs.get(index).ok_or(EditError::NotFound)?;
        if !paragraph.text.is_empty() || !paragraph.units.is_empty() {
            return Err(EditError::NotEmpty);
        }
        let data = scan.data.body();
        let p = &paragraph.prefix;
        let text_tag = scan.format.text();
        let run_tag = scan.format.run();
        let run_attribute = scan.format.default_run_attribute();
        let t = format!(
            "<{p}{text_tag}>{}</{p}{text_tag}>",
            escape_text(text, p, scan.format)
        );
        let mut patches: Vec<(usize, usize, Vec<u8>)> = Vec::new();
        match (paragraph.run, paragraph.layout, paragraph.close) {
            (Some(RunSlot::Open { close }), layout, _) => {
                patches.push((close, close, t.into_bytes()));
                patches.extend(layout.map(|(from, to)| (from, to, Vec::new())));
            }
            (Some(RunSlot::Empty { start, end }), layout, _) => {
                let tag = std::str::from_utf8(&data[start..end]).map_err(|_| EditError::NotHwpx)?;
                let open = tag
                    .trim_end()
                    .strip_suffix("/>")
                    .ok_or(EditError::NotHwpx)?
                    .trim_end();
                patches.push((
                    start,
                    end,
                    format!("{open}>{t}</{p}{run_tag}>").into_bytes(),
                ));
                patches.extend(layout.map(|(from, to)| (from, to, Vec::new())));
            }
            (None, Some((from, to)), _) => {
                patches.push((
                    from,
                    to,
                    format!("<{p}{run_tag} {run_attribute}=\"0\">{t}</{p}{run_tag}>").into_bytes(),
                ));
            }
            (None, None, Some(close)) => {
                patches.push((
                    close,
                    close,
                    format!("<{p}{run_tag} {run_attribute}=\"0\">{t}</{p}{run_tag}>").into_bytes(),
                ));
            }
            (None, None, None) => return Err(EditError::NotFound),
        }
        Ok((scan, patches))
    }
}

pub struct PreviewChange<'a> {
    scan: &'a SectionScan,
    base_crc32: u32,
    pub origin: hwp_model::ParagraphOrigin,
    patches: Vec<Patch>,
}

impl<'a> PreviewChange<'a> {
    fn new(scan: &'a SectionScan, origin: hwp_model::ParagraphOrigin, patches: Vec<Patch>) -> Self {
        Self {
            scan,
            base_crc32: crc32fast::hash(scan.data.body()),
            origin,
            patches,
        }
    }

    pub(crate) fn patched(self, current: &XmlPart) -> Result<XmlPart, EditError> {
        if self.base_crc32 != crc32fast::hash(current.body()) {
            return Err(EditError::Write(
                "이 구역이 바뀌었어요. 다시 골라 주세요".into(),
            ));
        }
        Ok(current.with_body(&apply_patches(current.body(), self.patches)))
    }

    pub fn paragraph(&self) -> Option<hwp_model::Paragraph> {
        let range = &self.scan.paragraphs[self.origin.ordinal as usize].range;
        let mut patches = self.patches.clone();
        for (start, end, _) in &mut patches {
            *start = start.checked_sub(range.start)?;
            *end = end.checked_sub(range.start)?;
            if *end > range.len() {
                return None;
            }
        }
        let fragment = apply_patches(&self.scan.data.body()[range.clone()], patches);
        match self.scan.format {
            XmlFormat::Hwpx => super::section::read_text_paragraph(&fragment, self.origin),
            XmlFormat::Hml => hwp_hwpml::read_text_paragraph(&fragment, self.origin),
        }
    }

    pub fn section(self, source: &[u8]) -> Result<hwp_model::Section, EditError> {
        let data = apply_patches(self.scan.data.body(), self.patches);
        let depth = ParseOptions::default().max_depth;
        let mut warnings = Vec::new();
        let (mut document, section) = match self.scan.format {
            XmlFormat::Hwpx => {
                let zip = MiniZip::new(source).ok_or(EditError::NotHwpx)?;
                let package = Package::new(zip, BTreeMap::new());
                let mut document = hwp_model::Document::default();
                if let Some(header) = package
                    .read(super::HEADER_PATH)
                    .and_then(|data| dom::parse(&data))
                {
                    super::header::parse_header(&header, &mut document, &mut warnings);
                }
                let mut state = super::section::DocumentState::read(
                    &package,
                    usize::from(depth),
                    &mut warnings,
                );
                let mut read = |index, bytes: &[u8]| {
                    super::section::read_section(
                        bytes,
                        Some(index),
                        usize::from(depth),
                        &mut state,
                        &mut warnings,
                    )
                    .map(|(section, _)| section)
                };
                if self.origin.section > 0 && !document.numberings.is_empty() {
                    for (index, name) in section_entries(&package) {
                        if index >= self.origin.section {
                            break;
                        }
                        if let Some(section) =
                            package.read(&name).and_then(|bytes| read(index, &bytes))
                        {
                            document.sections.push(section);
                        }
                    }
                }
                let section = read(self.origin.section, &data).ok_or(EditError::NotHwpx)?;
                (document, section)
            }
            XmlFormat::Hml => {
                let root = dom::parse_hml(&data).ok_or(EditError::InvalidHml)?;
                let mut document = hwp_model::on_parser_stack(|| {
                    hwp_hwpml::parse(source, &ParseOptions::default())
                })
                .ok()
                .and_then(Result::ok)
                .ok_or(EditError::InvalidHml)?
                .document;
                document.sections.truncate(self.origin.section as usize);
                let section = hwp_hwpml::parse_section(
                    &root,
                    self.origin.section,
                    NoteCounters::after(&document.sections),
                    depth,
                    &mut warnings,
                );
                (document, section)
            }
        };
        document.sections.push(section);
        document.sanitize_non_finite();
        hwp_model::num::resolve_heads(&mut document);
        Ok(document.sections.pop().expect("preview section"))
    }
}

pub fn find_text(bytes: &[u8], needle: &str, limit: usize) -> Result<Found, EditError> {
    if needle.is_empty() {
        return Err(EditError::EmptySearch);
    }
    Editor::open(bytes)?.index.search(needle, limit)
}

pub fn replace_text(
    bytes: &[u8],
    needle: &str,
    replacement: &str,
    occurrence: Option<usize>,
) -> Result<Vec<u8>, EditError> {
    if needle.is_empty() {
        return Err(EditError::EmptySearch);
    }
    check_replacement(replacement)?;
    Editor::open(bytes)?.replace(needle, replacement, occurrence, Check::Full)
}

pub fn fill_empty_paragraph(
    bytes: &[u8],
    section: u32,
    ordinal: u32,
    text: &str,
) -> Result<Vec<u8>, EditError> {
    if text.is_empty() {
        return Ok(bytes.to_vec());
    }
    check_replacement(text)?;
    Editor::open(bytes)?.fill_empty_paragraph(section, ordinal, text, Check::Full)
}

pub fn insertable(text: &str) -> bool {
    check_replacement(text).is_ok()
}

fn check_replacement(text: &str) -> Result<(), EditError> {
    if text
        .chars()
        .any(|ch| (ch.is_control() && ch != '\n') || matches!(ch, '\u{FFFE}' | '\u{FFFF}'))
    {
        return Err(EditError::InvalidReplacement);
    }
    Ok(())
}

fn finish(
    zip: &MiniZip<'_>,
    scan: &SectionScan,
    patched: Vec<u8>,
    check: Check,
) -> Result<Vec<u8>, EditError> {
    if check == Check::Full && dom::for_each_root_child(&patched, &mut |_| {}).is_none() {
        return Err(EditError::Write(
            "고친 구역이 XML로 읽히지 않습니다".to_string(),
        ));
    }
    let mut replaced = BTreeMap::new();
    replaced.insert(
        scan.name.clone(),
        scan.data.with_body(&patched).into_bytes(),
    );
    let output = zip
        .rewrite(&replaced)
        .map_err(|error| EditError::Write(format!("{error:?}")))?;
    if check == Check::Full {
        super::parse(&output, &ParseOptions::default()).map_err(|error| {
            EditError::Write(format!("고친 문서를 다시 읽지 못했습니다: {error:?}"))
        })?;
    }
    Ok(output)
}

fn apply_patches(data: &[u8], mut patches: Vec<(usize, usize, Vec<u8>)>) -> Vec<u8> {
    patches.sort_by_key(|patch| std::cmp::Reverse(patch.0));
    let mut output = data.to_vec();
    for (from, to, content) in patches {
        output.splice(from..to, content);
    }
    output
}

fn open(bytes: &[u8]) -> Result<(MiniZip<'_>, Vec<SectionScan>), EditError> {
    let zip = MiniZip::new(bytes).ok_or(EditError::NotHwpx)?;
    match crypt::unlock(&zip, None, &mut Vec::new()) {
        Ok(_) => {}
        Err(Fatal::CorruptDocument(_)) => return Err(EditError::NotHwpx),
        Err(_) => return Err(EditError::Encrypted),
    }
    zip.verify().map_err(|_| EditError::Corrupt)?;
    let package = Package::new(zip, BTreeMap::new());
    let sections = section_entries(&package);
    if sections.is_empty() {
        return Err(EditError::NotHwpx);
    }
    let mut scans = Vec::new();
    for (index, name) in sections {
        let data = package.xml(&name).ok_or(EditError::NotHwpx)?;
        scans.push(scan_section(XmlFormat::Hwpx, index, name, data)?);
    }
    Ok((package.zip, scans))
}

fn collect(scans: &[SectionScan], needle: &str) -> Vec<Hit> {
    let mut hits = Vec::new();
    for (scan_index, scan) in scans.iter().enumerate() {
        for (unit_index, unit) in scan.units.iter().enumerate() {
            for (offset, _) in unit.text.match_indices(needle) {
                hits.push(Hit {
                    scan: scan_index,
                    unit: unit_index,
                    offset,
                });
            }
        }
    }
    hits
}

fn spanning_matches(scans: &[SectionScan], needle: &str) -> usize {
    scans
        .iter()
        .flat_map(|scan| &scan.paragraphs)
        .map(|paragraph| paragraph.text.matches(needle).count())
        .sum()
}

fn missing(scans: &[SectionScan], needle: &str) -> EditError {
    let spanning = scans
        .iter()
        .flat_map(|scan| &scan.paragraphs)
        .any(|paragraph| paragraph.text.contains(needle));
    if spanning {
        EditError::SpansRuns
    } else {
        EditError::NotFound
    }
}

fn describe(scans: &[SectionScan], hit: &Hit, needle: &str, occurrence: usize) -> TextMatch {
    let scan = &scans[hit.scan];
    let unit = &scan.units[hit.unit];
    let before = &unit.text[..hit.offset];
    let context_start = before
        .char_indices()
        .rev()
        .take(CONTEXT_CHARS)
        .last()
        .map_or(before.len(), |(start, _)| start);
    let after = &unit.text[hit.offset + needle.len()..];
    TextMatch {
        section: scan.index,
        occurrence,
        before: before[context_start..].to_string(),
        after: after.chars().take(CONTEXT_CHARS).collect(),
        paragraph: scan.paragraphs[unit.paragraph]
            .text
            .chars()
            .take(PARAGRAPH_CHARS)
            .collect(),
    }
}

type Patch = (usize, usize, Vec<u8>);

fn section_patches(scan: &SectionScan, hit: &Hit, needle: &str, replacement: &str) -> Vec<Patch> {
    let unit = &scan.units[hit.unit];
    let mut offset = hit.offset;
    let (mut old, mut new) = (needle, replacement);
    while let (Some(first), Some(same)) = (old.chars().next(), new.chars().next()) {
        if first != same || old.len() == first.len_utf8() {
            break;
        }
        offset += first.len_utf8();
        old = &old[first.len_utf8()..];
        new = &new[same.len_utf8()..];
    }
    while let (Some(last), Some(same)) = (old.chars().next_back(), new.chars().next_back()) {
        if last != same || old.len() == last.len_utf8() {
            break;
        }
        old = &old[..old.len() - last.len_utf8()];
        new = &new[..new.len() - same.len_utf8()];
    }
    let mut patches = vec![text_patch(scan, unit, offset, old.len(), new)];
    if needle != replacement {
        if let Some((from, to)) = scan.paragraphs[unit.paragraph].layout {
            patches.push((from, to, Vec::new()));
        }
    }
    patches
}

fn text_patch(
    scan: &SectionScan,
    unit: &Unit,
    offset: usize,
    length: usize,
    replacement: &str,
) -> (usize, usize, Vec<u8>) {
    let end = offset + length;
    let mut cursor = 0;
    let mut first = None;
    let mut last = None;
    for (index, segment) in unit.segments.iter().enumerate() {
        let next = cursor + segment.text.len();
        if first.is_none() && offset < next {
            first = Some((index, cursor));
        }
        if end <= next {
            last = Some((index, cursor));
            break;
        }
        cursor = next;
    }
    let (first_index, first_cursor) = first.expect("match inside unit");
    let (last_index, last_cursor) = last.expect("match inside unit");
    let data = scan.data.body();
    let head = &unit.segments[first_index];
    let tail = &unit.segments[last_index];

    let mut content = Vec::new();
    let prefix = &head.text[..offset - first_cursor];
    if head.cdata {
        content.extend_from_slice(escape(prefix).as_bytes());
    } else {
        content.extend_from_slice(&data[head.start..head.start + prefix.len()]);
    }
    content.extend_from_slice(escape_text(replacement, &unit.prefix, scan.format).as_bytes());
    let suffix = &tail.text[end - last_cursor..];
    if tail.cdata {
        content.extend_from_slice(escape(suffix).as_bytes());
    } else {
        content.extend_from_slice(&data[tail.end - suffix.len()..tail.end]);
    }
    (head.start, tail.end, content)
}

fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            other => escaped.push(other),
        }
    }
    escaped
}

fn escape_text(text: &str, prefix: &str, format: XmlFormat) -> String {
    let mut escaped = escape(text);
    for (_, ch) in format.text_elements() {
        if let Some(tag) = format.char_element(ch) {
            escaped = escaped.replace(ch, &format!("<{prefix}{tag}/>"));
        }
    }
    escaped
}

pub(crate) fn scan_section(
    format: XmlFormat,
    index: u32,
    name: String,
    data: XmlPart,
) -> Result<SectionScan, EditError> {
    let malformed = || format.malformed();
    let mut reader = Reader::from_reader(data.body());
    reader.config_mut().trim_text(false);
    let mut buffer = Vec::new();
    let mut frames: Vec<Frame> = Vec::new();
    let mut open_paragraphs: Vec<usize> = Vec::new();
    let mut units: Vec<Unit> = Vec::new();
    let mut paragraphs: Vec<Paragraph> = Vec::new();
    let mut segments: Vec<Segment> = Vec::new();
    let mut tracked = false;
    let mut text_prefix = String::new();

    loop {
        let before = usize::try_from(reader.buffer_position()).map_err(|_| malformed())?;
        let event = reader
            .read_event_into(&mut buffer)
            .map_err(|_| malformed())?;
        let after = usize::try_from(reader.buffer_position()).map_err(|_| malformed())?;
        match &event {
            Event::Start(element) | Event::Empty(element) => {
                let local = local_name(element.name().local_name().into_inner().as_bytes())?;
                let qualified = element.name().as_ref().to_string();
                let prefix = qualified[..qualified.len() - local.len()].to_string();
                let starts = matches!(event, Event::Start(_));
                if matches!(local.as_str(), "deleteBegin" | "insertBegin") {
                    tracked = true;
                }
                if frames.last() == Some(&Frame::Text) {
                    if let Some(ch) = format.element_char(&local) {
                        if starts {
                            reader
                                .read_to_end_into(QName(&qualified), &mut Vec::new())
                                .map_err(|_| malformed())?;
                        }
                        segments.push(Segment {
                            start: before,
                            end: usize::try_from(reader.buffer_position())
                                .map_err(|_| malformed())?,
                            text: ch.to_string(),
                            cdata: false,
                        });
                        buffer.clear();
                        continue;
                    }
                    finish_unit(
                        &mut segments,
                        &mut units,
                        &mut paragraphs,
                        &open_paragraphs,
                        &text_prefix,
                    );
                }
                if !starts && local == format.paragraph() {
                    paragraphs.push(Paragraph {
                        prefix: prefix.clone(),
                        ..Paragraph::default()
                    });
                }
                if !starts && local == format.run() && frames.last() == Some(&Frame::Paragraph) {
                    if let Some(&paragraph) = open_paragraphs.last() {
                        paragraphs[paragraph].run = Some(RunSlot::Empty {
                            start: before,
                            end: after,
                        });
                    }
                }
                let layout = local == "linesegarray" && frames.last() == Some(&Frame::Paragraph);
                if layout && !starts {
                    if let Some(&paragraph) = open_paragraphs.last() {
                        paragraphs[paragraph].layout = Some((before, after));
                    }
                }
                if starts {
                    if frames.len() >= MAX_DEPTH {
                        return Err(malformed());
                    }
                    let in_paragraph = !open_paragraphs.is_empty();
                    let frame = match local.as_str() {
                        name if name == format.paragraph() => {
                            paragraphs.push(Paragraph {
                                prefix: prefix.clone(),
                                range: before..before,
                                ..Paragraph::default()
                            });
                            open_paragraphs.push(paragraphs.len() - 1);
                            Frame::Paragraph
                        }
                        name if name == format.run() => Frame::Run,
                        name if name == format.text()
                            && in_paragraph
                            && frames.last() == Some(&Frame::Run) =>
                        {
                            text_prefix = prefix.clone();
                            Frame::Text
                        }
                        _ if layout => Frame::Layout(before),
                        _ => Frame::Other,
                    };
                    frames.push(frame);
                }
            }
            Event::End(_) => match frames.pop().ok_or_else(malformed)? {
                Frame::Text => finish_unit(
                    &mut segments,
                    &mut units,
                    &mut paragraphs,
                    &open_paragraphs,
                    &text_prefix,
                ),
                Frame::Paragraph => {
                    if let Some(paragraph) = open_paragraphs.pop() {
                        paragraphs[paragraph].close = Some(before);
                        paragraphs[paragraph].range.end = after;
                    }
                }
                Frame::Run if frames.last() == Some(&Frame::Paragraph) => {
                    if let Some(&paragraph) = open_paragraphs.last() {
                        paragraphs[paragraph].run = Some(RunSlot::Open { close: before });
                    }
                }
                Frame::Layout(start) => {
                    if let Some(&paragraph) = open_paragraphs.last() {
                        paragraphs[paragraph].layout = Some((start, after));
                    }
                }
                _ => {}
            },
            Event::Text(text) if frames.last() == Some(&Frame::Text) => {
                let decoded: &str = text.as_ref();
                segments.push(Segment {
                    start: before,
                    end: after,
                    text: decoded.to_string(),
                    cdata: false,
                });
            }
            Event::CData(text) if frames.last() == Some(&Frame::Text) => {
                let decoded: &str = text.as_ref();
                segments.push(Segment {
                    start: before,
                    end: after,
                    text: decoded.to_string(),
                    cdata: true,
                });
            }
            Event::GeneralRef(reference) if frames.last() == Some(&Frame::Text) => {
                let name: &str = reference.as_ref();
                let value = dom::resolve_reference(name).ok_or_else(malformed)?;
                segments.push(Segment {
                    start: before,
                    end: after,
                    text: value,
                    cdata: false,
                });
            }
            Event::Eof => break,
            _ => {}
        }
        buffer.clear();
    }
    if !frames.is_empty() {
        return Err(malformed());
    }
    Ok(SectionScan {
        format,
        source_start: 0,
        index,
        name,
        data,
        units,
        paragraphs,
        tracked,
    })
}

fn finish_unit(
    segments: &mut Vec<Segment>,
    units: &mut Vec<Unit>,
    paragraphs: &mut [Paragraph],
    open_paragraphs: &[usize],
    prefix: &str,
) {
    if segments.is_empty() {
        return;
    }
    let Some(&paragraph) = open_paragraphs.last() else {
        segments.clear();
        return;
    };
    let segments = std::mem::take(segments);
    let text: String = segments
        .iter()
        .map(|segment| segment.text.as_str())
        .collect();
    paragraphs[paragraph].text.push_str(&text);
    paragraphs[paragraph].units.push(units.len());
    units.push(Unit {
        segments,
        text,
        paragraph,
        prefix: prefix.to_string(),
    });
}

fn local_name(raw: &[u8]) -> Result<String, EditError> {
    std::str::from_utf8(raw)
        .map(str::to_string)
        .map_err(|_| EditError::NotHwpx)
}

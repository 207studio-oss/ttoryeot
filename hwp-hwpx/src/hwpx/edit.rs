use std::collections::BTreeMap;
use std::fmt;

use quick_xml::events::Event;
use quick_xml::Reader;

use super::dom;
use super::zip::MiniZip;
use super::{crypt, section_entries, Package};
use hwp_model::report::Fatal;
use hwp_model::ParseOptions;

const MAX_DEPTH: usize = 1024;
const CONTEXT_CHARS: usize = 12;
const PARAGRAPH_CHARS: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    NotHwpx,
    Encrypted,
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
            EditError::NotHwpx => write!(formatter, "HWPX 문서가 아니거나 읽을 수 있는 구역이 없습니다"),
            EditError::Encrypted => write!(formatter, "암호 문서는 글을 바꿀 수 없습니다"),
            EditError::TrackedChanges => {
                write!(formatter, "변경 추적 표시가 있는 문서는 글을 바꿀 수 없습니다")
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
            EditError::Write(detail) => write!(formatter, "고친 문서를 만들지 못했습니다: {detail}"),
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
    layout: Option<(usize, usize)>,
    run: Option<RunSlot>,
    close: Option<usize>,
    prefix: String,
}

struct SectionScan {
    index: u32,
    name: String,
    data: Vec<u8>,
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
    zip: MiniZip<'a>,
    scans: Vec<SectionScan>,
}

impl<'a> Editor<'a> {
    pub fn open(bytes: &'a [u8]) -> Result<Self, EditError> {
        let (zip, scans) = open(bytes)?;
        Ok(Self { zip, scans })
    }

    pub fn has_tracked_changes(&self) -> bool {
        self.scans.iter().any(|scan| scan.tracked)
    }

    pub fn find(&self, needle: &str) -> Result<Vec<TextMatch>, EditError> {
        if needle.is_empty() {
            return Err(EditError::EmptySearch);
        }
        let hits = collect(&self.scans, needle);
        if hits.is_empty() {
            return Err(missing(&self.scans, needle));
        }
        Ok(hits
            .iter()
            .enumerate()
            .map(|(index, hit)| describe(&self.scans, hit, needle, index + 1))
            .collect())
    }

    pub fn replace(
        &self,
        needle: &str,
        replacement: &str,
        occurrence: Option<usize>,
        check: Check,
    ) -> Result<Vec<u8>, EditError> {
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
                })
            }
        };
        let hit = &hits[chosen];
        let scan = &scans[hit.scan];
        let patched = patch_section(scan, hit, needle, replacement);
        finish(&self.zip, scan, patched, check)
    }

    pub fn fill_empty_paragraph(
        &self,
        section: u32,
        ordinal: u32,
        text: &str,
        check: Check,
    ) -> Result<Vec<u8>, EditError> {
        check_replacement(text)?;
        let scans = &self.scans;
        if self.has_tracked_changes() {
            return Err(EditError::TrackedChanges);
        }
        let scan = scans
            .iter()
            .find(|scan| scan.index == section)
            .ok_or(EditError::NotFound)?;
        let index = ordinal as usize;
        let paragraph = scan.paragraphs.get(index).ok_or(EditError::NotFound)?;
        if !paragraph.text.is_empty() || scan.units.iter().any(|unit| unit.paragraph == index) {
            return Err(EditError::NotEmpty);
        }
        let p = &paragraph.prefix;
        let t = format!("<{p}t>{}</{p}t>", escape_text(text, p));
        let mut patches: Vec<(usize, usize, Vec<u8>)> = Vec::new();
        match (paragraph.run, paragraph.layout, paragraph.close) {
            (Some(RunSlot::Open { close }), layout, _) => {
                patches.push((close, close, t.into_bytes()));
                patches.extend(layout.map(|(from, to)| (from, to, Vec::new())));
            }
            (Some(RunSlot::Empty { start, end }), layout, _) => {
                let tag =
                    std::str::from_utf8(&scan.data[start..end]).map_err(|_| EditError::NotHwpx)?;
                let open = tag
                    .trim_end()
                    .strip_suffix("/>")
                    .ok_or(EditError::NotHwpx)?
                    .trim_end();
                patches.push((start, end, format!("{open}>{t}</{p}run>").into_bytes()));
                patches.extend(layout.map(|(from, to)| (from, to, Vec::new())));
            }
            (None, Some((from, to)), _) => {
                patches.push((
                    from,
                    to,
                    format!("<{p}run charPrIDRef=\"0\">{t}</{p}run>").into_bytes(),
                ));
            }
            (None, None, Some(close)) => {
                patches.push((
                    close,
                    close,
                    format!("<{p}run charPrIDRef=\"0\">{t}</{p}run>").into_bytes(),
                ));
            }
            (None, None, None) => return Err(EditError::NotFound),
        }
        let patched = apply_patches(&scan.data, patches);
        finish(&self.zip, scan, patched, check)
    }
}

pub fn find_text(bytes: &[u8], needle: &str) -> Result<Vec<TextMatch>, EditError> {
    if needle.is_empty() {
        return Err(EditError::EmptySearch);
    }
    Editor::open(bytes)?.find(needle)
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
    if check == Check::Full && dom::parse(&patched).is_none() {
        return Err(EditError::Write(
            "고친 구역이 XML로 읽히지 않습니다".to_string(),
        ));
    }
    let mut replaced = BTreeMap::new();
    replaced.insert(scan.name.clone(), patched);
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
    let package = Package {
        zip,
        opened: BTreeMap::new(),
    };
    let sections = section_entries(&package);
    if sections.is_empty() {
        return Err(EditError::NotHwpx);
    }
    let mut scans = Vec::new();
    for (index, name) in sections {
        let data = package.read(&name).ok_or(EditError::NotHwpx)?;
        scans.push(scan_section(index, name, data)?);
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
    let before: Vec<char> = unit.text[..hit.offset].chars().collect();
    let after = &unit.text[hit.offset + needle.len()..];
    TextMatch {
        section: scan.index,
        occurrence,
        before: before[before.len().saturating_sub(CONTEXT_CHARS)..]
            .iter()
            .collect(),
        after: after.chars().take(CONTEXT_CHARS).collect(),
        paragraph: scan.paragraphs[unit.paragraph]
            .text
            .chars()
            .take(PARAGRAPH_CHARS)
            .collect(),
    }
}

fn patch_section(scan: &SectionScan, hit: &Hit, needle: &str, replacement: &str) -> Vec<u8> {
    let unit = &scan.units[hit.unit];
    let mut patches: Vec<(usize, usize, Vec<u8>)> = Vec::new();
    patches.push(text_patch(
        scan,
        unit,
        hit.offset,
        needle.len(),
        replacement,
    ));
    let breaks = needle.contains('\n') || replacement.contains('\n');
    if breaks || utf16_len(replacement) != utf16_len(needle) {
        if let Some((from, to)) = scan.paragraphs[unit.paragraph].layout {
            patches.push((from, to, Vec::new()));
        }
    }
    apply_patches(&scan.data, patches)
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
    let head = &unit.segments[first_index];
    let tail = &unit.segments[last_index];

    let mut content = Vec::new();
    let prefix = &head.text[..offset - first_cursor];
    if head.cdata {
        content.extend_from_slice(escape(prefix).as_bytes());
    } else {
        content.extend_from_slice(&scan.data[head.start..head.start + prefix.len()]);
    }
    content.extend_from_slice(escape_text(replacement, &unit.prefix).as_bytes());
    let suffix = &tail.text[end - last_cursor..];
    if tail.cdata {
        content.extend_from_slice(escape(suffix).as_bytes());
    } else {
        content.extend_from_slice(&scan.data[tail.end - suffix.len()..tail.end]);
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

fn escape_text(text: &str, prefix: &str) -> String {
    escape(text).replace('\n', &format!("<{prefix}lineBreak/>"))
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn scan_section(index: u32, name: String, data: Vec<u8>) -> Result<SectionScan, EditError> {
    let malformed = || EditError::NotHwpx;
    let mut reader = Reader::from_reader(data.as_slice());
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
                if !starts && local == "lineBreak" && frames.last() == Some(&Frame::Text) {
                    segments.push(Segment {
                        start: before,
                        end: after,
                        text: "\n".to_string(),
                        cdata: false,
                    });
                    buffer.clear();
                    continue;
                }
                if frames.last() == Some(&Frame::Text) {
                    finish_unit(
                        &mut segments,
                        &mut units,
                        &mut paragraphs,
                        &open_paragraphs,
                        &text_prefix,
                    );
                }
                if !starts && local == "p" {
                    paragraphs.push(Paragraph {
                        prefix: prefix.clone(),
                        ..Paragraph::default()
                    });
                }
                if !starts && local == "run" && frames.last() == Some(&Frame::Paragraph) {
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
                        "p" => {
                            paragraphs.push(Paragraph {
                                prefix: prefix.clone(),
                                ..Paragraph::default()
                            });
                            open_paragraphs.push(paragraphs.len() - 1);
                            Frame::Paragraph
                        }
                        "run" => Frame::Run,
                        "t" if in_paragraph && frames.last() == Some(&Frame::Run) => {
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

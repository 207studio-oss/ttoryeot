use std::fmt;
use std::io::Write;
use std::ops::Range;

use flate2::write::DeflateEncoder;
use hwp_model::{ParseOptions, FIXED_SPACE, NO_BREAK_SPACE};

use crate::container::{self, Container};
use crate::file_header::{FileHeader, Protection};
use crate::reader::BinReader;
use crate::record::RecordHeader;
use crate::tags::{
    T_PARA_CHAR_SHAPE, T_PARA_HEADER, T_PARA_LINE_SEG, T_PARA_RANGE_TAG, T_PARA_TEXT,
    T_TRACK_CHANGE_CONTENT,
};
use crate::{
    collect_section_streams, collect_streams, InflateOutcome, StreamSet, BODY_TEXT_PREFIX, DOC_INFO,
};

const CONTEXT_CHARS: usize = 12;
const PARAGRAPH_CHARS: usize = 40;
const EXTENDED_SIZE: u32 = 0xFFF;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    NotHwp5,
    Encrypted,
    Distribution,
    Corrupt,
    TrackedChanges,
    EmptySearch,
    InvalidReplacement,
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
            Self::NotHwp5 => write!(
                formatter,
                "HWP5 문서가 아니거나 읽을 수 있는 구역이 없습니다"
            ),
            Self::Encrypted => write!(formatter, "암호 문서는 글을 바꿀 수 없습니다"),
            Self::Distribution => write!(formatter, "배포용 문서는 글을 바꿀 수 없습니다"),
            Self::Corrupt => write!(formatter, "손상된 문서는 글을 바꿀 수 없습니다"),
            Self::TrackedChanges => write!(
                formatter,
                "변경 추적 표시가 있는 문서는 글을 바꿀 수 없습니다"
            ),
            Self::EmptySearch => write!(formatter, "찾을 글이 비어 있습니다"),
            Self::InvalidReplacement => {
                write!(formatter, "바꿀 글에 탭 같은 제어 문자가 있습니다")
            }
            Self::NotFound => write!(formatter, "찾을 글이 문서에 없습니다"),
            Self::SpansRuns => write!(
                formatter,
                "찾을 글이 서식이 다른 조각이나 탭·줄 바꿈에 걸쳐 있습니다. 한 조각 안의 더 짧은 글로 찾아 주세요"
            ),
            Self::AlsoSpansRuns => write!(
                formatter,
                "같은 글이 서식이 나뉜 곳에도 더 있어 하나만 바꾸면 나머지를 놓칩니다. 앞뒤를 붙인 더 긴 글로 좁히거나 occurrence를 정해 주세요"
            ),
            Self::Ambiguous { count } => write!(
                formatter,
                "같은 글이 {count}군데 있습니다. 몇 번째인지 정해 주세요 (occurrence 1~{count})"
            ),
            Self::OccurrenceOutOfRange { occurrence, count } => write!(
                formatter,
                "{occurrence}번째 글은 없습니다. 같은 글은 {count}군데입니다"
            ),
            Self::Write(detail) => {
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

pub fn find_text(bytes: &[u8], search: &str) -> Result<Found, EditError> {
    let scan = Scan::read(bytes, search, Query::Find)?;
    Ok(Found {
        total: scan.count,
        matches: scan.matches,
    })
}

pub fn replace_text(
    bytes: &[u8],
    search: &str,
    replacement: &str,
    occurrence: Option<usize>,
) -> Result<Vec<u8>, EditError> {
    if search.is_empty() {
        return Err(EditError::EmptySearch);
    }
    if replacement
        .chars()
        .any(|ch| (ch < ' ' && ch != '\n') || ch == '\u{7f}')
    {
        return Err(EditError::InvalidReplacement);
    }
    let scan = Scan::read(bytes, search, Query::Replace(occurrence.unwrap_or(1)))?;
    let count = scan.count;
    match occurrence {
        None if scan.spans => return Err(EditError::AlsoSpansRuns),
        None if count > 1 => return Err(EditError::Ambiguous { count }),
        Some(occurrence) if !(1..=count).contains(&occurrence) => {
            return Err(EditError::OccurrenceOutOfRange { occurrence, count });
        }
        _ => {}
    }
    let selected = scan.selected.ok_or(EditError::Corrupt)?;
    if search == replacement {
        return Ok(bytes.to_vec());
    }
    let revised = selected.section.replace(
        selected.paragraph,
        selected.range,
        replacement,
        scan.compressed,
    )?;
    rewrite(scan.file, bytes.len(), &selected.name, revised)
}

#[derive(Clone, Copy)]
enum Query {
    Find,
    Replace(usize),
}

struct Scan<'a> {
    file: Container<'a>,
    compressed: bool,
    count: usize,
    spans: bool,
    matches: Vec<TextMatch>,
    selected: Option<Selection>,
}

struct Selection {
    name: String,
    section: Section,
    paragraph: Paragraph,
    range: Range<usize>,
}

impl<'a> Scan<'a> {
    fn read(bytes: &'a [u8], search: &str, query: Query) -> Result<Self, EditError> {
        if search.is_empty() {
            return Err(EditError::EmptySearch);
        }
        let mut file = container::open(bytes).map_err(|_| EditError::NotHwp5)?;
        let streams = collect_streams(&file, bytes.len());
        let header = FileHeader::read(&mut file, &streams).map_err(|_| EditError::NotHwp5)?;
        if header.protection != Protection::None {
            return Err(EditError::Encrypted);
        }
        if header.distribution {
            return Err(EditError::Distribution);
        }
        let sections = collect_section_streams(&streams, BODY_TEXT_PREFIX);
        if sections.is_empty() {
            return Err(EditError::NotHwp5);
        }
        let compressed = header.compressed;
        if Section::read(&mut file, &streams, DOC_INFO, compressed)?
            .records
            .iter()
            .any(|record| record.tag == T_TRACK_CHANGE_CONTENT)
        {
            return Err(EditError::TrackedChanges);
        }
        let mut scan = Self {
            file,
            compressed,
            count: 0,
            spans: false,
            matches: Vec::new(),
            selected: None,
        };
        for (index, name) in sections {
            let section = Section::read(&mut scan.file, &streams, &name, compressed)?;
            let mut selected = None;
            for paragraph in section.paragraphs()? {
                let text = section.text(&paragraph)?;
                if let Some(range) = scan.search(index, &text, search, query) {
                    selected = Some((paragraph, range));
                }
            }
            if let Some((paragraph, range)) = selected {
                scan.selected = Some(Selection {
                    name,
                    section,
                    paragraph,
                    range,
                });
            }
        }
        if scan.count == 0 {
            return Err(if scan.spans {
                EditError::SpansRuns
            } else {
                EditError::NotFound
            });
        }
        Ok(scan)
    }

    fn search(
        &mut self,
        section: u32,
        text: &Text,
        needle: &str,
        query: Query,
    ) -> Option<Range<usize>> {
        if needle.len() > text.content.len() {
            return None;
        }
        let mut selected = None;
        self.spans = self.spans || text.spans(needle);
        for unit in &text.units {
            let value = &text.content[unit.bytes.clone()];
            for (offset, _) in value.match_indices(needle) {
                self.count += 1;
                let before = &value[..offset];
                match query {
                    Query::Find => {
                        let start = before
                            .char_indices()
                            .rev()
                            .take(CONTEXT_CHARS)
                            .last()
                            .map_or(before.len(), |(index, _)| index);
                        self.matches.push(TextMatch {
                            section,
                            occurrence: self.count,
                            before: before[start..].to_owned(),
                            after: value[offset + needle.len()..]
                                .chars()
                                .take(CONTEXT_CHARS)
                                .collect(),
                            paragraph: text.content.chars().take(PARAGRAPH_CHARS).collect(),
                        });
                    }
                    Query::Replace(n) if self.count == n => {
                        let start = unit.wchar + before.encode_utf16().count();
                        selected = Some(start..start + needle.encode_utf16().count());
                    }
                    Query::Replace(_) => {}
                }
            }
        }
        selected
    }
}

fn read_stream(
    file: &mut Container<'_>,
    streams: &StreamSet,
    name: &str,
) -> Result<Vec<u8>, EditError> {
    let stream = streams
        .read(file, name)
        .map_err(|_| EditError::Corrupt)?
        .filter(|stream| !stream.size_mismatch)
        .ok_or(EditError::Corrupt)?;
    Ok(stream.data)
}

fn rewrite(
    mut file: Container<'_>,
    length: usize,
    target: &str,
    revised: Vec<u8>,
) -> Result<Vec<u8>, EditError> {
    let streams = collect_streams(&file, length);
    let mut output = Vec::new();
    for name in streams.lengths.keys() {
        if name != target && !matches!(name.as_str(), "PrvText" | "PrvImage") {
            output.push((name.clone(), read_stream(&mut file, &streams, name)?));
        }
    }
    output.push((target.to_owned(), revised));
    let bytes = container::write_standard(&output)
        .ok_or_else(|| EditError::Write("HWP5 저장소를 만들지 못했습니다".into()))?;
    drop(output);
    crate::parse(&bytes, &ParseOptions::default()).map_err(|error| {
        EditError::Write(format!("고친 문서를 다시 읽지 못했습니다: {error:?}"))
    })?;
    Ok(bytes)
}

struct Section {
    data: Vec<u8>,
    records: Vec<FlatRecord>,
    trailer: Vec<u8>,
}

struct FlatRecord {
    tag: u16,
    level: u16,
    start: usize,
    data: Range<usize>,
}

struct Paragraph {
    header: usize,
    children: Vec<usize>,
}

impl Section {
    fn read(
        file: &mut Container<'_>,
        streams: &StreamSet,
        name: &str,
        compressed: bool,
    ) -> Result<Self, EditError> {
        let mut raw = read_stream(file, streams, name)?;
        let (data, trailer) = if compressed {
            let inflated = streams.inflate_budget.inflate(&raw);
            if inflated.outcome != InflateOutcome::Complete {
                return Err(EditError::Corrupt);
            }
            (inflated.data, raw.split_off(inflated.consumed))
        } else {
            (raw, Vec::new())
        };
        let mut reader = BinReader::new(&data);
        let mut records = Vec::new();
        while reader.remaining() >= 4 {
            let left = streams
                .record_budget
                .get()
                .checked_sub(1)
                .ok_or(EditError::Corrupt)?;
            streams.record_budget.set(left);
            let start = reader.position();
            let header = RecordHeader::read(&mut reader).map_err(|_| EditError::Corrupt)?;
            if header.size > reader.remaining() {
                return Err(EditError::Corrupt);
            }
            let body = reader.position();
            reader.skip(header.size);
            records.push(FlatRecord {
                tag: header.tag,
                level: header.level,
                start,
                data: body..reader.position(),
            });
        }
        Ok(Self {
            data,
            records,
            trailer,
        })
    }

    fn paragraphs(&self) -> Result<Vec<Paragraph>, EditError> {
        let mut paragraphs = Vec::new();
        let mut parents: Vec<(u16, usize)> = Vec::new();
        for (index, record) in self.records.iter().enumerate() {
            while parents
                .last()
                .is_some_and(|&(level, _)| level >= record.level)
            {
                parents.pop();
            }
            if record.tag == T_PARA_HEADER {
                parents.push((record.level, paragraphs.len()));
                paragraphs.push(Paragraph {
                    header: index,
                    children: Vec::new(),
                });
            } else if let Some(&(level, parent)) = parents.last() {
                if record.level == level + 1 {
                    paragraphs[parent].children.push(index);
                }
            }
        }
        if paragraphs.is_empty() {
            return Err(EditError::Corrupt);
        }
        Ok(paragraphs)
    }

    fn text(&self, paragraph: &Paragraph) -> Result<Text, EditError> {
        let mut text = None;
        let mut boundaries = Vec::new();
        for &index in &paragraph.children {
            let record = &self.records[index];
            let data = &self.data[record.data.clone()];
            match record.tag {
                T_PARA_TEXT if text.is_some() => return Err(EditError::Corrupt),
                T_PARA_TEXT => text = Some(data),
                T_PARA_CHAR_SHAPE => {
                    boundaries.extend(
                        data.as_chunks::<8>()
                            .0
                            .iter()
                            .map(|entry| BinReader::new(entry).u32() as usize),
                    );
                }
                _ => {}
            }
        }
        Text::decode(text.unwrap_or_default(), boundaries)
    }

    fn replace(
        mut self,
        paragraph: Paragraph,
        range: Range<usize>,
        replacement: &str,
        compressed: bool,
    ) -> Result<Vec<u8>, EditError> {
        let new_u16: Vec<_> = replacement.encode_utf16().collect();
        let delta = new_u16.len() as isize - range.len() as isize;
        let header = &mut self.data[self.records[paragraph.header].data.clone()];
        if header.len() >= 4 {
            let original = BinReader::new(header).u32();
            let count = shifted(original & 0x7fff_ffff, delta)?;
            if count > 0x7fff_ffff {
                return Err(EditError::Corrupt);
            }
            header[..4].copy_from_slice(&((original & 0x8000_0000) | count).to_le_bytes());
        }
        if header.len() >= 18 {
            header[16..18].fill(0);
        }

        let mut output = Vec::with_capacity(self.data.len());
        let mut cursor = 0;
        for index in paragraph.children {
            let record = &self.records[index];
            match record.tag {
                T_PARA_CHAR_SHAPE => {
                    for entry in self.data[record.data.clone()].as_chunks_mut::<8>().0 {
                        let start = BinReader::new(entry).u32();
                        if start as usize > range.start {
                            entry[..4].copy_from_slice(&shifted(start, delta)?.to_le_bytes());
                        }
                    }
                }
                T_PARA_RANGE_TAG => {
                    for entry in self.data[record.data.clone()].as_chunks_mut::<12>().0 {
                        for offset in entry[..8].as_chunks_mut::<4>().0 {
                            let pos = u32::from_le_bytes(*offset);
                            let mapped = map_range_offset(pos, &range, new_u16.len(), delta)?;
                            *offset = mapped.to_le_bytes();
                        }
                    }
                }
                T_PARA_TEXT | T_PARA_LINE_SEG => {
                    output.extend_from_slice(&self.data[cursor..record.start]);
                    cursor = record.data.end;
                    if record.tag == T_PARA_TEXT {
                        let old = &self.data[record.data.clone()];
                        let length = old.len() / 2 - range.len() + new_u16.len();
                        let size = u32::try_from(length * 2).map_err(|_| EditError::Corrupt)?;
                        write_header(&mut output, record.tag, record.level, size);
                        output.extend_from_slice(&old[..range.start * 2]);
                        output.extend(new_u16.iter().flat_map(|unit| unit.to_le_bytes()));
                        output.extend_from_slice(&old[range.end * 2..]);
                    }
                }
                _ => {}
            }
        }
        output.extend_from_slice(&self.data[cursor..]);
        if compressed {
            let mut encoder = DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            encoder
                .write_all(&output)
                .map_err(|error| EditError::Write(error.to_string()))?;
            output = encoder
                .finish()
                .map_err(|error| EditError::Write(error.to_string()))?;
            output.extend_from_slice(&self.trailer);
        }
        Ok(output)
    }
}

fn map_range_offset(
    pos: u32,
    range: &Range<usize>,
    new_len: usize,
    delta: isize,
) -> Result<u32, EditError> {
    if pos as usize <= range.start {
        Ok(pos)
    } else if pos as usize >= range.end {
        shifted(pos, delta)
    } else {
        u32::try_from(range.start + new_len).map_err(|_| EditError::Corrupt)
    }
}

fn shifted(value: u32, delta: isize) -> Result<u32, EditError> {
    (value as usize)
        .checked_add_signed(delta)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or(EditError::Corrupt)
}

fn write_header(output: &mut Vec<u8>, tag: u16, level: u16, size: u32) {
    let word = u32::from(tag) | (u32::from(level) << 10) | (size.min(EXTENDED_SIZE) << 20);
    output.extend(word.to_le_bytes());
    if size >= EXTENDED_SIZE {
        output.extend(size.to_le_bytes());
    }
}

#[derive(Default)]
struct Text {
    content: String,
    units: Vec<Unit>,
}

struct Unit {
    wchar: usize,
    bytes: Range<usize>,
}

impl Text {
    fn decode(data: &[u8], mut boundaries: Vec<usize>) -> Result<Self, EditError> {
        let (words, remainder) = data.as_chunks::<2>();
        if !remainder.is_empty() {
            return Err(EditError::Corrupt);
        }
        boundaries.retain(|&offset| offset < words.len());
        boundaries.sort_unstable();
        let mut text = Self::default();
        let mut cursor = 0;
        for end in boundaries.into_iter().chain([words.len()]) {
            let mut start = cursor;
            while cursor < end {
                let code = u16::from_le_bytes(words[cursor]);
                let width = match code {
                    1..=9 | 11 | 12 | 14..=23 => 8,
                    0 | 10 | 13 | 25..=29 => 1,
                    _ => {
                        cursor += 1;
                        continue;
                    }
                };
                text.push(start, &words[start..cursor])?;
                if matches!(code, 9 | 10) {
                    text.content.push(char::from(code as u8));
                }
                cursor += width;
                if cursor > words.len() {
                    return Err(EditError::Corrupt);
                }
                start = cursor;
            }
            text.push(start, &words[start..cursor])?;
        }
        Ok(text)
    }

    fn spans(&self, needle: &str) -> bool {
        if needle.contains(['\t', '\n']) {
            return self.content.contains(needle);
        }
        if self.units.len() < 2 {
            return false;
        }
        let joined;
        let content = if self.content.contains(['\t', '\n']) {
            joined = self.content.replace(['\t', '\n'], "");
            &joined
        } else {
            &self.content
        };
        let mut units = self.units.iter();
        let mut end = 0;
        let mut cursor = 0;
        while let Some(offset) = content[cursor..].find(needle) {
            let start = cursor + offset;
            while end <= start {
                let Some(unit) = units.next() else {
                    return false;
                };
                end += unit.bytes.len();
            }
            if start + needle.len() > end {
                return true;
            }
            cursor = content.ceil_char_boundary(end - needle.len() + 1);
        }
        false
    }

    fn push(&mut self, wchar: usize, words: &[[u8; 2]]) -> Result<(), EditError> {
        if words.is_empty() {
            return Ok(());
        }
        let start = self.content.len();
        let codes = words.iter().map(|word| match u16::from_le_bytes(*word) {
            24 => u16::from(b'-'),
            30 => NO_BREAK_SPACE as u16,
            31 => FIXED_SPACE as u16,
            code => code,
        });
        for ch in char::decode_utf16(codes) {
            self.content.push(ch.map_err(|_| EditError::Corrupt)?);
        }
        self.units.push(Unit {
            wchar,
            bytes: start..self.content.len(),
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::{T_CTRL_HEADER, T_DOCUMENT_PROPERTIES, T_LIST_HEADER, T_TABLE};
    use crate::tests::{deflate, file_header, record, unfinished_deflate};
    use hwp_model::{Document, RunItem};

    const BODY: &str = "BodyText/Section0";

    fn words(values: &[u32]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    fn utf16(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    fn paragraph(level: u16, text: &str, shapes: &[u32]) -> Vec<u8> {
        let data = utf16(&format!("{text}\r"));
        let mut header = [0; 22];
        header[..4].copy_from_slice(&(0x8000_0000 | (data.len() / 2) as u32).to_le_bytes());
        header[12..14].copy_from_slice(&((shapes.len() / 2) as u16).to_le_bytes());
        header[16..18].copy_from_slice(&1u16.to_le_bytes());
        header[18..22].copy_from_slice(&[7, 2, 3, 9]);
        [
            record(T_PARA_HEADER, level, &header),
            record(T_PARA_TEXT, level + 1, &data),
            record(T_PARA_CHAR_SHAPE, level + 1, &words(shapes)),
            record(T_PARA_LINE_SEG, level + 1, &[0; 36]),
        ]
        .concat()
    }

    fn package(flags: u32, info: &[u8], sections: &[&[u8]]) -> Vec<u8> {
        let header = file_header(b"HWP Document File", 0x0500_0500, flags);
        let encode = |data: &[u8]| {
            if flags & 1 != 0 {
                deflate(data)
            } else {
                data.to_vec()
            }
        };
        let mut streams = vec![
            ("FileHeader".into(), header.to_vec()),
            (DOC_INFO.into(), encode(info)),
            ("BinData/BIN0001.dat".into(), vec![0x91; 4250]),
            ("Scripts/DefaultJScript".into(), vec![42; 127]),
            ("\u{5}HwpSummaryInformation".into(), vec![63; 52]),
            ("PrvText".into(), utf16("old")),
            ("PrvImage".into(), vec![7; 12]),
        ];
        for (index, data) in sections.iter().enumerate() {
            streams.push((format!("{BODY_TEXT_PREFIX}{index}"), encode(data)));
        }
        container::write_standard(&streams).expect("package")
    }

    fn sample(text: &str) -> Vec<u8> {
        package(0, &[], &[&paragraph(0, text, &[0, 1])])
    }

    fn stream(bytes: &[u8], name: &str) -> Vec<u8> {
        let mut file = container::open(bytes).expect("CFB");
        let streams = collect_streams(&file, bytes.len());
        read_stream(&mut file, &streams, name).expect("stream")
    }

    fn parsed(bytes: &[u8]) -> Document {
        let parsed = crate::parse(bytes, &ParseOptions::default()).expect("parse");
        assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
        parsed.document
    }

    #[test]
    fn compressed_and_plain_edits_preserve_other_streams_and_drop_previews() {
        let mut info = [0; 26];
        info[..2].copy_from_slice(&2u16.to_le_bytes());
        let info = record(T_DOCUMENT_PROPERTIES, 0, &info);
        for flags in [0, 1] {
            let bytes = package(
                flags,
                &info,
                &[
                    &paragraph(0, "담당 old 선생님", &[0, 7]),
                    &paragraph(0, "다른 구역", &[0, 5]),
                ],
            );
            let edited = replace_text(&bytes, "old", "한글😀\nABC", None).unwrap();
            let document = parsed(&edited);
            let first = &document.sections[0].paragraphs[0];
            assert!(first.line_segs.is_empty());
            assert_eq!(
                first.runs[0].items,
                [
                    RunItem::Text("담당 한글😀".into()),
                    RunItem::LineBreak,
                    RunItem::Text("ABC 선생님".into())
                ]
            );
            assert_eq!(document.sections[1].paragraphs[0].line_segs.len(), 1);
            for name in [
                "FileHeader",
                DOC_INFO,
                "BinData/BIN0001.dat",
                "Scripts/DefaultJScript",
                "\u{5}HwpSummaryInformation",
                "BodyText/Section1",
            ] {
                assert_eq!(stream(&edited, name), stream(&bytes, name), "{name}");
            }
            let file = container::open(&edited).unwrap();
            assert!(!file.is_stream("/PrvText"));
            assert!(!file.is_stream("/PrvImage"));
            let shorter = replace_text(&edited, "한글😀", "K", None).unwrap();
            let shorter = replace_text(&shorter, "ABC", "김", None).unwrap();
            assert_eq!(
                parsed(&shorter).sections[0].paragraphs[0].runs[0].items,
                [
                    RunItem::Text("담당 K".into()),
                    RunItem::LineBreak,
                    RunItem::Text("김 선생님".into())
                ]
            );
        }
    }

    #[test]
    fn utf16_offsets_shift_shapes_and_range_tags_without_changing_ids() {
        let mut body = paragraph(0, "😀가나BC다", &[0, 7, 4, 19]);
        body.extend(record(
            T_PARA_RANGE_TAG,
            1,
            &words(&[0, 2, 11, 2, 4, 12, 4, 7, 13]),
        ));
        let bytes = package(0, &[], &[&body]);
        assert_eq!(find_text(&bytes, "나B"), Err(EditError::SpansRuns));
        assert_eq!(
            replace_text(&bytes, "나B", "x", Some(1)),
            Err(EditError::SpansRuns)
        );
        let edited = replace_text(&bytes, "가나", "길게😀", None).unwrap();
        let document = parsed(&edited);
        let para = &document.sections[0].paragraphs[0];
        assert_eq!(para.runs.len(), 2);
        assert_eq!(para.runs[0].char_pr_id, 7);
        assert_eq!(para.runs[0].items, [RunItem::Text("😀길게😀".into())]);
        assert_eq!(para.runs[1].char_pr_id, 19);
        assert_eq!(para.runs[1].items, [RunItem::Text("BC다".into())]);
        let ranges: Vec<_> = para
            .range_tags
            .iter()
            .map(|r| (r.start, r.end, r.tag))
            .collect();
        assert_eq!(ranges, [(0, 2, 11), (2, 6, 12), (6, 9, 13)]);
        let raw = stream(&edited, BODY);
        assert_eq!(&raw[4..8], &0x8000_000au32.to_le_bytes());
        assert_eq!(&raw[16..18], &body[16..18]);
        assert_eq!(&raw[20..22], &[0; 2]);
        assert_eq!(&raw[22..26], &body[22..26]);
        let shortened = replace_text(&edited, "길게😀", "", None).unwrap();
        let shortened = parsed(&shortened);
        let runs = &shortened.sections[0].paragraphs[0].runs;
        assert_eq!(runs[0].items, [RunItem::Text("😀".into())]);
        assert_eq!(runs[1].char_pr_id, 19);
        assert_eq!(runs[1].items, [RunItem::Text("BC다".into())]);
    }

    #[test]
    fn identical_replacement_preserves_interior_range_tags() {
        let mut body = paragraph(0, "abcdef", &[0, 7]);
        body.extend(record(T_PARA_RANGE_TAG, 1, &words(&[2, 4, 11])));
        let bytes = package(0, &[], &[&body]);
        let edited = replace_text(&bytes, "abcdef", "abcdef", None).unwrap();
        let document = parsed(&edited);
        let tag = &document.sections[0].paragraphs[0].range_tags[0];
        assert_eq!((tag.start, tag.end, tag.tag), (2, 4, 11));
        assert_eq!(edited, bytes);
        assert_eq!(
            replace_text(&bytes, "abcdef", "abcdef", Some(2)),
            Err(EditError::OccurrenceOutOfRange {
                occurrence: 2,
                count: 1
            })
        );
    }

    #[test]
    fn shortening_clamps_interior_range_tag_offsets_to_the_replacement_end() {
        let mut body = paragraph(0, "abcdefg", &[0, 7]);
        body.extend(record(T_PARA_RANGE_TAG, 1, &words(&[3, 5, 11])));
        let bytes = package(0, &[], &[&body]);

        for (search, replacement, new_end) in [("abcdef", "", 0), ("cdef", "😀", 4)] {
            let edited = replace_text(&bytes, search, replacement, None).unwrap();
            let document = parsed(&edited);
            let tag = &document.sections[0].paragraphs[0].range_tags[0];
            assert!(tag.start <= tag.end);
            assert_eq!((tag.start, tag.end, tag.tag), (new_end, new_end, 11));
        }
    }

    #[test]
    fn only_the_selected_table_cell_loses_its_line_segments() {
        let mut body = paragraph(0, "\u{b}hidden\u{b}", &[0, 1]);
        let mut control = [0; 46];
        control[..4].copy_from_slice(&u32::from_be_bytes(*b"tbl ").to_le_bytes());
        body.extend(record(T_CTRL_HEADER, 1, &control));
        let mut table = [0; 24];
        table[4..8].copy_from_slice(&[1, 0, 2, 0]);
        body.extend(record(T_TABLE, 2, &table));
        for (col, text) in [(0, "첫째"), (1, "둘째")] {
            let mut list = [0; 34];
            list[0] = 1;
            list[8..16].copy_from_slice(&[col, 0, 0, 0, 1, 0, 1, 0]);
            body.extend(record(T_LIST_HEADER, 2, &list));
            body.extend(paragraph(3, text, &[0, 23]));
        }
        let bytes = package(1, &[], &[&body]);
        assert_eq!(find_text(&bytes, "hidden"), Err(EditError::NotFound));
        let mut expected = parsed(&bytes);
        let RunItem::Table(table) = &mut expected.sections[0].paragraphs[0].runs[0].items[0] else {
            panic!("expected table");
        };
        assert_eq!((table.rows, table.cols, table.cells.len()), (1, 2, 2));
        let chosen = &mut table.cells[0].paragraphs[0];
        chosen.line_segs.clear();
        chosen.runs[0].items = vec![RunItem::Text("첫째 수정".into())];
        let edited = replace_text(&bytes, "첫째", "첫째 수정", None).unwrap();
        assert_eq!(parsed(&edited), expected);
    }

    #[test]
    fn occurrences_are_one_based_in_document_order_with_bounded_context() {
        let prefix = "0😀12345678901";
        let suffix = "abcdefghijk한끝";
        let body = paragraph(
            0,
            &format!("{prefix}가나{suffix}가나 마지막 문장은 길어집니다"),
            &[0, 2],
        );
        let bytes = package(0, &[], &[&body, &paragraph(0, "가나", &[0, 1])]);
        let found = find_text(&bytes, "가나").unwrap();
        assert_eq!(found.total, 3);
        assert_eq!(found.matches.len(), 3);
        assert_eq!(found.matches[0].before, "😀12345678901");
        assert_eq!(found.matches[0].after, "abcdefghijk한");
        assert_eq!(found.matches[0].paragraph.chars().count(), 40);
        assert_eq!(found.matches[1].occurrence, 2);
        assert_eq!(found.matches[2].section, 1);
        assert_eq!(found.matches[2].occurrence, 3);
        assert_eq!(
            replace_text(&bytes, "가나", "둘째", None),
            Err(EditError::Ambiguous { count: 3 })
        );
        for occurrence in [0, 4] {
            assert_eq!(
                replace_text(&bytes, "가나", "둘째", Some(occurrence)),
                Err(EditError::OccurrenceOutOfRange {
                    occurrence,
                    count: 3
                })
            );
        }
        let edited = replace_text(&bytes, "가나", "둘째", Some(2)).unwrap();
        assert_eq!(
            parsed(&edited).sections[0].paragraphs[0].runs[0].items,
            [RunItem::Text(format!(
                "{prefix}가나{suffix}둘째 마지막 문장은 길어집니다"
            ))]
        );
        assert_eq!(find_text(&edited, "가나").unwrap().total, 2);
    }

    #[test]
    fn a_safe_hit_alongside_a_split_hit_needs_explicit_selection() {
        let split = paragraph(0, "AB", &[0, 4, 1, 4]);
        let body = [split.clone(), paragraph(0, "AB", &[0, 6])].concat();
        let bytes = package(0, &[], &[&body]);
        let found = find_text(&bytes, "AB").unwrap();
        assert_eq!(found.total, 1);
        assert_eq!(found.matches[0].paragraph, "AB");
        assert_eq!(
            replace_text(&bytes, "AB", "CD", None),
            Err(EditError::AlsoSpansRuns)
        );
        let edited = replace_text(&bytes, "AB", "CD", Some(1)).unwrap();
        assert!(stream(&edited, BODY).starts_with(&split));
        assert_eq!(find_text(&edited, "AB"), Err(EditError::SpansRuns));
        assert_eq!(find_text(&edited, "CD").unwrap().total, 1);
        let overlapping = package(0, &[], &[&paragraph(0, "가가가", &[0, 2, 2, 3])]);
        assert_eq!(
            replace_text(&overlapping, "가가", "나", None).map(drop),
            Err(EditError::AlsoSpansRuns)
        );
    }

    #[test]
    fn literal_breaks_and_tabs_cannot_be_replaced_as_part_of_a_text_unit() {
        let bytes = sample("첫\n줄\u{9}SECRET\u{9}끝");
        for needle in ["첫줄", "첫\n줄", "줄끝", "줄\t끝"] {
            assert_eq!(
                find_text(&bytes, needle),
                Err(EditError::SpansRuns),
                "{needle:?}"
            );
            assert_eq!(
                replace_text(&bytes, needle, "x", None).map(drop),
                Err(EditError::SpansRuns)
            );
        }
    }

    #[test]
    fn compressed_trailer_and_opaque_record_bytes_survive_a_rewrite() {
        let mut body = paragraph(0, "old", &[0, 3]);
        let mut opaque = words(&[0xfff0_07fe, 4]);
        opaque.extend([0x17, 0x23, 0x48, 0x99]);
        body.extend(&opaque);
        let trailer = [0xde, 0xad, 0xbe, 0xef];
        let mut raw = deflate(&body);
        raw.extend(trailer);
        let bytes = container::write_standard(&[
            (
                "FileHeader".into(),
                file_header(b"HWP Document File", 0x0500_0500, 1).to_vec(),
            ),
            (DOC_INFO.into(), deflate(&[])),
            (BODY.into(), raw),
        ])
        .unwrap();
        let edited = replace_text(&bytes, "old", "changed", None).unwrap();
        let raw = stream(&edited, BODY);
        assert!(raw.ends_with(&trailer));
        let inflated = crate::inflate_raw_limit(&raw, crate::MAX_INFLATE);
        assert!(inflated.data.ends_with(&opaque));
        assert_eq!(
            parsed(&edited).sections[0].paragraphs[0].runs[0].items,
            [RunItem::Text("changed".into())]
        );
    }

    #[test]
    fn controls_are_opaque_and_printable_special_codes_stay_in_the_unit() {
        for code in (0..=23).chain(25..=29) {
            let ch = char::from_u32(code).unwrap();
            let control = match code {
                0 | 10 | 13 | 25..=29 => ch.to_string(),
                _ => format!("{ch}SECRET{ch}"),
            };
            let bytes = sample(&format!("왼{control}가\u{18}\u{1e}\u{1f}끝"));
            assert_eq!(find_text(&bytes, "SECRET"), Err(EditError::NotFound));
            assert_eq!(
                find_text(&bytes, "왼가"),
                Err(EditError::SpansRuns),
                "{code}"
            );
            let needle = format!("가-{NO_BREAK_SPACE}{FIXED_SPACE}");
            let found = find_text(&bytes, &needle).unwrap();
            assert_eq!(found.matches[0].before, "");
            assert_eq!(found.matches[0].after, "끝");
            let edited = replace_text(&bytes, &needle, "오른", None).unwrap();
            let raw = stream(&edited, BODY);
            let expected = utf16(&format!("왼{control}오른끝\r"));
            assert_eq!(&raw[30..30 + expected.len()], expected);
        }
    }

    #[test]
    fn text_can_grow_past_the_extended_header_threshold_and_shrink_again() {
        let mut body = paragraph(0, "x", &[0, 3]);
        let opaque = record(999, 1, &[0xa2, 0xff, 0x33]);
        body.extend(&opaque);
        let bytes = package(0, &[], &[&body]);
        let long = "가".repeat(2047);
        let edited = replace_text(&bytes, "x", &long, None).unwrap();
        let raw = stream(&edited, BODY);
        assert_eq!(&raw[26..34], &words(&[0xfff0_0443, 4096]));
        assert!(raw.ends_with(&opaque));
        assert_eq!(
            parsed(&edited).sections[0].paragraphs[0].runs[0].items,
            [RunItem::Text(long.clone())]
        );
        let short = replace_text(&edited, &long, "y", None).unwrap();
        let raw = stream(&short, BODY);
        assert_eq!(&raw[26..30], &words(&[0x0040_0443]));
        assert!(raw.ends_with(&opaque));
        assert_eq!(
            parsed(&short).sections[0].paragraphs[0].runs[0].items,
            [RunItem::Text("y".into())]
        );
    }

    fn refuses(bytes: &[u8], error: EditError) {
        assert_eq!(find_text(bytes, "abc"), Err(error.clone()));
        assert_eq!(replace_text(bytes, "abc", "x", None), Err(error));
    }

    #[test]
    fn invalid_input_and_protected_or_tracked_documents_are_refused() {
        let body = paragraph(0, "abc", &[0, 3]);
        let bytes = package(0, &[], &[&body]);
        for flags in [2, 0x10, 0x100, 0x400] {
            refuses(&package(flags, &[], &[&body]), EditError::Encrypted);
        }
        refuses(&package(4, &[], &[&body]), EditError::Distribution);
        let tracked = record(T_TRACK_CHANGE_CONTENT, 2, &[1, 2, 3]);
        refuses(&package(1, &tracked, &[&body]), EditError::TrackedChanges);
        refuses(b"not a compound file", EditError::NotHwp5);
        let foreign = file_header(b"HWP Document File", 0x0600_0000, 0);
        refuses(
            &container::write_standard(&[("FileHeader".into(), foreign.to_vec())]).unwrap(),
            EditError::NotHwp5,
        );
        assert_eq!(find_text(&bytes, ""), Err(EditError::EmptySearch));
        assert_eq!(
            replace_text(&bytes, "", "x", None),
            Err(EditError::EmptySearch)
        );
        for bad in ["\0", "a\tb", "\r", "\u{1f}", "\u{7f}"] {
            assert_eq!(
                replace_text(&bytes, "abc", bad, None),
                Err(EditError::InvalidReplacement)
            );
        }
        refuses(&sample("other"), EditError::NotFound);
    }

    #[test]
    fn corrupt_later_sections_block_an_otherwise_valid_edit() {
        let body = paragraph(0, "abc", &[0, 3]);
        for damaged in [
            vec![0xff; 4],
            body[..body.len() - 1].to_vec(),
            paragraph(0, "\u{9}", &[0, 1]),
            [
                record(T_PARA_HEADER, 0, &[0; 22]),
                record(T_PARA_TEXT, 1, &[1]),
            ]
            .concat(),
        ] {
            refuses(&package(0, &[], &[&body, &damaged]), EditError::Corrupt);
        }
        for damaged in [vec![0xff; 8], unfinished_deflate(&body)] {
            let bytes = container::write_standard(&[
                (
                    "FileHeader".into(),
                    file_header(b"HWP Document File", 0x0500_0500, 1).to_vec(),
                ),
                (DOC_INFO.into(), deflate(&[])),
                (BODY.into(), deflate(&body)),
                ("BodyText/Section1".into(), damaged),
            ])
            .unwrap();
            refuses(&bytes, EditError::Corrupt);
        }
    }

    #[test]
    fn counts_and_positions_cannot_wrap() {
        for (count, replacement) in [(0u32, ""), (u32::MAX, "longer")] {
            let mut body = paragraph(0, "abc", &[0, 2]);
            body[4..8].copy_from_slice(&count.to_le_bytes());
            let bytes = package(0, &[], &[&body]);
            assert_eq!(
                replace_text(&bytes, "abc", replacement, None),
                Err(EditError::Corrupt)
            );
        }
        let body = paragraph(0, "abc", &[0, 2, u32::MAX, 3]);
        let bytes = package(0, &[], &[&body]);
        assert_eq!(
            replace_text(&bytes, "abc", "longer", None),
            Err(EditError::Corrupt)
        );
    }
}

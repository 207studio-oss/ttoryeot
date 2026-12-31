#![forbid(unsafe_code)]

mod columns;
pub mod container;
pub mod control;
mod distribute;
pub mod docinfo;
pub mod edit;
pub mod file_header;
pub mod numbering;
mod page_border_fill;
pub mod para;
mod password;
pub mod reader;
pub mod record;
pub mod shape;
mod summary;
pub mod table;
pub mod tags;

use std::cell::{Cell, RefCell};
use std::collections::btree_map::Entry;
use std::collections::BTreeMap;
use std::io::Read;
use std::ops::ControlFlow;
use std::sync::Arc;

use cfb::CompoundFile;
use flate2::{Decompress, FlushDecompress, Status};

use hwp_model::info::DocumentInfo;
use hwp_model::model::{Blob, BlobKind, Document, Section};
use hwp_model::report::{Fatal, Warning, WarningKind};
use hwp_model::{ParseOptions, Parsed};

use file_header::FileHeader;
use reader::BinReader;
use record::{Record, RecordHeader, MAX_RECORDS};
use tags::{T_DOCUMENT_PROPERTIES, T_ID_MAPPINGS, T_PARA_HEADER};

const DOC_INFO: &str = "DocInfo";
const BODY_TEXT_PREFIX: &str = "BodyText/Section";
const VIEW_TEXT_PREFIX: &str = "ViewText/Section";
const MAX_RUN_ITEMS: usize = (512 << 20) / size_of::<hwp_model::model::RunItem>();

struct StreamSet {
    lengths: BTreeMap<String, u64>,
    cipher: Option<password::PasswordCipher>,
    read_budget: ByteBudget,
    inflate_budget: ByteBudget,
    record_budget: Cell<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StreamIntegrity {
    Ok,
    ChecksumMismatch,
    Truncated { len: usize, block: usize },
}

struct ReadStream {
    data: Vec<u8>,
    size_mismatch: bool,
    integrity: StreamIntegrity,
}

impl StreamSet {
    fn read<R: Read + std::io::Seek>(
        &self,
        file: &mut CompoundFile<R>,
        name: &str,
    ) -> Result<Option<ReadStream>, Fatal> {
        let Some(&expected) = self.lengths.get(name) else {
            return Ok(None);
        };
        self.read_sized(file, name, expected)
    }

    fn read_sized<R: Read + std::io::Seek>(
        &self,
        file: &mut CompoundFile<R>,
        name: &str,
        expected: u64,
    ) -> Result<Option<ReadStream>, Fatal> {
        let Ok(mut stream) = file.open_stream(format!("/{name}")) else {
            return Ok(None);
        };
        let capacity = expected.min(self.read_budget.remaining.get());
        let mut data = Vec::with_capacity(usize::try_from(capacity).unwrap_or(0));
        let read_failed = stream.read_to_end(&mut data).is_err();
        if !self.read_budget.charge(data.len()) {
            return Err(Fatal::CorruptDocument(
                "streams hold more bytes than the container; sector chains are shared".to_string(),
            ));
        }
        if read_failed && data.is_empty() {
            return Ok(None);
        }
        let stored_len = data.len() as u64;
        let mut integrity = StreamIntegrity::Ok;
        if let Some(cipher) = &self.cipher {
            if password::protected_stream(name) {
                match cipher.decrypt(&mut data) {
                    Ok(password::FooterIntegrity::Verified | password::FooterIntegrity::Absent) => {
                    }
                    Ok(password::FooterIntegrity::Mismatch) => {
                        integrity = StreamIntegrity::ChecksumMismatch;
                    }
                    Err(password::StreamError::Truncated { len, block }) => {
                        integrity = StreamIntegrity::Truncated { len, block };
                        data.clear();
                    }
                }
            }
        }
        Ok(Some(ReadStream {
            data,
            size_mismatch: stored_len != expected,
            integrity,
        }))
    }

    fn compact_trailer_mismatch(&self, raw: &[u8], inflated: &Inflated) -> Option<&'static str> {
        let block = self.cipher.as_ref()?.block_size();
        if inflated.outcome == (InflateOutcome::Failed { after: 0 }) {
            return None;
        }
        match password::validate_compact_trailer(raw, inflated.consumed, &inflated.data, block) {
            password::CompactTrailer::Mismatch(reason) => Some(reason),
            _ => None,
        }
    }
}

fn warn_stream_integrity(
    name: &str,
    section: Option<u32>,
    integrity: StreamIntegrity,
    warnings: &mut Vec<Warning>,
) {
    let detail = match integrity {
        StreamIntegrity::Ok => return,
        StreamIntegrity::ChecksumMismatch => {
            format!("{name} footer CRC32 does not match the decrypted payload")
        }
        StreamIntegrity::Truncated { len, block } => {
            format!("{name} is {len} bytes, not a whole {block}-byte cipher block (truncated)")
        }
    };
    warnings.push(Warning::new(
        WarningKind::StreamChecksumMismatch,
        section,
        detail,
    ));
}

pub fn parse(bytes: &[u8], options: &ParseOptions) -> Result<Parsed, Fatal> {
    let mut file = container::open(bytes)?;
    let mut streams = collect_streams(&file, bytes.len());
    let header = FileHeader::read(&mut file, &streams)?;
    let mut password_retry_aes: Option<&str> = None;
    if header.needs_password()? {
        let version = header.encrypt_version.unwrap_or(0);
        if !password::supported_version(version) {
            return Err(Fatal::UnsupportedEncryption(format!(
                "HWP5 EncryptVersion {version} is not supported (supported: 0/2 DES, 4 AES)"
            )));
        }
        let supplied = options
            .password
            .as_deref()
            .ok_or(Fatal::PasswordProtected)?;
        if version == 0 {
            password_retry_aes = Some(supplied);
        }
        streams.cipher = Some(
            password::PasswordCipher::new(supplied, version)
                .expect("supported version constructs a cipher"),
        );
    }
    let compressed = header.compressed;
    let mut warnings = Vec::new();
    let mut distributed = header.distribution;
    if distributed && collect_section_streams(&streams, VIEW_TEXT_PREFIX).is_empty() {
        distributed = false;
        warnings.push(Warning::new(
            WarningKind::SectionMissing,
            None,
            "distribution document has no ViewText; reading BodyText",
        ));
    }
    let section_prefix = if distributed {
        VIEW_TEXT_PREFIX
    } else {
        BODY_TEXT_PREFIX
    };
    let section_streams = collect_section_streams(&streams, section_prefix);
    if section_streams.is_empty() {
        return Err(Fatal::NoReadableSection);
    }

    warn_section_gaps(&section_streams, section_prefix, &mut warnings);
    let warnings_before_doc_info = warnings.len();
    let doc_info = read_doc_info(&mut file, &streams, compressed, &mut warnings)?;
    let mut records = doc_info.records(&streams.record_budget, &mut warnings);
    let valid_doc_info = |records: &[Record<&[u8]>]| {
        records.first().map(|record| record.tag) == Some(T_DOCUMENT_PROPERTIES)
            && record::roots(records).any(|record| record.tag == T_ID_MAPPINGS)
    };
    let retried;
    if streams.cipher.is_some() && !valid_doc_info(&records) {
        if let Some(supplied) = password_retry_aes {
            let mut retry_warnings = Vec::new();
            streams.cipher = Some(password::PasswordCipher::aes(supplied));
            if let Ok(info) = read_doc_info(&mut file, &streams, compressed, &mut retry_warnings) {
                retried = info;
                let candidate = retried.records(&streams.record_budget, &mut retry_warnings);
                if valid_doc_info(&candidate) {
                    warnings.truncate(warnings_before_doc_info);
                    warnings.extend(retry_warnings);
                    records = candidate;
                }
            }
        }
    }
    if streams.cipher.is_some() && !valid_doc_info(&records) {
        if matches!(doc_info, DocInfo::CipherTruncated) {
            return Err(Fatal::CorruptDocument(
                "DocInfo is not a whole DES block; the document is truncated".to_string(),
            ));
        }
        return Err(Fatal::WrongPassword);
    }
    check_document_properties(&records, section_streams.len(), &mut warnings);

    let mut document = Document {
        wchar_positions: true,
        ..Document::default()
    };
    let version = header.version;
    let bin_data =
        docinfo::parse_flat_doc_info(records.iter(), version, &mut document, &mut warnings);
    load_bin_data(
        &mut file,
        &streams,
        compressed,
        &bin_data,
        &mut document,
        &mut warnings,
    )?;
    let max_bin = bin_data.names.keys().next_back().copied().unwrap_or(0) as usize;
    let mut sections = Vec::new();
    let mut damaged = false;
    let mut state = control::ParseState::default()
        .with_max_bin(max_bin)
        .with_max_depth(options.max_depth);
    for (index, name) in &section_streams {
        let section = Some(*index);
        let Some(stream) = streams.read(&mut file, name)? else {
            warnings.push(Warning::new(
                WarningKind::SectionUnreadable,
                section,
                format!("{name} is unreadable"),
            ));
            continue;
        };
        let mut raw = stream.data;
        if stream.size_mismatch {
            warnings.push(Warning::new(
                WarningKind::StreamSizeMismatch,
                section,
                format!("{name} size does not match the directory"),
            ));
        }
        warn_stream_integrity(name, section, stream.integrity, &mut warnings);
        if matches!(stream.integrity, StreamIntegrity::Truncated { .. }) {
            damaged = true;
            continue;
        }
        if matches!(stream.integrity, StreamIntegrity::ChecksumMismatch) {
            damaged = true;
        }
        if distributed {
            match distribute::decrypt(&raw, section, &mut warnings) {
                Ok(data) => raw = data,
                Err(warning) => {
                    warnings.push(warning);
                    continue;
                }
            }
        }
        if compressed {
            let inflated = streams.inflate_budget.inflate(&raw);
            warn_inflate(
                name,
                section,
                WarningKind::SectionUnreadable,
                inflated.outcome,
                &mut warnings,
            );
            damaged |= matches!(inflated.outcome, InflateOutcome::Failed { .. });
            if inflated.outcome == (InflateOutcome::Failed { after: 0 }) {
                continue;
            }
            if let Some(reason) = streams.compact_trailer_mismatch(&raw, &inflated) {
                damaged = true;
                warnings.push(Warning::new(
                    WarningKind::StreamChecksumMismatch,
                    section,
                    format!("{name} legacy compact trailer {reason} does not match"),
                ));
            }
            raw = inflated.data;
        }
        let records = record::parse_within(&raw, section, &streams.record_budget, &mut warnings);
        let mut parsed = Section::default();
        state.start_section();
        for paragraph in records.iter().filter(|record| record.tag == T_PARA_HEADER) {
            let mut context = control::ParseContext::new(
                &document,
                &mut parsed,
                &mut state,
                section,
                &mut warnings,
            );
            let value = para::parse_paragraph_record(paragraph, &mut context);
            context.section.paragraphs.push(value);
        }
        sections.push(parsed);
    }
    if sections.is_empty() {
        if damaged {
            return Err(Fatal::CorruptDocument(
                "no section could be read and a stream failed its integrity check".to_string(),
            ));
        }
        return Err(Fatal::NoReadableSection);
    }

    document.sections = sections;
    let metadata = streams
        .read(&mut file, summary::SUMMARY_STREAM)?
        .map(|stream| summary::parse(&stream.data))
        .unwrap_or_default();
    let info = DocumentInfo {
        version: Some(format!(
            "{}.{}.{}.{}",
            version >> 24,
            (version >> 16) & 0xFF,
            (version >> 8) & 0xFF,
            version & 0xFF
        )),
        encrypted: streams.cipher.is_some(),
        distribution: header.distribution,
        metadata,
    };
    Ok(Parsed {
        document,
        warnings,
        info,
    })
}

fn collect_streams<R>(file: &CompoundFile<R>, container_len: usize) -> StreamSet {
    let mut lengths = BTreeMap::new();
    for entry in file.walk() {
        if !entry.is_stream() {
            continue;
        }
        let name = entry
            .path()
            .components()
            .filter_map(|component| match component {
                std::path::Component::Normal(name) => Some(name.to_string_lossy()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("/");
        lengths.insert(name, entry.len());
    }
    StreamSet {
        lengths,
        cipher: None,
        read_budget: ByteBudget::new(container_len as u64),
        inflate_budget: ByteBudget::new(MAX_TOTAL_INFLATE),
        record_budget: Cell::new(MAX_RECORDS),
    }
}

fn section_index(name: &str, prefix: &str) -> Option<u32> {
    let suffix = name.strip_prefix(prefix)?;
    if suffix.is_empty() || !suffix.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let index = suffix.parse::<u32>().ok()?;
    if format!("{prefix}{index}") == name {
        Some(index)
    } else {
        None
    }
}

fn collect_section_streams(streams: &StreamSet, prefix: &str) -> Vec<(u32, String)> {
    let mut sections: Vec<(u32, String)> = streams
        .lengths
        .keys()
        .filter_map(|name| section_index(name, prefix).map(|index| (index, name.clone())))
        .collect();
    sections.sort_by_key(|(index, _)| *index);
    sections
}

fn warn_section_gaps(sections: &[(u32, String)], prefix: &str, warnings: &mut Vec<Warning>) {
    let mut next = 0u32;
    for (index, _) in sections {
        if *index > next {
            let last = index.saturating_sub(1);
            let missing = u64::from(*index) - u64::from(next);
            warnings.push(Warning::new(
                WarningKind::SectionMissing,
                Some(next),
                format!("{prefix}{next}..{last} missing ({missing})"),
            ));
        }
        next = index.saturating_add(1);
    }
}

enum DocInfo {
    Data(Vec<u8>),
    Missing,
    CipherTruncated,
}

impl DocInfo {
    fn records(&self, budget: &Cell<usize>, warnings: &mut Vec<Warning>) -> Vec<Record<&[u8]>> {
        match self {
            Self::Data(data) => record::parse_flat(data, None, budget, warnings),
            Self::Missing | Self::CipherTruncated => Vec::new(),
        }
    }
}

fn read_doc_info<R: Read + std::io::Seek>(
    file: &mut CompoundFile<R>,
    streams: &StreamSet,
    compressed: bool,
    warnings: &mut Vec<Warning>,
) -> Result<DocInfo, Fatal> {
    let Some(stream) = streams.read(file, DOC_INFO)? else {
        warnings.push(Warning::new(
            WarningKind::DocInfoUnreadable,
            None,
            "DocInfo is unreadable",
        ));
        return Ok(DocInfo::Missing);
    };
    if stream.size_mismatch {
        warnings.push(Warning::new(
            WarningKind::StreamSizeMismatch,
            None,
            "DocInfo size does not match the directory",
        ));
    }
    warn_stream_integrity(DOC_INFO, None, stream.integrity, warnings);
    if matches!(stream.integrity, StreamIntegrity::Truncated { .. }) {
        return Ok(DocInfo::CipherTruncated);
    }
    let raw = stream.data;
    let mut data = if compressed {
        let inflated = streams.inflate_budget.inflate(&raw);
        warn_inflate(
            DOC_INFO,
            None,
            WarningKind::DocInfoUnreadable,
            inflated.outcome,
            warnings,
        );
        if let Some(reason) = streams.compact_trailer_mismatch(&raw, &inflated) {
            warnings.push(Warning::new(
                WarningKind::StreamChecksumMismatch,
                None,
                format!("DocInfo legacy compact trailer {reason} does not match"),
            ));
        }
        inflated.data
    } else {
        raw
    };
    if streams.cipher.is_some() {
        data = normalize_protected_doc_info(data);
    }
    Ok(DocInfo::Data(data))
}

fn normalize_protected_doc_info(data: Vec<u8>) -> Vec<u8> {
    const PREFIX: usize = 256;
    const PROTECTED_PROPERTIES_SIZE: usize = 282;
    let mut reader = BinReader::new(&data);
    let Ok(header) = RecordHeader::read(&mut reader) else {
        return data;
    };
    let start = reader.position();
    if header.tag != T_DOCUMENT_PROPERTIES
        || header.level != 0
        || header.size != PROTECTED_PROPERTIES_SIZE
        || reader.remaining() < PROTECTED_PROPERTIES_SIZE
    {
        return data;
    }
    let mut normalized = Vec::with_capacity(data.len() - PREFIX);
    normalized.extend_from_slice(&(u32::from(T_DOCUMENT_PROPERTIES) | (26 << 20)).to_le_bytes());
    normalized.extend_from_slice(&data[start + PREFIX..]);
    normalized
}

fn check_document_properties(
    records: &[Record<&[u8]>],
    section_count: usize,
    warnings: &mut Vec<Warning>,
) {
    let properties: Vec<_> = record::roots(records)
        .filter(|record| record.tag == T_DOCUMENT_PROPERTIES)
        .collect();
    if properties.len() > 1 {
        warnings.push(Warning::new(
            WarningKind::CountMismatch,
            None,
            format!("{} document property records", properties.len()),
        ));
    }
    let Some(properties) = properties.first() else {
        return;
    };
    if properties.data.len() < 2 {
        return;
    }
    let declared = usize::from(BinReader::new(properties.data).u16());
    if declared != section_count {
        warnings.push(Warning::new(
            WarningKind::CountMismatch,
            None,
            format!("document properties declare {declared} section(s), found {section_count}"),
        ));
    }
}

type BinContent = Option<(BlobKind, Arc<Vec<u8>>)>;

fn load_bin_data<R: Read + std::io::Seek>(
    file: &mut CompoundFile<R>,
    streams: &StreamSet,
    compressed: bool,
    bin_data: &docinfo::BinDataStreams,
    document: &mut Document,
    warnings: &mut Vec<Warning>,
) -> Result<(), Fatal> {
    let mut loaded: BTreeMap<(String, bool), BinContent> = BTreeMap::new();
    for (index, name) in &bin_data.names {
        let mode = bin_data.compression.get(index).copied().unwrap_or(0);
        let deflated = mode == 1 || (mode == 0 && compressed);
        let id = format!("bin{index}");
        let resolved = docinfo::bin_stream_entry(file, name);
        let name = resolved.as_ref().map_or(name.as_str(), cfb::Entry::name);
        let content = match loaded.entry((name.to_owned(), deflated)) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let stream = if let Some(bin) = &resolved {
                    streams.read_sized(file, &format!("BinData/{name}"), bin.len())?
                } else {
                    None
                };
                let ControlFlow::Continue(content) =
                    decode_bin_stream(stream, streams, name, deflated, &id, warnings)
                else {
                    warnings.push(Warning::new(
                        WarningKind::StreamSizeMismatch,
                        None,
                        format!(
                            "document byte budget is exhausted at BinData/{name}; remaining BinData is omitted"
                        ),
                    ));
                    break;
                };
                entry.insert(content)
            }
        };
        if let Some((kind, data)) = content {
            document.bins.push(Blob {
                id,
                kind: *kind,
                data: Arc::clone(data),
            });
        }
    }
    Ok(())
}

fn decode_bin_stream(
    stream: Option<ReadStream>,
    streams: &StreamSet,
    name: &str,
    deflated: bool,
    id: &str,
    warnings: &mut Vec<Warning>,
) -> ControlFlow<(), BinContent> {
    let path = format!("BinData/{name}");
    let Some(stream) = stream else {
        warnings.push(Warning::new(
            WarningKind::MissingBinData,
            None,
            format!("{path} is missing"),
        ));
        return ControlFlow::Continue(None);
    };
    if stream.size_mismatch {
        warnings.push(Warning::new(
            WarningKind::StreamSizeMismatch,
            None,
            format!("{path} size does not match the directory"),
        ));
    }
    warn_stream_integrity(&path, None, stream.integrity, warnings);
    if matches!(stream.integrity, StreamIntegrity::Truncated { .. }) {
        return ControlFlow::Continue(None);
    }
    let raw = stream.data;
    if !streams.inflate_budget.charge(raw.len()) {
        return ControlFlow::Break(());
    }
    let data = if deflated {
        let inflated = streams.inflate_budget.inflate(&raw);
        warn_inflate(
            &path,
            None,
            WarningKind::StreamSizeMismatch,
            inflated.outcome,
            warnings,
        );
        if !inflated.data.is_empty() {
            inflated.data
        } else if inflated.outcome == InflateOutcome::LimitReached {
            return ControlFlow::Break(());
        } else {
            raw
        }
    } else {
        raw
    };
    let mut data = data;
    data.shrink_to_fit();
    ControlFlow::Continue(Some(if hwp_model::model::is_font_file(name) {
        (BlobKind::Font, Arc::new(data))
    } else {
        (
            BlobKind::Picture,
            Arc::new(hwp_model::wmf::picture_data(data, name, id, warnings)),
        )
    }))
}

const INFLATE_CHUNK: usize = 32 * 1024;
const MAX_INFLATE: u64 = 512 * 1024 * 1024;
const MAX_TOTAL_INFLATE: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InflateOutcome {
    Complete,
    LimitReached,
    Failed { after: usize },
}

struct Inflated {
    data: Vec<u8>,
    consumed: usize,
    outcome: InflateOutcome,
}

fn warn_inflate(
    name: &str,
    section: Option<u32>,
    unreadable: WarningKind,
    outcome: InflateOutcome,
    warnings: &mut Vec<Warning>,
) {
    let (kind, detail) = match outcome {
        InflateOutcome::Complete => return,
        InflateOutcome::LimitReached => (
            WarningKind::StreamSizeMismatch,
            format!("{name} deflate output exceeds the per-stream or document limit; truncated"),
        ),
        InflateOutcome::Failed { after: 0 } => {
            (unreadable, format!("{name} deflate stream is unreadable"))
        }
        InflateOutcome::Failed { after } => (
            unreadable,
            format!("{name} deflate stream is broken after {after} byte(s)"),
        ),
    };
    warnings.push(Warning::new(kind, section, detail));
}

struct ByteBudget {
    remaining: Cell<u64>,
    inflater: RefCell<Option<Decompress>>,
}

impl ByteBudget {
    fn new(limit: u64) -> Self {
        Self {
            remaining: Cell::new(limit),
            inflater: RefCell::new(None),
        }
    }

    fn charge(&self, length: usize) -> bool {
        let Some(remaining) = self.remaining.get().checked_sub(length as u64) else {
            return false;
        };
        self.remaining.set(remaining);
        true
    }

    fn inflate(&self, raw: &[u8]) -> Inflated {
        let mut inflater = self.inflater.borrow_mut();
        let inflater = inflater.get_or_insert_with(|| Decompress::new(false));
        let inflated = inflate_with(inflater, raw, self.remaining.get().min(MAX_INFLATE));
        self.remaining.set(
            self.remaining
                .get()
                .saturating_sub(inflated.data.len() as u64),
        );
        inflated
    }
}

#[cfg(test)]
fn inflate_raw_limit(raw: &[u8], limit: u64) -> Inflated {
    inflate_with(&mut Decompress::new(false), raw, limit)
}

fn inflate_with(inflater: &mut Decompress, raw: &[u8], limit: u64) -> Inflated {
    inflater.reset(false);
    let max = usize::try_from(limit.saturating_add(1)).unwrap_or(usize::MAX);
    let mut data = Vec::new();
    let failed = loop {
        if data.len() == data.capacity() {
            let room = max - data.len().min(max);
            if room == 0 {
                break false;
            }
            data.reserve_exact(data.capacity().max(INFLATE_CHUNK).min(room));
        }
        let consumed = inflater.total_in() as usize;
        let produced = data.len();
        let input = &raw[consumed..];
        let flush = if input.is_empty() {
            FlushDecompress::Finish
        } else {
            FlushDecompress::None
        };
        match inflater.decompress_vec(input, &mut data, flush) {
            Ok(Status::StreamEnd) => break false,
            Ok(Status::Ok | Status::BufError) => {
                if input.is_empty() && data.len() == produced {
                    break true;
                }
                if inflater.total_in() as usize == consumed && data.len() == produced {
                    return inflate_corrupt(raw, limit);
                }
            }
            Err(_) => return inflate_corrupt(raw, limit),
        }
    };
    finish_inflate(data, inflater.total_in() as usize, failed, limit)
}

fn inflate_corrupt(raw: &[u8], limit: u64) -> Inflated {
    let mut decoder = flate2::read::DeflateDecoder::new(raw).take(limit.saturating_add(1));
    let mut data = Vec::new();
    let failed = decoder.read_to_end(&mut data).is_err();
    let consumed = decoder.get_ref().total_in() as usize;
    finish_inflate(data, consumed, failed, limit)
}

fn finish_inflate(mut data: Vec<u8>, consumed: usize, failed: bool, limit: u64) -> Inflated {
    let outcome = if data.len() as u64 > limit {
        data.truncate(limit as usize);
        InflateOutcome::LimitReached
    } else if failed {
        InflateOutcome::Failed { after: data.len() }
    } else {
        InflateOutcome::Complete
    };
    Inflated {
        data,
        consumed,
        outcome,
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write};
    use std::sync::Arc;

    use hwp_model::model::Document;
    use hwp_model::report::WarningKind;
    use hwp_model::ParseOptions;

    use super::file_header::{FileHeader, Protection};
    use super::numbering::numbering_raw;
    use super::tags::{T_BIN_DATA, T_CTRL_HEADER, T_PARA_HEADER, T_PARA_TEXT, T_TABLE};
    use super::{
        collect_streams, container, docinfo, inflate_raw_limit, load_bin_data, parse, ByteBudget,
        InflateOutcome,
    };

    pub(super) fn deflate(data: &[u8]) -> Vec<u8> {
        let mut encoder =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(data).expect("deflate input");
        encoder.finish().expect("finish deflate")
    }

    pub(super) fn unfinished_deflate(data: &[u8]) -> Vec<u8> {
        let mut encoder =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(data).expect("deflate input");
        encoder.flush().expect("sync flush");
        encoder.get_ref().clone()
    }

    pub(super) fn record(tag: u16, level: u16, data: &[u8]) -> Vec<u8> {
        let size = data.len() as u32;
        let mut bytes = (u32::from(tag) | (u32::from(level) << 10) | (size << 20))
            .to_le_bytes()
            .to_vec();
        bytes.extend_from_slice(data);
        bytes
    }

    pub(super) fn file_header(signature: &[u8], version: u32, flags: u32) -> [u8; 48] {
        let mut header = [0u8; 48];
        header[..signature.len()].copy_from_slice(signature);
        header[32..36].copy_from_slice(&version.to_le_bytes());
        header[36..40].copy_from_slice(&flags.to_le_bytes());
        header
    }

    fn hwp(compressed: bool, streams: &[(&str, &[u8])]) -> Vec<u8> {
        let header = file_header(b"HWP Document File", 0x0500_0500, u32::from(compressed));
        container_with(&header, streams)
    }

    fn container_with(header: &[u8], streams: &[(&str, &[u8])]) -> Vec<u8> {
        let mut file = cfb::CompoundFile::create(Cursor::new(Vec::new())).expect("container");
        file.create_storage("/BodyText").expect("storage");
        file.create_storage("/BinData").expect("storage");
        for (name, data) in std::iter::once(&("FileHeader", header)).chain(streams) {
            file.create_stream(format!("/{name}"))
                .and_then(|mut stream| stream.write_all(data))
                .expect("stream");
        }
        file.flush().expect("flush");
        file.into_inner().into_inner()
    }

    fn paragraph(text: &str) -> Vec<u8> {
        let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        [
            record(T_PARA_HEADER, 0, &[0; 22]),
            record(T_PARA_TEXT, 1, &units),
        ]
        .concat()
    }

    fn bin_data_record(id: u16, extension: &str) -> Vec<u8> {
        let mut data = 1u16.to_le_bytes().to_vec();
        data.extend(id.to_le_bytes());
        data.extend((extension.encode_utf16().count() as u16).to_le_bytes());
        data.extend(extension.encode_utf16().flat_map(u16::to_le_bytes));
        record(T_BIN_DATA, 0, &data)
    }

    #[test]
    fn bin_data_lookup_uses_cfb_case_matching() {
        let info = [bin_data_record(1, "jpg"), bin_data_record(1, "JPG")].concat();
        let image = [0xff, 0xd8, 0xff, 0xd9];
        let bytes = hwp(
            false,
            &[
                ("DocInfo", &info),
                ("BodyText/Section0", &paragraph("a")),
                ("BinData/BIN0001.JPG", &image),
            ],
        );
        let parsed = parse(&bytes, &ParseOptions::default()).expect("parse");
        assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
        let bins = &parsed.document.bins;
        assert_eq!(bins.len(), 2);
        assert_eq!(bins[0].kind, super::BlobKind::Picture);
        assert_eq!(bins[0].data.as_slice(), image);
        assert!(Arc::ptr_eq(&bins[0].data, &bins[1].data));
    }

    #[test]
    fn records_naming_one_stream_share_one_allocation() {
        let doc_info: Vec<u8> = (0..1000).flat_map(|_| bin_data_record(1, "dat")).collect();
        let bytes = hwp(
            false,
            &[
                ("DocInfo", &doc_info),
                ("BodyText/Section0", &paragraph("a")),
                ("BinData/BIN0001.dat", &[7; 4096]),
            ],
        );
        let parsed = parse(&bytes, &ParseOptions::default()).expect("parse");
        let bins = &parsed.document.bins;
        assert_eq!(bins.len(), 1000);
        assert_eq!(bins[999].id, "bin1000");
        assert!(bins
            .iter()
            .all(|blob| Arc::ptr_eq(&blob.data, &bins[0].data)));
    }

    #[test]
    fn raw_bin_data_bytes_stop_loading_when_the_budget_is_spent() {
        let bytes = hwp(
            false,
            &[
                ("BinData/BIN0001.dat", &[1; 60]),
                ("BinData/BIN0002.dat", &[2; 60]),
                ("BinData/BIN0003.dat", &[3; 10]),
            ],
        );
        let mut file = container::open(&bytes).expect("container");
        let mut streams = collect_streams(&file, bytes.len());
        streams.inflate_budget = ByteBudget::new(100);
        let bin_data = docinfo::BinDataStreams {
            names: (1..=3).map(|id| (id, format!("BIN{id:04}.dat"))).collect(),
            compression: (1..=3).map(|id| (id, 2)).collect(),
        };
        let mut document = Document::default();
        let mut warnings = Vec::new();
        load_bin_data(
            &mut file,
            &streams,
            false,
            &bin_data,
            &mut document,
            &mut warnings,
        )
        .expect("within the container budget");
        assert_eq!(document.bins.len(), 1);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].kind, WarningKind::StreamSizeMismatch);
    }

    #[test]
    fn broken_deflate_keeps_the_prefix_and_warns() {
        let doc_info = unfinished_deflate(&bin_data_record(1, "dat"));
        let section = unfinished_deflate(&paragraph("kept"));
        let image = unfinished_deflate(&[9; 32]);
        let bytes = hwp(
            true,
            &[
                ("DocInfo", &doc_info),
                ("BodyText/Section0", &section),
                ("BinData/BIN0001.dat", &image),
            ],
        );
        let parsed = parse(&bytes, &ParseOptions::default()).expect("prefix opens");
        assert_eq!(parsed.document.bins[0].data.as_slice(), [9; 32]);
        assert_eq!(parsed.document.sections[0].paragraphs.len(), 1);
        let kinds: Vec<_> = parsed.warnings.iter().map(|warning| warning.kind).collect();
        assert_eq!(
            kinds,
            [
                WarningKind::DocInfoUnreadable,
                WarningKind::StreamSizeMismatch,
                WarningKind::SectionUnreadable,
            ]
        );
    }

    #[test]
    fn unreadable_only_section_is_reported_as_corrupt() {
        let bytes = hwp(
            true,
            &[
                ("DocInfo", &deflate(&[])),
                ("BodyText/Section0", &[0xFF; 8]),
            ],
        );
        let fatal = parse(&bytes, &ParseOptions::default()).expect_err("no section");
        assert_eq!(fatal.kind(), "CorruptDocument");
    }

    #[test]
    fn table_grid_budget_spans_all_sections() {
        let mut control = u32::from_be_bytes(*b"tbl ").to_le_bytes().to_vec();
        control.resize(46, 0);
        let mut table = 0u32.to_le_bytes().to_vec();
        table.extend(u16::MAX.to_le_bytes());
        table.extend(8192u16.to_le_bytes());
        let text: Vec<u8> = [11u16, 0, 0, 0, 0, 0, 0, 11]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();
        let one = [
            record(T_PARA_HEADER, 0, &[0; 22]),
            record(T_PARA_TEXT, 1, &text),
            record(T_CTRL_HEADER, 1, &control),
            record(T_TABLE, 2, &table),
        ]
        .concat();
        let section = one.repeat(30);
        let bytes = hwp(
            false,
            &[
                ("DocInfo", &[]),
                ("BodyText/Section0", &section),
                ("BodyText/Section1", &section),
            ],
        );
        let parsed = parse(&bytes, &ParseOptions::default()).expect("parse");
        let rejected: Vec<_> = parsed
            .warnings
            .iter()
            .filter(|warning| warning.kind == WarningKind::UnsupportedObject)
            .map(|warning| warning.section)
            .collect();
        assert_eq!(rejected, [Some(1); 4]);
    }

    fn share_first_section_chain(bytes: &mut [u8], sections: usize) {
        let entry_of = |bytes: &[u8], name: &str| {
            let units: Vec<u8> = name
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect();
            bytes
                .as_chunks::<128>()
                .0
                .iter()
                .position(|entry| {
                    entry.starts_with(&units) && usize::from(entry[64]) == units.len()
                })
                .expect("directory entry")
                * 128
        };
        let first = entry_of(bytes, "Section0");
        let chain: [u8; 12] = bytes[first + 116..first + 128].try_into().expect("chain");
        for index in 1..sections {
            let entry = entry_of(bytes, &format!("Section{index}"));
            bytes[entry + 116..entry + 128].copy_from_slice(&chain);
        }
    }

    #[test]
    fn sections_sharing_one_sector_chain_fail_closed() {
        let body = paragraph(&"a".repeat(4096));
        let names: Vec<String> = (0..32).map(|i| format!("BodyText/Section{i}")).collect();
        let mut streams: Vec<(&str, &[u8])> = vec![("DocInfo", &[])];
        streams.push((&names[0], &body));
        streams.extend(names[1..].iter().map(|name| (name.as_str(), &[][..])));
        let mut bytes = hwp(false, &streams);
        share_first_section_chain(&mut bytes, names.len());

        let fatal = parse(&bytes, &ParseOptions::default()).expect_err("amplified streams");
        assert_eq!(fatal.kind(), "CorruptDocument");
    }

    #[test]
    fn unsupported_protection_and_foreign_headers_are_rejected() {
        let open = |signature: &[u8], version: u32, flags: u32| {
            let header = file_header(signature, version, flags);
            container_with(
                &header,
                &[("DocInfo", &[]), ("BodyText/Section0", &paragraph("a"))],
            )
        };
        let fatal_kinds = |bytes: &[u8]| {
            [
                parse(bytes, &ParseOptions::default())
                    .expect_err("parse rejects")
                    .kind(),
                numbering_raw(bytes).expect_err("numbering rejects").kind(),
            ]
        };
        for (flags, protection) in [
            (0x10, Protection::Drm),
            (0x100, Protection::CertificateEncryption),
            (0x400, Protection::CertificateDrm),
            (0x12, Protection::Drm),
        ] {
            let bytes = open(b"HWP Document File", 0x0500_0500, flags);
            assert_eq!(fatal_kinds(&bytes), ["UnsupportedEncryption"; 2]);
            let header = FileHeader::probe(&bytes).expect("probe");
            assert_eq!(header.protection, protection);
        }
        for bytes in [
            open(&[0; 17], 0x0500_0500, 0),
            open(b"HWP Document File", 0x0300_0000, 0),
            open(b"HWP Document File", 0x0600_0000, 0),
        ] {
            assert_eq!(fatal_kinds(&bytes), ["NotHwp"; 2]);
        }
        let distributed = open(b"HWP Document File", 0x0500_0500, 0x4);
        let header = FileHeader::probe(&distributed).expect("probe");
        assert_eq!(
            (header.distribution, header.protection),
            (true, Protection::None)
        );
    }

    #[test]
    fn inflate_budget_is_shared_by_streams() {
        let compressed = deflate(&[7u8; 64]);
        let budget = ByteBudget::new(100);
        let first = budget.inflate(&compressed);
        assert_eq!(first.outcome, InflateOutcome::Complete);
        assert_eq!(first.data.len(), 64);
        let second = budget.inflate(&compressed);
        assert_eq!(second.outcome, InflateOutcome::LimitReached);
        assert_eq!(second.data.len(), 36);
        let third = budget.inflate(&compressed);
        assert_eq!(third.outcome, InflateOutcome::LimitReached);
        assert!(third.data.is_empty());
    }

    #[test]
    fn inflate_outcome_is_typed_and_keeps_the_prefix() {
        let compressed = deflate(&[7u8; 4096]);
        let limited = inflate_raw_limit(&compressed, 100);
        assert_eq!(limited.outcome, InflateOutcome::LimitReached);
        assert!(limited.consumed > 0 && limited.consumed <= compressed.len());
        assert_eq!(limited.data, [7; 100]);
        let complete = inflate_raw_limit(&compressed, 10_000);
        assert_eq!(complete.outcome, InflateOutcome::Complete);
        assert_eq!(complete.consumed, compressed.len());
        assert_eq!(complete.data.len(), 4096);
        let broken = inflate_raw_limit(&unfinished_deflate(&[7u8; 4096]), 10_000);
        assert_eq!(broken.outcome, InflateOutcome::Failed { after: 4096 });
        assert_eq!(
            inflate_raw_limit(&[], 10).outcome,
            InflateOutcome::Failed { after: 0 }
        );
    }
}

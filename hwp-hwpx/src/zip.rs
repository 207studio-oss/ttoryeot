use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;

const EOCD_MAGIC: u32 = 0x0605_4b50;
const CENTRAL_MAGIC: u32 = 0x0201_4b50;
const LOCAL_MAGIC: u32 = 0x0403_4b50;
const EOCD_MIN_SIZE: usize = 22;
const MAX_SEARCH: usize = 66_000;
const MAX_ENTRY_SIZE: u64 = 512 * 1024 * 1024;
const MAX_TOTAL_DECODE: u64 = 1024 * 1024 * 1024;

pub fn has_signature(bytes: &[u8]) -> bool {
    bytes.starts_with(&LOCAL_MAGIC.to_le_bytes())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    method: u16,
    comp_size: usize,
    uncomp_size: usize,
    local_offset: usize,
    crc: u32,
    central: (usize, usize),
    invalid: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZipError {
    Malformed,
    TooLarge,
    Checksum,
}

#[derive(Debug)]
struct Inflater(RefCell<Box<flate2::Decompress>>);

impl Default for Inflater {
    fn default() -> Self {
        Self(RefCell::new(Box::new(flate2::Decompress::new(false))))
    }
}

impl Clone for Inflater {
    fn clone(&self) -> Self {
        Self::default()
    }
}

#[derive(Debug, Clone)]
pub struct MiniZip<'a> {
    data: &'a [u8],
    eocd: usize,
    entries: Vec<Entry>,
    index: BTreeMap<&'a [u8], usize>,
    mismatched: RefCell<BTreeSet<String>>,
    verified: OnceCell<Result<(), ZipError>>,
    decoded: Cell<u64>,
    budget: u64,
    inflater: Inflater,
}

impl<'a> MiniZip<'a> {
    pub fn new(data: &'a [u8]) -> Option<Self> {
        Self::with_budget(data, MAX_TOTAL_DECODE)
    }

    pub fn with_budget(data: &'a [u8], budget: u64) -> Option<Self> {
        if data.len() <= EOCD_MIN_SIZE {
            return None;
        }
        let lowest = data.len().saturating_sub(MAX_SEARCH);
        let mut eocd = None;
        for offset in (lowest..=data.len() - EOCD_MIN_SIZE).rev() {
            if read_u32(data, offset) == Some(EOCD_MAGIC) {
                eocd = Some(offset);
                break;
            }
        }
        let eocd = eocd?;
        let count = usize::from(read_u16(data, eocd + 10)?);
        if read_u16(data, eocd + 8)? != count as u16 {
            return None;
        }
        let directory_offset = read_u32(data, eocd + 16)? as usize;
        let directory_size = read_u32(data, eocd + 12)? as usize;
        let directory_end = directory_offset.checked_add(directory_size)?;
        if directory_end > eocd || directory_end > data.len() {
            return None;
        }

        let mut entries = Vec::with_capacity(count.min(4096));
        let mut index = BTreeMap::new();
        let mut position = directory_offset;
        for _ in 0..count {
            if position.checked_add(46)? > directory_end {
                return None;
            }
            if read_u32(data, position)? != CENTRAL_MAGIC {
                return None;
            }
            let method = read_u16(data, position + 10)?;
            let crc = read_u32(data, position + 16)?;
            let comp_size = read_u32(data, position + 20)? as usize;
            let uncomp_size = read_u32(data, position + 24)? as usize;
            let name_length = usize::from(read_u16(data, position + 28)?);
            let extra_length = usize::from(read_u16(data, position + 30)?);
            let comment_length = usize::from(read_u16(data, position + 32)?);
            let local_offset = read_u32(data, position + 42)? as usize;
            let name_start = position.checked_add(46)?;
            let name_end = name_start.checked_add(name_length)?;
            let next = name_end
                .checked_add(extra_length)?
                .checked_add(comment_length)?;
            if next > directory_end {
                return None;
            }
            let raw_name = &data[name_start..name_end];
            if index.insert(raw_name, entries.len()).is_some() {
                return None;
            }
            let name = std::str::from_utf8(raw_name).unwrap_or("").to_string();
            entries.push(Entry {
                name,
                method,
                comp_size,
                uncomp_size,
                local_offset,
                crc,
                central: (position, next),
                invalid: false,
            });
            position = next;
        }
        if position != directory_end {
            return None;
        }
        mark_invalid_entries(data, &mut entries);
        Some(Self {
            data,
            eocd,
            entries,
            index,
            mismatched: RefCell::default(),
            verified: OnceCell::new(),
            decoded: Cell::new(0),
            budget,
            inflater: Inflater::default(),
        })
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        self.read_within(name, u64::MAX)
    }

    pub(crate) fn read_within(&self, name: &str, limit: u64) -> Option<Vec<u8>> {
        self.entry(name)
            .filter(|entry| entry.uncomp_size as u64 <= limit)
            .and_then(|entry| self.read_entry(entry).ok())
    }

    fn entry(&self, name: &str) -> Option<&Entry> {
        self.index
            .get(name.as_bytes())
            .map(|&position| &self.entries[position])
    }

    pub(crate) fn mismatched(&self) -> Vec<String> {
        self.mismatched.borrow().iter().cloned().collect()
    }

    pub(crate) fn verify(&self) -> Result<(), ZipError> {
        *self.verified.get_or_init(|| {
            let mut total = 0u64;
            for entry in self.entries.iter().filter(|entry| entry.uncomp_size > 0) {
                total = total.saturating_add(entry.uncomp_size as u64);
                if total > self.budget {
                    return Err(ZipError::TooLarge);
                }
                if crc32fast::hash(&self.decode(entry)?) != entry.crc {
                    return Err(ZipError::Checksum);
                }
            }
            Ok(())
        })
    }

    pub(crate) fn remaining(&self) -> u64 {
        self.budget.saturating_sub(self.decoded.get())
    }

    pub(crate) fn charge(&self, bytes: u64) {
        self.decoded.set(self.decoded.get().saturating_add(bytes));
    }

    pub fn read_entry(&self, entry: &Entry) -> Result<Vec<u8>, ZipError> {
        if entry.invalid {
            return Err(ZipError::Malformed);
        }
        if entry.uncomp_size as u64 > MAX_ENTRY_SIZE {
            return Err(ZipError::TooLarge);
        }
        if entry.method == 8 && entry.uncomp_size == 0 {
            return Err(ZipError::Malformed);
        }
        let remaining = self.remaining();
        if remaining == 0 || entry.uncomp_size as u64 > remaining {
            return Err(ZipError::TooLarge);
        }
        let decoded = self.decode(entry)?;
        if crc32fast::hash(&decoded) != entry.crc {
            self.mismatched.borrow_mut().insert(entry.name.clone());
        }
        self.charge(decoded.len() as u64);
        Ok(decoded)
    }

    fn decode(&self, entry: &Entry) -> Result<Vec<u8>, ZipError> {
        if entry.invalid {
            return Err(ZipError::Malformed);
        }
        if entry.uncomp_size as u64 > MAX_ENTRY_SIZE {
            return Err(ZipError::TooLarge);
        }
        let offset = entry.local_offset;
        let local_end = offset.checked_add(30).ok_or(ZipError::Malformed)?;
        if local_end > self.data.len() {
            return Err(ZipError::Malformed);
        }
        if read_u32(self.data, offset) != Some(LOCAL_MAGIC) {
            return Err(ZipError::Malformed);
        }
        if read_u16(self.data, offset + 8) != Some(entry.method) {
            return Err(ZipError::Malformed);
        }
        let name_length = usize::from(read_u16(self.data, offset + 26).ok_or(ZipError::Malformed)?);
        let extra_length =
            usize::from(read_u16(self.data, offset + 28).ok_or(ZipError::Malformed)?);
        let start = offset
            .checked_add(30)
            .and_then(|value| value.checked_add(name_length))
            .and_then(|value| value.checked_add(extra_length))
            .ok_or(ZipError::Malformed)?;
        let end = start
            .checked_add(entry.comp_size)
            .ok_or(ZipError::Malformed)?;
        if end > self.data.len() {
            return Err(ZipError::Malformed);
        }
        let compressed = &self.data[start..end];
        let decoded = match entry.method {
            0 => {
                if compressed.len() != entry.uncomp_size {
                    return Err(ZipError::Malformed);
                }
                compressed.to_vec()
            }
            8 => inflate_raw(
                &mut self.inflater.0.borrow_mut(),
                compressed,
                entry.uncomp_size,
            ),
            _ => return Err(ZipError::Malformed),
        };
        if decoded.len() != entry.uncomp_size {
            return Err(ZipError::Malformed);
        }
        Ok(decoded)
    }
}

impl MiniZip<'_> {
    pub fn rewrite(&self, replacements: &BTreeMap<String, Vec<u8>>) -> Result<Vec<u8>, ZipError> {
        let data = self.data;
        for name in replacements.keys() {
            if !self
                .entry(name)
                .is_some_and(|entry| matches!(entry.method, 0 | 8))
            {
                return Err(ZipError::Malformed);
            }
        }
        self.verify()?;
        let mut output = Vec::with_capacity(data.len());
        let mut directory = Vec::new();
        for entry in &self.entries {
            if entry.invalid {
                return Err(ZipError::Malformed);
            }
            let (start, end) = entry_range(data, entry).ok_or(ZipError::Malformed)?;
            let central = &data[entry.central.0..entry.central.1];
            let name_length =
                usize::from(read_u16(data, entry.local_offset + 26).ok_or(ZipError::Malformed)?);
            let local_extra_length =
                usize::from(read_u16(data, entry.local_offset + 28).ok_or(ZipError::Malformed)?);
            let name_end = entry.local_offset + 30 + name_length;
            let local_extra = &data[name_end..name_end + local_extra_length];
            let name = &data[entry.local_offset + 30..name_end];

            let replaced;
            let (payload, crc, comp_size, uncomp_size) = match replacements.get(&entry.name) {
                Some(content) => {
                    let payload = match entry.method {
                        8 => deflate_raw(content),
                        _ => content.clone(),
                    };
                    replaced = payload;
                    (
                        replaced.as_slice(),
                        crc32fast::hash(content),
                        replaced.len(),
                        content.len(),
                    )
                }
                None => (
                    &data[start..end],
                    read_u32(central, 16).ok_or(ZipError::Malformed)?,
                    entry.comp_size,
                    entry.uncomp_size,
                ),
            };
            let (comp, uncomp) = (
                u32::try_from(comp_size).map_err(|_| ZipError::TooLarge)?,
                u32::try_from(uncomp_size).map_err(|_| ZipError::TooLarge)?,
            );
            let offset = u32::try_from(output.len()).map_err(|_| ZipError::TooLarge)?;
            let central_flags = read_u16(central, 8).ok_or(ZipError::Malformed)? & !0x0008;
            let local_flags =
                read_u16(data, entry.local_offset + 6).ok_or(ZipError::Malformed)? & !0x0008;

            let local = &data[entry.local_offset..entry.local_offset + 30];
            output.extend_from_slice(&local[..6]);
            output.extend_from_slice(&local_flags.to_le_bytes());
            output.extend_from_slice(&local[8..14]);
            output.extend_from_slice(&crc.to_le_bytes());
            output.extend_from_slice(&comp.to_le_bytes());
            output.extend_from_slice(&uncomp.to_le_bytes());
            output.extend_from_slice(&local[26..30]);
            output.extend_from_slice(name);
            output.extend_from_slice(local_extra);
            output.extend_from_slice(payload);

            let mut record = central.to_vec();
            record[8..10].copy_from_slice(&central_flags.to_le_bytes());
            record[16..20].copy_from_slice(&crc.to_le_bytes());
            record[20..24].copy_from_slice(&comp.to_le_bytes());
            record[24..28].copy_from_slice(&uncomp.to_le_bytes());
            record[42..46].copy_from_slice(&offset.to_le_bytes());
            directory.extend_from_slice(&record);
        }
        let directory_offset = u32::try_from(output.len()).map_err(|_| ZipError::TooLarge)?;
        let directory_size = u32::try_from(directory.len()).map_err(|_| ZipError::TooLarge)?;
        let mut tail = data[self.eocd..].to_vec();
        tail[12..16].copy_from_slice(&directory_size.to_le_bytes());
        tail[16..20].copy_from_slice(&directory_offset.to_le_bytes());
        output.extend_from_slice(&directory);
        output.extend_from_slice(&tail);
        Ok(output)
    }
}

pub(super) fn write_package(entries: &[(&str, &[u8])]) -> Result<Vec<u8>, ZipError> {
    fn size(value: usize) -> Result<u32, ZipError> {
        u32::try_from(value).map_err(|_| ZipError::TooLarge)
    }

    let count = u16::try_from(entries.len()).map_err(|_| ZipError::TooLarge)?;
    let mut output = Vec::new();
    let mut directory = Vec::new();
    for (index, (name, content)) in entries.iter().enumerate() {
        let offset = size(output.len())?;
        let name = name.as_bytes();
        let name_len = u16::try_from(name.len()).map_err(|_| ZipError::TooLarge)?;
        let zipped;
        let (method, data) = if index == 0 {
            (0u16, *content)
        } else {
            zipped = deflate_raw(content);
            (8u16, zipped.as_slice())
        };
        let compressed = size(data.len())?;
        let original = size(content.len())?;
        let crc = crc32fast::hash(content);

        let mut fields = Vec::new();
        fields.extend_from_slice(&20u16.to_le_bytes());
        fields.extend_from_slice(&0u16.to_le_bytes());
        fields.extend_from_slice(&method.to_le_bytes());
        fields.extend_from_slice(&0x0021_0000u32.to_le_bytes());
        fields.extend_from_slice(&crc.to_le_bytes());
        fields.extend_from_slice(&compressed.to_le_bytes());
        fields.extend_from_slice(&original.to_le_bytes());
        fields.extend_from_slice(&name_len.to_le_bytes());
        fields.extend_from_slice(&0u16.to_le_bytes());

        output.extend_from_slice(&LOCAL_MAGIC.to_le_bytes());
        output.extend_from_slice(&fields);
        output.extend_from_slice(name);
        output.extend_from_slice(data);

        directory.extend_from_slice(&CENTRAL_MAGIC.to_le_bytes());
        directory.extend_from_slice(&20u16.to_le_bytes());
        directory.extend_from_slice(&fields);
        directory.extend_from_slice(&[0; 10]);
        directory.extend_from_slice(&offset.to_le_bytes());
        directory.extend_from_slice(name);
    }

    let offset = size(output.len())?;
    let length = size(directory.len())?;
    output.extend_from_slice(&directory);
    output.extend_from_slice(&EOCD_MAGIC.to_le_bytes());
    output.extend_from_slice(&0u32.to_le_bytes());
    output.extend_from_slice(&count.to_le_bytes());
    output.extend_from_slice(&count.to_le_bytes());
    output.extend_from_slice(&length.to_le_bytes());
    output.extend_from_slice(&offset.to_le_bytes());
    output.extend_from_slice(&0u16.to_le_bytes());
    Ok(output)
}

fn deflate_raw(content: &[u8]) -> Vec<u8> {
    let mut encoder =
        flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(content).expect("write to memory");
    encoder.finish().expect("finish in memory")
}

fn entry_range(data: &[u8], entry: &Entry) -> Option<(usize, usize)> {
    let offset = entry.local_offset;
    if offset.checked_add(30)? > data.len() || read_u32(data, offset) != Some(LOCAL_MAGIC) {
        return None;
    }
    if read_u16(data, offset + 8)? != entry.method {
        return None;
    }
    let name_length = usize::from(read_u16(data, offset + 26)?);
    let extra_length = usize::from(read_u16(data, offset + 28)?);
    let start = offset
        .checked_add(30)?
        .checked_add(name_length)?
        .checked_add(extra_length)?;
    let end = start.checked_add(entry.comp_size)?;
    if end > data.len() {
        return None;
    }
    Some((start, end))
}

fn mark_invalid_entries(data: &[u8], entries: &mut [Entry]) {
    let mut ranges = RangeTracker::default();
    for entry in entries {
        let Some((start, end)) = entry_range(data, entry) else {
            entry.invalid = true;
            continue;
        };
        if !ranges.insert(start, end) {
            entry.invalid = true;
        }
    }
}

#[derive(Default)]
struct RangeTracker {
    ranges: BTreeMap<usize, usize>,
    points: BTreeSet<usize>,
}

impl RangeTracker {
    fn insert(&mut self, start: usize, end: usize) -> bool {
        use std::ops::Bound::Excluded;

        if self
            .ranges
            .range(..end)
            .next_back()
            .is_some_and(|(_, &previous_end)| previous_end > start)
            || (start < end
                && self
                    .points
                    .range((Excluded(start), Excluded(end)))
                    .next()
                    .is_some())
        {
            return false;
        }
        if start == end {
            self.points.insert(start);
        } else {
            self.ranges.insert(start, end);
        }
        true
    }
}

fn inflate_raw(decoder: &mut flate2::Decompress, compressed: &[u8], expected: usize) -> Vec<u8> {
    const MAX_RATIO: usize = 1032;
    let bound = expected.min(compressed.len().saturating_mul(MAX_RATIO));
    let mut output = Vec::with_capacity(bound.saturating_add(1));
    decoder.reset(false);
    while output.len() <= expected {
        if output.len() == output.capacity() {
            output.reserve(8192);
        }
        let consumed = decoder.total_in();
        let produced = output.len();
        let status = decoder.decompress_vec(
            &compressed[consumed as usize..],
            &mut output,
            flate2::FlushDecompress::None,
        );
        let stalled = decoder.total_in() == consumed && output.len() == produced;
        if stalled || !matches!(status, Ok(flate2::Status::Ok | flate2::Status::BufError)) {
            break;
        }
    }
    output
}

fn read_u16(data: &[u8], offset: usize) -> Option<u16> {
    let end = offset.checked_add(2)?;
    let bytes = data.get(offset..end)?;
    Some(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn read_u32(data: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    let bytes = data.get(offset..end)?;
    Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

#[cfg(test)]
mod overlap_tests {
    use super::RangeTracker;

    #[test]
    fn sorted_ranges_match_original_first_entry_wins_rule() {
        let mut seed = 17u64;
        let mut tracker = RangeTracker::default();
        let mut accepted = Vec::new();
        for _ in 0..20_000 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let start = (seed >> 32) as usize % 1000;
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let end = start + (seed >> 32) as usize % 12;
            let expected = !accepted.iter().any(|&(a, b)| start < b && a < end);
            assert_eq!(tracker.insert(start, end), expected, "{start}..{end}");
            if expected {
                accepted.push((start, end));
            }
        }
    }
}

use std::cell::Cell;

use hwp_model::report::{Warning, WarningKind};

use super::reader::BinReader;

pub(crate) const MAX_RECORDS: usize = 4_000_000;

pub(crate) struct RecordHeader {
    pub(crate) tag: u16,
    pub(crate) level: u16,
    pub(crate) size: usize,
}

pub(crate) enum HeaderError {
    Missing,
    ExtendedSizeMissing { tag: u16 },
}

impl RecordHeader {
    pub(crate) fn read(reader: &mut BinReader<'_>) -> Result<Self, HeaderError> {
        if reader.remaining() < 4 {
            return Err(HeaderError::Missing);
        }
        let word = reader.u32();
        let tag = (word & 0x3FF) as u16;
        let level = ((word >> 10) & 0x3FF) as u16;
        let mut size = (word >> 20) as usize;
        if size == 0xFFF {
            if reader.remaining() < 4 {
                return Err(HeaderError::ExtendedSizeMissing { tag });
            }
            size = reader.u32() as usize;
        }
        Ok(Self { tag, level, size })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub tag: u16,
    pub level: u16,
    pub data: Vec<u8>,
    pub children: Vec<Record>,
}

impl Record {
    pub fn reader(&self) -> BinReader<'_> {
        BinReader::new(&self.data)
    }
}

pub fn parse_checked(data: &[u8], section: Option<u32>) -> (Vec<Record>, Vec<Warning>) {
    let mut warnings = Vec::new();
    let records = parse_within(data, section, &Cell::new(MAX_RECORDS), &mut warnings);
    (records, warnings)
}

pub(crate) fn parse_within(
    data: &[u8],
    section: Option<u32>,
    budget: &Cell<usize>,
    warnings: &mut Vec<Warning>,
) -> Vec<Record> {
    let mut flat = Vec::new();
    let mut reader = BinReader::new(data);
    let mut truncated = |detail: String| {
        warnings.push(Warning::new(WarningKind::RecordTruncated, section, detail));
    };
    while reader.remaining() > 0 {
        let Some(left) = budget.get().checked_sub(1) else {
            truncated(format!(
                "document record limit of {MAX_RECORDS} reached; remaining records omitted"
            ));
            break;
        };
        budget.set(left);
        let header = match RecordHeader::read(&mut reader) {
            Ok(header) => header,
            Err(HeaderError::Missing) => {
                truncated(format!(
                    "record header has {} trailing byte(s)",
                    reader.remaining()
                ));
                break;
            }
            Err(HeaderError::ExtendedSizeMissing { tag }) => {
                truncated(format!("record {tag} extended size is missing"));
                break;
            }
        };
        let available = reader.remaining();
        flat.push(Record {
            tag: header.tag,
            level: header.level,
            data: reader.bytes(header.size).to_vec(),
            children: Vec::new(),
        });
        if header.size > available {
            truncated(format!(
                "record {} needs {} byte(s), found {available}",
                header.tag, header.size
            ));
            break;
        }
    }
    build_tree(flat)
}

fn build_tree(flat: Vec<Record>) -> Vec<Record> {
    let mut roots = Vec::new();
    let mut stack: Vec<Record> = Vec::new();
    for record in flat {
        while stack
            .last()
            .is_some_and(|parent| parent.level >= record.level)
        {
            if let Some(completed) = stack.pop() {
                attach(&mut roots, &mut stack, completed);
            }
        }
        stack.push(record);
    }
    while let Some(completed) = stack.pop() {
        attach(&mut roots, &mut stack, completed);
    }
    roots
}

fn attach(roots: &mut Vec<Record>, stack: &mut [Record], record: Record) {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(record);
    } else {
        roots.push(record);
    }
}

#[cfg(test)]
mod tests {
    use super::parse_checked;
    use crate::tags;
    use hwp_model::report::WarningKind;

    fn record(tag: u16, level: u16, data: &[u8]) -> Vec<u8> {
        let size = data.len() as u32;
        let mut bytes = (u32::from(tag) | (u32::from(level) << 10) | (size << 20))
            .to_le_bytes()
            .to_vec();
        bytes.extend_from_slice(data);
        bytes
    }

    #[test]
    fn builds_parent_by_level_stack() {
        let mut bytes = record(66, 0, &[0]);
        bytes.extend(record(67, 1, &[1]));
        bytes.extend(record(72, 1, &[2]));
        bytes.extend(record(66, 2, &[3]));
        bytes.extend(record(66, 1, &[4]));
        let (roots, warnings) = parse_checked(&bytes, None);
        assert!(warnings.is_empty());
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].level, 0);
        assert_eq!(roots[0].children.len(), 3);
        assert_eq!(roots[0].children[2].tag, 66);
        assert_eq!(roots[0].children[1].children[0].tag, 66);
    }

    #[test]
    fn record_budget_is_shared_across_streams() {
        let bytes = [record(66, 0, &[]), record(66, 0, &[])].concat();
        let budget = std::cell::Cell::new(3);
        let mut warnings = Vec::new();
        assert_eq!(
            super::parse_within(&bytes, None, &budget, &mut warnings).len(),
            2
        );
        assert!(warnings.is_empty());
        assert_eq!(
            super::parse_within(&bytes, Some(1), &budget, &mut warnings).len(),
            1
        );
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].kind, WarningKind::RecordTruncated);
        assert_eq!(warnings[0].section, Some(1));
    }

    #[test]
    fn truncated_body_keeps_prefix() {
        let mut bytes = record(66, 0, &[1, 2, 3]);
        bytes.extend((u32::from(tags::T_PARA_TEXT) | (10 << 20)).to_le_bytes());
        bytes.extend([7, 8, 9]);
        let (records, warnings) = parse_checked(&bytes, Some(0));
        assert_eq!(records.len(), 2);
        assert_eq!(records[1].tag, tags::T_PARA_TEXT);
        assert_eq!(records[1].data, [7, 8, 9]);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].kind, WarningKind::RecordTruncated);
        assert_eq!(warnings[0].section, Some(0));
    }
}

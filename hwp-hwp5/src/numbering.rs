use serde::Serialize;

use hwp_model::{Fatal, Warning};

use super::docinfo::numbering_head;
use super::file_header::FileHeader;
use super::record::Record;
use super::tags::T_NUMBERING;
use super::{collect_streams, read_doc_info, DOC_INFO};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NumberingRaw {
    pub numbering_id: u32,
    pub level: u8,
    pub attr: u32,
    pub code: u8,
}

pub fn numbering_raw(bytes: &[u8]) -> Result<Vec<NumberingRaw>, Fatal> {
    let mut file = super::container::open(bytes)?;
    let streams = collect_streams(&file, bytes.len());
    let header = FileHeader::read(&mut file, &streams)?;
    if header.needs_password()? {
        return Err(Fatal::PasswordProtected);
    }
    if !streams.lengths.contains_key(DOC_INFO) {
        return Err(Fatal::NoReadableSection);
    }
    let mut warnings: Vec<Warning> = Vec::new();
    let doc_info = read_doc_info(&mut file, &streams, header.compressed, &mut warnings)?;
    if !warnings.is_empty() {
        return Err(Fatal::Internal(
            "numbering DocInfo is unreadable or truncated".into(),
        ));
    }
    let mut output = Vec::new();
    collect(doc_info.records(), &mut 0, &mut output);
    Ok(output)
}

fn collect(records: &[Record], numbering_id: &mut u32, output: &mut Vec<NumberingRaw>) {
    for record in records {
        if record.tag == T_NUMBERING {
            *numbering_id = numbering_id.saturating_add(1);
            let mut reader = record.reader();
            for level in 1..=7 {
                let Some(head) = numbering_head(&mut reader) else {
                    break;
                };
                output.push(NumberingRaw {
                    numbering_id: *numbering_id,
                    level,
                    attr: head.attr,
                    code: ((head.attr >> 5) & 0x1F) as u8,
                });
            }
        }
        collect(&record.children, numbering_id, output);
    }
}

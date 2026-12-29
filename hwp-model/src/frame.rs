use crate::{panic_detail, BlobKind, Document, Fatal, Warning, SCHEMA_VERSION};
use serde::Serialize;

pub const FRAME_MAGIC: [u8; 4] = *b"HWPC";
pub const FRAME_VERSION: u32 = 1;

#[derive(Serialize)]
struct Success<'a> {
    schema: u32,
    ok: bool,
    document: &'a Document,
    warnings: &'a [Warning],
}

#[derive(Serialize)]
struct Failure<'a> {
    schema: u32,
    ok: bool,
    fatal: &'a Fatal,
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

const SERIALIZATION_FAILED: &[u8] =
    br#"{"schema":1,"ok":false,"fatal":{"kind":"Internal","detail":"serialization failed"}}"#;

fn length(value: usize) -> Result<u32, serde_json::Error> {
    u32::try_from(value).map_err(serde::ser::Error::custom)
}

fn header(json: &[u8], json_length: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(json.len() + 16);
    out.extend_from_slice(&FRAME_MAGIC);
    push_u32(&mut out, FRAME_VERSION);
    push_u32(&mut out, json_length);
    out.extend_from_slice(json);
    out
}

fn encode(json: &[u8], blobs: &[crate::Blob]) -> Result<Vec<u8>, serde_json::Error> {
    let mut out = header(json, length(json.len())?);
    push_u32(&mut out, length(blobs.len())?);
    for blob in blobs {
        let id = blob.id.as_bytes();
        push_u32(&mut out, length(id.len())?);
        out.extend_from_slice(id);
        out.push(match blob.kind {
            BlobKind::Picture => 0,
            BlobKind::Font => 1,
        });
        push_u64(&mut out, blob.data.len() as u64);
        out.extend_from_slice(&blob.data);
    }
    Ok(out)
}

pub fn panic_frame(payload: Box<dyn std::any::Any + Send>) -> Vec<u8> {
    internal_frame(&panic_detail(payload))
}

pub fn success_frame(
    document: &Document,
    warnings: &[Warning],
) -> Result<Vec<u8>, serde_json::Error> {
    let json = serde_json::to_vec(&Success {
        schema: SCHEMA_VERSION,
        ok: true,
        document,
        warnings,
    })?;
    encode(&json, &document.bins)
}

pub fn failure_frame(fatal: &Fatal) -> Vec<u8> {
    serde_json::to_vec(&Failure {
        schema: SCHEMA_VERSION,
        ok: false,
        fatal,
    })
    .and_then(|json| encode(&json, &[]))
    .unwrap_or_else(|_| {
        let mut out = header(SERIALIZATION_FAILED, SERIALIZATION_FAILED.len() as u32);
        push_u32(&mut out, 0);
        out
    })
}

pub fn internal_frame(detail: &str) -> Vec<u8> {
    failure_frame(&Fatal::Internal(detail.to_string()))
}

#[cfg(test)]
mod tests {
    use super::length;

    #[test]
    fn lengths_beyond_the_frame_field_are_errors() {
        assert_eq!(length(u32::MAX as usize).unwrap(), u32::MAX);
        if let Some(over) = (u32::MAX as usize).checked_add(1) {
            assert!(length(over).is_err());
        }
    }
}

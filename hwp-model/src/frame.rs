use serde::Serialize;

use crate::{BlobKind, Document, Fatal, Warning, SCHEMA_VERSION};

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

fn encode(json: &[u8], blobs: &[crate::Blob]) -> Vec<u8> {
    let mut out = Vec::with_capacity(json.len() + 16);
    out.extend_from_slice(&FRAME_MAGIC);
    push_u32(&mut out, FRAME_VERSION);
    push_u32(&mut out, json.len() as u32);
    out.extend_from_slice(json);
    push_u32(&mut out, blobs.len() as u32);
    for blob in blobs {
        let id = blob.id.as_bytes();
        push_u32(&mut out, id.len() as u32);
        out.extend_from_slice(id);
        out.push(match blob.kind {
            BlobKind::Picture => 0,
            BlobKind::Font => 1,
        });
        push_u64(&mut out, blob.data.len() as u64);
        out.extend_from_slice(&blob.data);
    }
    out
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
    Ok(encode(&json, &document.bins))
}

pub fn failure_frame(fatal: &Fatal) -> Vec<u8> {
    let json = serde_json::to_vec(&Failure {
        schema: SCHEMA_VERSION,
        ok: false,
        fatal,
    })
    .unwrap_or_else(|_| {
        br#"{"schema":1,"ok":false,"fatal":{"kind":"Internal","detail":"serialization failed"}}"#
            .to_vec()
    });
    encode(&json, &[])
}

pub fn internal_frame(detail: &str) -> Vec<u8> {
    failure_frame(&Fatal::Internal(detail.to_string()))
}

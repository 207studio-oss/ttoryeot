#![forbid(unsafe_code)]

use hwp_model::Format;

const XML_MAGIC: &[u8] = b"<?xml";
const HWPML_MAGIC: &[u8] = b"<HWPML";

pub fn detect(bytes: &[u8]) -> Format {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let start = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let rest = &bytes[start..];
    if rest.starts_with(XML_MAGIC)
        && rest
            .windows(HWPML_MAGIC.len())
            .any(|window| window == HWPML_MAGIC)
    {
        Format::Hwpml
    } else {
        Format::Unknown
    }
}

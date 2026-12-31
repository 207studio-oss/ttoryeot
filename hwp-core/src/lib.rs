#![forbid(unsafe_code)]

pub mod detect;
pub mod frame;
pub mod probe;

pub use detect::{detect, format_name, is_hwpx, Format};
pub use hwp_hwp3 as hwp3;
pub use hwp_hwp5 as hwp5;
pub use hwp_hwpml as hwpml;
pub use hwp_hwpx as hwpx;
use hwp_model::on_parser_stack;
pub use hwp_model::{
    info, metafile, model, num, report, text, DocumentInfo, Fatal, Metadata, ParseOptions, Parsed,
    Warning, WarningKind, FIXED_SPACE, NO_BREAK_SPACE, SCHEMA_VERSION,
};
pub use model::*;
pub use ttoryeot_doc as doc;
pub use ttoryeot_docx as docx;
pub use ttoryeot_rtf as rtf;

pub fn parse(bytes: &[u8], opts: &ParseOptions) -> Result<Parsed, Fatal> {
    on_parser_stack(|| parse_on_current_thread(bytes, opts))?
}

pub fn parse_on_current_thread(bytes: &[u8], opts: &ParseOptions) -> Result<Parsed, Fatal> {
    match detect(bytes) {
        Format::Cfb => {
            if ttoryeot_doc::is_doc_cfb(bytes) {
                ttoryeot_doc::parse(bytes, opts)
            } else if ttoryeot_docx::is_encrypted_ooxml_cfb(bytes) {
                ttoryeot_docx::parse_encrypted(bytes, opts)
            } else {
                hwp5::parse(bytes, opts)
            }
        }
        Format::Zip => {
            if ttoryeot_docx::is_docx_zip(bytes) {
                ttoryeot_docx::parse(bytes, opts)
            } else {
                hwpx::parse(bytes, opts)
            }
        }
        Format::Hwp3 => hwp3::parse(bytes, opts),
        Format::Hwpml => hwpml::parse(bytes, opts),
        Format::Rtf => ttoryeot_rtf::parse(bytes, opts),
        Format::Unknown => Err(Fatal::NotHwp),
    }
    .map(Parsed::with_resolved_heads)
}

#![forbid(unsafe_code)]

pub mod detect;
pub mod frame;
pub mod probe;

pub use detect::{detect, Format};
pub use hwp_hwp5 as hwp5;
pub use hwp_hwpml as hwpml;
pub use hwp_hwpx as hwpx;
use hwp_model::on_parser_stack;
pub use hwp_model::{
    info, model, num, report, text, DocumentInfo, Fatal, Metadata, ParseOptions, Parsed, Warning,
    WarningKind, FIXED_SPACE, NO_BREAK_SPACE, SCHEMA_VERSION,
};
pub use model::*;

pub fn parse(bytes: &[u8], opts: &ParseOptions) -> Result<Parsed, Fatal> {
    on_parser_stack(|| parse_on_current_thread(bytes, opts))?
}

pub fn parse_on_current_thread(bytes: &[u8], opts: &ParseOptions) -> Result<Parsed, Fatal> {
    match detect(bytes) {
        Format::Cfb => hwp5::parse(bytes, opts),
        Format::Zip => hwpx::parse(bytes, opts),
        Format::Hwp3 => Err(Fatal::Hwp3Unsupported),
        Format::Hwpml => hwpml::parse(bytes, opts),
        Format::Unknown => Err(Fatal::NotHwp),
    }
    .map(Parsed::with_resolved_heads)
}

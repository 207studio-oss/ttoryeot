#![forbid(unsafe_code)]

pub mod detect;
pub mod frame;
pub mod probe;

pub use detect::detect;
pub use hwp_hwp5 as hwp5;
pub use hwp_hwpml as hwpml;
pub use hwp_hwpx as hwpx;
pub use hwp_model::*;

pub fn parse(bytes: &[u8], opts: &ParseOptions) -> Result<Parsed, Fatal> {
    on_parser_stack(|| parse_on_current_thread(bytes, opts))?
}

pub(crate) fn on_parser_stack<T: Send>(operation: impl FnOnce() -> T + Send) -> Result<T, Fatal> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(16 << 20)
            .spawn_scoped(scope, operation)
            .map_err(|error| Fatal::Internal(format!("parse thread could not start: {error}")))?
            .join()
            .map_err(|payload| Fatal::Internal(panic_detail(payload)))
    })
}

pub(crate) fn panic_detail(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "panic".to_string()
    }
}

pub fn parse_on_current_thread(bytes: &[u8], opts: &ParseOptions) -> Result<Parsed, Fatal> {
    let mut parsed = match detect::detect(bytes) {
        Format::Cfb => hwp5::parse(bytes, opts),
        Format::Zip => hwpx::parse(bytes, opts),
        Format::Hwp3 => Err(Fatal::Hwp3Unsupported),
        Format::Hwpml => Err(Fatal::HwpmlUnsupported),
        Format::Unknown => Err(Fatal::NotHwp),
    }?;
    num::resolve_heads(&mut parsed.document);
    Ok(parsed)
}

pub use hwp_model::frame::*;

use crate::{on_parser_stack, panic_detail, parse_on_current_thread, FormatHint, ParseOptions};

pub fn parse_frame(bytes: &[u8], hint: FormatHint) -> Vec<u8> {
    let frame = on_parser_stack(|| {
        let options = ParseOptions {
            hint,
            ..ParseOptions::default()
        };
        match parse_on_current_thread(bytes, &options) {
            Ok(mut parsed) => {
                parsed.document.sanitize_non_finite();
                success_frame(&parsed.document, &parsed.warnings)
                    .unwrap_or_else(|_| internal_frame("serialization failed"))
            }
            Err(fatal) => failure_frame(&fatal),
        }
    });
    frame.unwrap_or_else(|fatal| failure_frame(&fatal))
}

pub fn panic_frame(payload: Box<dyn std::any::Any + Send>) -> Vec<u8> {
    internal_frame(&panic_detail(payload))
}

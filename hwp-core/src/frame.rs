use crate::{parse_on_current_thread, ParseOptions};
pub use hwp_model::frame::*;
use hwp_model::on_parser_stack;

pub fn parse_frame(bytes: &[u8]) -> Vec<u8> {
    let frame =
        on_parser_stack(
            || match parse_on_current_thread(bytes, &ParseOptions::default()) {
                Ok(mut parsed) => {
                    parsed.document.sanitize_non_finite();
                    success_frame(&parsed.document, &parsed.warnings)
                        .unwrap_or_else(|_| internal_frame("serialization failed"))
                }
                Err(fatal) => failure_frame(&fatal),
            },
        );
    frame.unwrap_or_else(|fatal| failure_frame(&fatal))
}

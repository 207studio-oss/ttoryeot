#![forbid(unsafe_code)]

pub mod frame;
pub mod geometry;
pub mod info;
pub mod model;
pub mod normalize;
pub mod num;
pub mod report;
pub mod text;
pub mod wmf;

pub use info::{DocumentInfo, Metadata};
pub use model::*;
pub use report::{Fatal, Warning, WarningKind};
pub use ttoryeot_metafile as metafile;

pub const SCHEMA_VERSION: u32 = 1;

pub const FIXED_SPACE: char = '\u{2005}';
pub const NO_BREAK_SPACE: char = '\u{2007}';

#[derive(Clone, PartialEq, Eq)]
pub struct ParseOptions {
    pub max_depth: u8,
    pub password: Option<String>,
}

impl std::fmt::Debug for ParseOptions {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ParseOptions")
            .field("max_depth", &self.max_depth)
            .field("password", &self.password.as_ref().map(|_| "<set>"))
            .finish()
    }
}

impl Default for ParseOptions {
    fn default() -> Self {
        Self {
            max_depth: 32,
            password: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    pub document: Document,
    pub warnings: Vec<Warning>,
    pub info: DocumentInfo,
}

impl Parsed {
    pub fn with_resolved_heads(mut self) -> Self {
        let warnings = num::resolve_heads(&mut self.document);
        self.warnings.extend(warnings);
        self
    }
}

pub fn on_parser_stack<T: Send>(operation: impl FnOnce() -> T + Send) -> Result<T, Fatal> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(16 << 20)
            .spawn_scoped(scope, operation)
            .map_err(|error| Fatal::Internal(format!("parse thread could not start: {error}")))?
            .join()
            .map_err(|payload| Fatal::Internal(panic_detail(payload)))
    })
}

fn panic_detail(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "panic".to_string()
    }
}

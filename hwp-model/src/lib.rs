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

pub const SCHEMA_VERSION: u32 = 1;

pub const FIXED_SPACE: char = '\u{2005}';
pub const NO_BREAK_SPACE: char = '\u{2007}';

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FormatHint {
    #[default]
    Auto,
    Hwp,
    Hwpx,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ParseOptions {
    pub hint: FormatHint,
    pub max_depth: u8,
    pub password: Option<String>,
}

impl std::fmt::Debug for ParseOptions {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ParseOptions")
            .field("hint", &self.hint)
            .field("max_depth", &self.max_depth)
            .field("password", &self.password.as_ref().map(|_| "<set>"))
            .finish()
    }
}

impl Default for ParseOptions {
    fn default() -> Self {
        Self {
            hint: FormatHint::Auto,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Cfb,
    Zip,
    Hwp3,
    Hwpml,
    Unknown,
}

#![forbid(unsafe_code)]

pub mod inline_edit;
mod markdown;
pub mod notes;
pub mod pdf;
pub mod view;

pub use ttoryeot_layout::{
    components, fonts, lang_of, render, render_with_components, scene, subst,
};

use fonts::FontBook;
use hwp_core::{ParseOptions, Warning};

#[derive(Debug)]
pub enum Error {
    Parse(hwp_core::Fatal),
    Pdf(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Parse(error) => write!(formatter, "문서를 읽지 못했습니다: {error}"),
            Error::Pdf(detail) => write!(formatter, "PDF를 쓰지 못했습니다: {detail}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Parse(error) => Some(error),
            Error::Pdf(_) => None,
        }
    }
}

impl From<hwp_core::Fatal> for Error {
    fn from(error: hwp_core::Fatal) -> Self {
        Error::Parse(error)
    }
}

pub struct Output {
    pub pdf: Vec<u8>,
    pub pages: usize,
    pub warnings: Vec<Warning>,
}

pub fn to_pdf(bytes: &[u8], password: Option<&str>, fonts: &mut FontBook) -> Result<Output, Error> {
    Ok(convert(bytes, password, fonts, false)?.0)
}

pub fn to_pdf_with_components(
    bytes: &[u8],
    password: Option<&str>,
    fonts: &mut FontBook,
) -> Result<(Output, Vec<components::PageComponents>), Error> {
    convert(bytes, password, fonts, true)
}

fn convert(
    bytes: &[u8],
    password: Option<&str>,
    fonts: &mut FontBook,
    record: bool,
) -> Result<(Output, Vec<components::PageComponents>), Error> {
    let options = ParseOptions {
        password: password.map(str::to_string),
        ..ParseOptions::default()
    };
    let hwp_core::Parsed {
        document, warnings, ..
    } = hwp_core::parse(bytes, &options)?;
    let (pages, components) = if record {
        render_with_components(&document, fonts)
    } else {
        (render(&document, fonts), Vec::new())
    };
    drop(document);
    let count = pages.len();
    let pdf = pdf::write(pages, fonts).map_err(Error::Pdf)?;
    let output = Output {
        pdf,
        pages: count,
        warnings,
    };
    Ok((output, components))
}

pub fn render_pdf(
    bytes: &[u8],
    password: Option<&str>,
    fonts: &mut FontBook,
) -> Result<Vec<u8>, Error> {
    Ok(to_pdf(bytes, password, fonts)?.pdf)
}

#![forbid(unsafe_code)]

pub mod annotation_export;
pub mod files;
mod image_header;
pub mod inline_edit;
pub mod markdown;
pub mod notes;
pub mod notes_pdf;
pub mod pdf;
pub mod view;

use fonts::FontBook;
use hwp_core::{ParseOptions, Warning};
pub use ttoryeot_layout::{
    ParagraphCache, components, fonts, lang_of, profile, render, render_components_only,
    render_with_components, scene, subst,
};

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

impl Error {
    pub fn user_message(&self) -> &'static str {
        use hwp_core::Fatal;
        match self {
            Self::Parse(Fatal::NotHwp) => {
                "한글 문서 형식으로 읽을 수 없는 파일이니 원본을 확인하거나 한/글에서 HWPX로 저장해 열어 주세요."
            }
            Self::Parse(Fatal::Hwp3Unsupported) => {
                "옛 한글 3.0 문서는 아직 열 수 없으니 한/글에서 HWPX로 저장해 열어 주세요."
            }
            Self::Parse(Fatal::HwpmlUnsupported) => {
                "이 HWPML 문서는 아직 읽을 수 없으니 한/글에서 HWPX로 저장해 열어 주세요."
            }
            Self::Parse(Fatal::PasswordProtected) => {
                "암호로 보호된 문서이니 문서 암호를 입력해 주세요."
            }
            Self::Parse(Fatal::WrongPassword) => {
                "문서 암호가 맞지 않으니 다시 확인해 입력해 주세요."
            }
            Self::Parse(Fatal::UnsupportedEncryption(_)) => {
                "아직 지원하지 않는 암호 방식이니 한/글에서 암호를 해제한 사본을 저장해 열어 주세요."
            }
            Self::Parse(Fatal::CorruptDocument(_)) => {
                "문서 데이터가 손상되었거나 너무 복잡해 읽을 수 없으니 원본을 다시 받거나 한/글에서 HWPX로 저장해 열어 주세요."
            }
            Self::Parse(Fatal::NoReadableSection) => {
                "문서에 읽을 수 있는 본문이 없으니 원본을 확인하거나 한/글에서 HWPX로 저장해 열어 주세요."
            }
            Self::Parse(Fatal::Internal(_)) => {
                "문서를 처리하는 중 문제가 생겼으니 다시 열거나 한/글에서 HWPX로 저장해 열어 주세요."
            }
            Self::Pdf(_) => {
                "문서를 화면에 그리지 못했으니 다시 열거나 한/글에서 HWPX로 저장해 열어 주세요."
            }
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
        document,
        mut warnings,
        ..
    } = hwp_core::parse(bytes, &options)?;
    let (pages, components) = if record {
        render_with_components(&document, fonts)
    } else {
        (render(&document, fonts), Vec::new())
    };
    pdf::warn_invalid_headers(&document, &mut warnings);
    drop(document);
    let count = pages.len();
    let pdf = pdf::write_with_warnings(pages, fonts, None, &mut warnings).map_err(Error::Pdf)?;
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

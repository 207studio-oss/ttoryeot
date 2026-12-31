const CFB_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const HWP3_MAGIC: &[u8] = b"HWP Document File V3";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Cfb,
    Zip,
    Hwp3,
    Hwpml,
    Rtf,
    Unknown,
}

pub fn detect(bytes: &[u8]) -> Format {
    if bytes.starts_with(&CFB_MAGIC) {
        return Format::Cfb;
    }
    if hwp_hwpx::zip::has_signature(bytes) {
        return Format::Zip;
    }
    if bytes.starts_with(HWP3_MAGIC) {
        return Format::Hwp3;
    }
    if hwp_hwpml::has_signature(bytes) {
        return Format::Hwpml;
    }
    if ttoryeot_rtf::has_signature(bytes) {
        return Format::Rtf;
    }
    Format::Unknown
}

pub fn is_hwpx(bytes: &[u8]) -> bool {
    detect(bytes) == Format::Zip && !ttoryeot_docx::is_docx_zip(bytes)
}

pub fn format_name(bytes: &[u8]) -> &'static str {
    match detect(bytes) {
        Format::Cfb => {
            if ttoryeot_doc::is_doc_cfb(bytes) {
                "doc"
            } else if ttoryeot_docx::is_encrypted_ooxml_cfb(bytes) {
                "docx"
            } else {
                "hwp5"
            }
        }
        Format::Zip => {
            if ttoryeot_docx::is_docx_zip(bytes) {
                "docx"
            } else {
                "hwpx"
            }
        }
        Format::Hwp3 => "hwp3",
        Format::Hwpml => "hwpml",
        Format::Rtf => "rtf",
        Format::Unknown => "unknown",
    }
}

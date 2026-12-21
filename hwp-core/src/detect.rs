pub use hwp_model::Format;

const CFB_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const ZIP_MAGIC: [u8; 4] = [b'P', b'K', 3, 4];
const HWP3_MAGIC: &[u8] = b"HWP Document File V3";

pub fn detect(bytes: &[u8]) -> Format {
    if bytes.starts_with(&CFB_MAGIC) {
        return Format::Cfb;
    }
    if bytes.starts_with(&ZIP_MAGIC) {
        return Format::Zip;
    }
    if bytes.starts_with(HWP3_MAGIC) {
        return Format::Hwp3;
    }
    crate::hwpml::detect(bytes)
}

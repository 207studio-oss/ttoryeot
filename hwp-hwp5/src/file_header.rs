use std::io::{Read, Seek};

use cfb::CompoundFile;

use hwp_model::report::Fatal;

use super::reader::BinReader;
use super::{collect_streams, container, StreamSet};

const STREAM_NAME: &str = "FileHeader";
const SIGNATURE: &[u8] = b"HWP Document File";
const MIN_LEN: usize = 40;
const ENCRYPT_VERSION_END: usize = 48;
const MAJOR_VERSION: u32 = 5;
const COMPRESSED: u32 = 0x1;
const PASSWORD: u32 = 0x2;
const DISTRIBUTION: u32 = 0x4;
const DRM: u32 = 0x10;
const CERTIFICATE_ENCRYPTION: u32 = 0x100;
const CERTIFICATE_DRM: u32 = 0x400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protection {
    None,
    Password,
    Drm,
    CertificateEncryption,
    CertificateDrm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileHeader {
    pub version: u32,
    pub compressed: bool,
    pub distribution: bool,
    pub protection: Protection,
    pub(crate) encrypt_version: Option<u32>,
}

impl FileHeader {
    pub fn probe(bytes: &[u8]) -> Result<Self, Fatal> {
        let mut file = container::open(bytes)?;
        let streams = collect_streams(&file, bytes.len());
        Self::read(&mut file, &streams)
    }

    pub(crate) fn read<R: Read + Seek>(
        file: &mut CompoundFile<R>,
        streams: &StreamSet,
    ) -> Result<Self, Fatal> {
        let stream = streams.read(file, STREAM_NAME)?.ok_or(Fatal::NotHwp)?;
        Self::parse(&stream.data)
    }

    fn parse(data: &[u8]) -> Result<Self, Fatal> {
        if data.len() < MIN_LEN || !data.starts_with(SIGNATURE) {
            return Err(Fatal::NotHwp);
        }
        let mut reader = BinReader::at(data, 32);
        let version = reader.u32();
        if version >> 24 != MAJOR_VERSION {
            return Err(Fatal::NotHwp);
        }
        let flags = reader.u32();
        let protection = [
            (DRM, Protection::Drm),
            (CERTIFICATE_ENCRYPTION, Protection::CertificateEncryption),
            (CERTIFICATE_DRM, Protection::CertificateDrm),
            (PASSWORD, Protection::Password),
        ]
        .into_iter()
        .find(|(bit, _)| flags & bit != 0)
        .map_or(Protection::None, |(_, protection)| protection);
        Ok(Self {
            version,
            compressed: flags & COMPRESSED != 0,
            distribution: flags & DISTRIBUTION != 0,
            protection,
            encrypt_version: (data.len() >= ENCRYPT_VERSION_END)
                .then(|| BinReader::at(data, 44).u32()),
        })
    }

    pub(crate) fn needs_password(&self) -> Result<bool, Fatal> {
        let scheme = match self.protection {
            Protection::None => return Ok(false),
            Protection::Password => return Ok(true),
            Protection::Drm => "DRM",
            Protection::CertificateEncryption => "certificate encryption",
            Protection::CertificateDrm => "certificate DRM",
        };
        Err(Fatal::UnsupportedEncryption(format!(
            "HWP5 {scheme} is not supported"
        )))
    }
}

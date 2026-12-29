use crate::golden::Kind;
use hwp_core::hwp5::file_header::{self, FileHeader};
use hwp_core::hwpx;
use hwp_core::{Fatal, ParseOptions, parse};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protection {
    None,
    Distribution,
    Password,
}

pub struct Opened {
    pub kind: Kind,
    pub protection: Protection,
    pub result: Result<(), Fatal>,
}

pub fn open(path: &Path, kind: Kind, password: Option<&str>) -> Opened {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            return Opened {
                kind,
                protection: Protection::None,
                result: Err(Fatal::Internal(format!("read: {}", error.kind()))),
            };
        }
    };
    let options = ParseOptions {
        password: password.map(str::to_string),
        ..ParseOptions::default()
    };
    Opened {
        kind,
        protection: protection(&bytes),
        result: parse(&bytes, &options).map(|_| ()),
    }
}

fn protection(bytes: &[u8]) -> Protection {
    match FileHeader::probe(bytes) {
        Ok(header) if header.protection == file_header::Protection::Password => {
            Protection::Password
        }
        Ok(header) if header.distribution => Protection::Distribution,
        Ok(_) => Protection::None,
        Err(_) => match hwpx::protection(bytes) {
            Ok(hwpx::Protection::Password | hwpx::Protection::Unsupported) => Protection::Password,
            Ok(hwpx::Protection::None) | Err(_) => Protection::None,
        },
    }
}

#[derive(Serialize, Default)]
pub struct Counts {
    pub files: usize,
    pub opened: usize,
    pub distribution: Tally,
    pub password: Tally,
    pub fatal: BTreeMap<&'static str, usize>,
}

#[derive(Serialize, Default)]
pub struct Tally {
    pub opened: usize,
    pub total: usize,
}

#[derive(Serialize, Default)]
pub struct Report {
    pub all: Counts,
    pub by_format: BTreeMap<&'static str, Counts>,
}

impl Counts {
    fn add(&mut self, opened: &Opened) {
        self.files += 1;
        let ok = opened.result.is_ok();
        self.opened += usize::from(ok);
        let tally = match opened.protection {
            Protection::None => None,
            Protection::Distribution => Some(&mut self.distribution),
            Protection::Password => Some(&mut self.password),
        };
        if let Some(tally) = tally {
            tally.total += 1;
            tally.opened += usize::from(ok);
        }
        if let Err(fatal) = &opened.result {
            *self.fatal.entry(fatal.kind()).or_default() += 1;
        }
    }
}

impl Report {
    pub fn add(&mut self, opened: &Opened) {
        self.all.add(opened);
        self.by_format
            .entry(opened.kind.label())
            .or_default()
            .add(opened);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored_zip(name: &str, data: &[u8]) -> Vec<u8> {
        let crc = !data.iter().fold(u32::MAX, |crc, byte| {
            (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
                (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg())
            })
        });
        let size = data.len() as u32;
        let shared = [
            &[20, 0, 0, 0, 0, 0, 0, 0, 0, 0][..],
            &crc.to_le_bytes(),
            &size.to_le_bytes(),
            &size.to_le_bytes(),
            &(name.len() as u16).to_le_bytes(),
            &[0, 0],
        ]
        .concat();
        let local = [b"PK\x03\x04", &shared[..], name.as_bytes(), data].concat();
        let central = [
            b"PK\x01\x02",
            &[20, 0][..],
            &shared,
            &[0; 14],
            name.as_bytes(),
        ]
        .concat();
        let end = [
            b"PK\x05\x06",
            &[0, 0, 0, 0, 1, 0, 1, 0][..],
            &(central.len() as u32).to_le_bytes(),
            &(local.len() as u32).to_le_bytes(),
            &[0, 0],
        ]
        .concat();
        [local, central, end].concat()
    }

    fn manifest_protection(entry: &str) -> Protection {
        let manifest = format!(
            r#"<manifest><file-entry full-path="BinData/encryption-data.png">{entry}</file-entry></manifest>"#
        );
        protection(&stored_zip("META-INF/manifest.xml", manifest.as_bytes()))
    }

    #[test]
    fn only_an_encryption_element_makes_a_manifest_password_protected() {
        assert_eq!(manifest_protection(""), Protection::None);
        assert_eq!(
            manifest_protection("<encryption-data/>"),
            Protection::Password
        );
    }

    #[test]
    fn hwp5_password_header_is_reported_as_password_protected() {
        let bytes = include_bytes!("../../hwp-core/tests/fixtures/synthetic-password-v0.hwp");
        assert_eq!(protection(bytes), Protection::Password);
    }
}

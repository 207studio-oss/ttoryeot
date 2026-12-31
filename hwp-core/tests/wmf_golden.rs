#[path = "support/mod.rs"]
mod support;

use std::fs;

use hwp_core::detect::{detect, Format};
use hwp_core::hwp5::{docinfo, record};
use hwp_core::hwpx::zip::MiniZip;
use hwp_core::{parse, Document, ParseOptions, Parsed, WarningKind};
use support::golden::{
    corpus_dir, corpus_files, open_hwp5, read_records_stream, write_report, Depth,
};

fn check_bmp(bytes: &[u8]) {
    assert!(bytes.starts_with(b"BM"), "invalid BMP signature");
    assert!(bytes.len() >= 26, "truncated BMP header");
    let size = u32::from_le_bytes(bytes[2..6].try_into().expect("BMP size")) as usize;
    let offset = u32::from_le_bytes(bytes[10..14].try_into().expect("BMP offset")) as usize;
    let dib_size = u32::from_le_bytes(bytes[14..18].try_into().expect("DIB size")) as usize;
    assert!(size == bytes.len(), "invalid BMP size");
    assert!(bytes[6..10] == [0; 4], "invalid BMP reserved fields");
    assert!(
        matches!(dib_size, 12 | 40 | 52 | 56 | 108 | 124),
        "invalid DIB header"
    );
    assert!(
        offset >= 14 + dib_size && offset < size,
        "invalid BMP pixel offset"
    );
}

fn count_blob(
    parsed: &Parsed,
    id: &str,
    converted: &mut usize,
    vector: &mut usize,
    unsupported: &mut usize,
) {
    let blob = parsed
        .document
        .bins
        .iter()
        .find(|blob| blob.id == id)
        .expect("WMF blob retains its id");
    if blob.data.starts_with(b"BM") {
        check_bmp(&blob.data);
        *converted += 1;
    } else if hwp_core::metafile::parse(&blob.data).is_ok()
        || parsed.warnings.iter().any(|warning| {
            warning.kind == WarningKind::UnsupportedObject
                && warning.detail == format!("{id}: WMF vector-only")
        })
    {
        *vector += 1;
    } else {
        *unsupported += 1;
    }
}

#[test]
fn golden_wmf_conversion_counts() {
    let Some(dir) = corpus_dir() else {
        return;
    };
    let files = corpus_files(&dir, &["hwp", "hwpx"], Depth::Recursive);
    assert!(!files.is_empty(), "corpus has no HWP files");
    let (mut total, mut converted, mut vector, mut unsupported) = (0, 0, 0, 0);
    for path in files {
        let bytes = fs::read(&path).expect("read corpus input");
        match detect(&bytes) {
            Format::Cfb => {
                let Some((mut file, header)) = open_hwp5(&bytes) else {
                    continue;
                };
                if !file.is_stream("/DocInfo") {
                    continue;
                }
                let info = read_records_stream(&mut file, &header, "/DocInfo");
                let (records, _) = record::parse_checked(&info, None);
                let descriptors = docinfo::parse_doc_info(
                    &records,
                    header.version,
                    &mut Document::default(),
                    &mut Vec::new(),
                );
                let wmf_ids: Vec<_> = descriptors
                    .names
                    .iter()
                    .filter_map(|(index, name)| {
                        name.rsplit_once('.')
                            .filter(|(_, ext)| ext.eq_ignore_ascii_case("wmf"))
                            .map(|_| format!("bin{index}"))
                    })
                    .collect();
                if wmf_ids.is_empty() {
                    continue;
                }
                let parsed =
                    parse(&bytes, &ParseOptions::default()).expect("parse WMF corpus document");
                for id in wmf_ids {
                    total += 1;
                    count_blob(&parsed, &id, &mut converted, &mut vector, &mut unsupported);
                }
            }
            Format::Zip => {
                let Some(zip) = MiniZip::new(&bytes) else {
                    continue;
                };
                let wmf_entries: Vec<&str> = zip
                    .entries()
                    .iter()
                    .filter_map(|entry| {
                        if !entry.name.starts_with("BinData/") {
                            return None;
                        }
                        let base = entry.name.rsplit('/').next()?;
                        let (stem, extension) = base.rsplit_once('.')?;
                        extension.eq_ignore_ascii_case("wmf").then_some(stem)
                    })
                    .collect();
                if wmf_entries.is_empty() {
                    continue;
                }
                let parsed = parse(&bytes, &ParseOptions::default())
                    .expect("parse HWPX WMF corpus document");
                for id in wmf_entries {
                    total += 1;
                    count_blob(&parsed, id, &mut converted, &mut vector, &mut unsupported);
                }
            }
            _ => {}
        }
    }
    let report = serde_json::json!({
        "wmf": total, "converted": converted, "vector": vector, "unsupported": unsupported
    });
    write_report("wmf.json", format!("{report}\n"));
    println!("{report}");
    assert_eq!(total, 8, "WMF corpus count changed");
    assert_eq!(unsupported, 0, "WMF is neither converted nor vector-only");
    assert_eq!(converted + vector, total);
}

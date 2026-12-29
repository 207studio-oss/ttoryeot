#[path = "support/mod.rs"]
mod support;

use std::collections::BTreeMap;
use std::fs;

use hwp_core::hwp5::record::Record;
use hwp_core::{parse, ParseOptions};
use serde_json::Value;
use support::golden::{
    corpus_dir, corpus_files, hancom_inputs, hancom_manifest, open_hwp5, section_records, Depth,
};

#[derive(Debug, Default, PartialEq)]
struct RawControls {
    page_nums: BTreeMap<(u32, usize, u16), usize>,
    hiding: BTreeMap<u32, usize>,
    auto_nums: BTreeMap<u32, usize>,
}

fn collect_raw(records: &[Record], counts: &mut RawControls) -> usize {
    let mut page_nums = 0;
    for record in records {
        if record.tag == 71 {
            let mut reader = record.reader();
            let id = reader.u32().to_be_bytes();
            let attr = reader.u32();
            match &id {
                b"pgnp" => {
                    let _ = reader.u16();
                    let _ = reader.u16();
                    let _ = reader.u16();
                    let key = (attr, record.data.len(), reader.u16());
                    *counts.page_nums.entry(key).or_default() += 1;
                    page_nums += 1;
                }
                b"pghd" => *counts.hiding.entry(attr).or_default() += 1,
                b"atno" => *counts.auto_nums.entry(attr).or_default() += 1,
                _ => {}
            }
        }
        page_nums += collect_raw(&record.children, counts);
    }
    page_nums
}

fn count_page_nums(value: &Value) -> usize {
    match value {
        Value::Object(fields) => {
            usize::from(fields.get("t").and_then(Value::as_str) == Some("pageNum"))
                + fields.values().map(count_page_nums).sum::<usize>()
        }
        Value::Array(children) => children.iter().map(count_page_nums).sum(),
        _ => 0,
    }
}

fn document_page_nums(bytes: &[u8]) -> usize {
    let parsed = parse(bytes, &ParseOptions::default())
        .unwrap_or_else(|fatal| panic!("configured document parse failed: {}", fatal.kind()));
    parsed
        .document
        .sections
        .iter()
        .map(|section| {
            let paragraphs =
                serde_json::to_value(&section.paragraphs).expect("serialize paragraphs");
            count_page_nums(&paragraphs)
        })
        .sum()
}

#[test]
fn golden_f4_page_number_controls() {
    let Some(dir) = corpus_dir() else {
        return;
    };
    let files = corpus_files(&dir, &["hwp"], Depth::Recursive);
    assert!(!files.is_empty(), "corpus has no HWP files");
    let mut counts = RawControls::default();
    let mut documents = 0;
    for path in files {
        let bytes = fs::read(path).expect("read configured corpus document");
        let Some((mut file, header)) = open_hwp5(&bytes) else {
            continue;
        };
        if header.flags & 6 != 0 {
            continue;
        }
        let mut raw_page_nums = 0;
        for records in section_records(&mut file, &header) {
            raw_page_nums += collect_raw(&records, &mut counts);
        }
        if raw_page_nums > 0 {
            assert_eq!(
                document_page_nums(&bytes),
                raw_page_nums,
                "pgnp controls were lost"
            );
            documents += 1;
        }
    }
    println!("documents={documents}");
    for ((attr, size, side), count) in &counts.page_nums {
        println!(
            "pgnp_attr={attr},size={size},format={},position={},side={side},count={count}",
            attr & 0xFF,
            (attr >> 8) & 0xF
        );
    }
    for (attr, count) in &counts.hiding {
        println!("pghd_attr={attr},count={count}");
    }
    for (attr, count) in &counts.auto_nums {
        println!(
            "atno_attr={attr},kind={},format={},supscript={},count={count}",
            attr & 0xF,
            (attr >> 4) & 0xFF,
            (attr >> 12) & 1
        );
    }
    assert_eq!(documents, 23);
    let mut page_nums = BTreeMap::new();
    for ((attr, size, side), count) in counts.page_nums {
        *page_nums.entry((attr & 0xFFF, size, side)).or_insert(0) += count;
    }
    assert_eq!(
        page_nums,
        BTreeMap::from([((0, 16, 45), 1), ((5 << 8, 16, 45), 37)])
    );
    assert_eq!(counts.hiding, BTreeMap::from([(32, 22)]));
    let mut auto_nums = BTreeMap::new();
    for (attr, count) in counts.auto_nums {
        *auto_nums.entry(attr & 0x1FFF).or_insert(0) += count;
    }
    assert_eq!(auto_nums, BTreeMap::from([(0, 23), (1, 1)]));
}

#[test]
fn golden_f4_manifest_has_page_number_documents() {
    let Some(dir) = corpus_dir() else {
        return;
    };
    let Some(manifest) = hancom_manifest() else {
        return;
    };
    let inputs = hancom_inputs(&manifest, &dir);
    let page_number_documents = inputs
        .values()
        .filter(|path| {
            let bytes = fs::read(path).expect("read configured corpus document");
            document_page_nums(&bytes) > 0
        })
        .count();
    assert!(
        page_number_documents > 0,
        "no page-number documents in Hancom set"
    );
    println!(
        "documents={},page_number_documents={page_number_documents}",
        inputs.len()
    );
}

#[test]
fn raw_and_model_counts_visit_nested_controls() {
    let nested = Record {
        tag: 71,
        level: 1,
        data: [
            u32::from_be_bytes(*b"pgnp").to_le_bytes().as_slice(),
            &(5u32 << 8).to_le_bytes(),
            &[0, 0, 0, 0, 0, 0, 45, 0],
        ]
        .concat(),
        children: vec![],
    };
    let parent = Record {
        tag: 66,
        level: 0,
        data: vec![],
        children: vec![nested],
    };
    let mut counts = RawControls::default();
    assert_eq!(collect_raw(&[parent], &mut counts), 1);
    assert_eq!(counts.page_nums, BTreeMap::from([((5 << 8, 16, 45), 1)]));
    assert_eq!(
        count_page_nums(
            &serde_json::json!({"runs":[{"items":[{"t":"pageNum","v":{}},{"t":"header","v":{"paragraphs":[{"items":[{"t":"pageNum","v":{}}]}]}}]}]})
        ),
        2
    );
}

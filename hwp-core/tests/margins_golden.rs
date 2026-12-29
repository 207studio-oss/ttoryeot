#[path = "support/mod.rs"]
mod support;

use std::fs;

use hwp_core::detect::{detect, Format};
use hwp_core::hwp5::record::Record;
use hwp_core::hwpx::{dom, zip::MiniZip};
use hwp_core::{parse, ParseOptions};
use serde::Serialize;
use serde_json::Value;
use support::golden::{corpus_dir, corpus_files, open_hwp5, section_records, write_report, Depth};

#[derive(Default, Serialize)]
struct Distribution {
    hwp5: [[usize; 2]; 2],
    hwpx: [[usize; 2]; 2],
    hwpx_missing_attribute: [usize; 2],
    skipped: usize,
    documents: usize,
}

fn hwp5_cells(records: &[Record], counts: &mut Distribution) {
    for record in records {
        if record.tag == 71 && record.data.starts_with(b" lbt") {
            if let Some(index) = record.children.iter().position(|child| child.tag == 77) {
                let table = &record.children[index].data;
                assert!(table.len() >= 18, "short corpus TABLE record");
                for cell in record.children[index + 1..]
                    .iter()
                    .filter(|child| child.tag == 72)
                {
                    assert!(cell.data.len() >= 34, "short corpus cell LIST_HEADER");
                    let attr = u32::from_le_bytes(cell.data[4..8].try_into().unwrap());
                    let specified = usize::from(attr & 0x0001_0000 != 0);
                    let differs = usize::from(cell.data[24..32] != table[10..18]);
                    counts.hwp5[specified][differs] += 1;
                }
            }
        }
        hwp5_cells(&record.children, counts);
    }
}

fn xml_margins(node: Option<&dom::Node>) -> [f64; 4] {
    ["left", "right", "top", "bottom"]
        .map(|name| node.and_then(|node| node.num(name)).unwrap_or(0.0))
}

fn hwpx_cells(node: &dom::Node, counts: &mut Distribution) {
    if node.name == "tbl" {
        let inherited = xml_margins(node.first("inMargin"));
        for cell in node.all("tr").flat_map(|row| row.all("tc")) {
            let own = cell.first("cellMargin");
            if let Some(attr) = cell.attr("hasMargin") {
                let specified = usize::from(matches!(attr, "1" | "true"));
                let differs = usize::from(xml_margins(own) != inherited);
                counts.hwpx[specified][differs] += 1;
            } else {
                counts.hwpx_missing_attribute[usize::from(own.is_some())] += 1;
            }
        }
    }
    for child in &node.children {
        hwpx_cells(child, counts);
    }
}

fn raw_hwp5(bytes: &[u8], counts: &mut Distribution) -> bool {
    let Some((mut file, header)) = open_hwp5(bytes) else {
        return false;
    };
    if header.flags & 6 != 0 {
        return false;
    }
    let sections = section_records(&mut file, &header);
    assert!(!sections.is_empty(), "HWP5 corpus document has no sections");
    for records in sections {
        hwp5_cells(&records, counts);
    }
    true
}

fn check_inherited(value: &Value) -> usize {
    match value {
        Value::Object(fields) => {
            let mut cells = 0;
            if let Some(inherited) = fields.get("inMargins") {
                for cell in fields["cells"].as_array().expect("table cells") {
                    if cell["hasMargin"] == false {
                        assert_eq!(cell["margins"], *inherited, "cell did not inherit margins");
                    }
                    cells += 1;
                }
            }
            cells + fields.values().map(check_inherited).sum::<usize>()
        }
        Value::Array(values) => values.iter().map(check_inherited).sum(),
        _ => 0,
    }
}

#[test]
fn golden_f10_margin_distribution() {
    let Some(dir) = corpus_dir() else {
        return;
    };
    let mut counts = Distribution::default();
    for path in corpus_files(&dir, &["hwp", "hwpx"], Depth::Recursive) {
        let bytes = fs::read(path).expect("read corpus document");
        match detect(&bytes) {
            Format::Cfb if raw_hwp5(&bytes, &mut counts) => {}
            Format::Zip => {
                let zip = MiniZip::new(&bytes).expect("read HWPX ZIP");
                if zip.read("META-INF/manifest.xml").is_some_and(|manifest| {
                    manifest
                        .windows(b"encryption-data".len())
                        .any(|part| part == b"encryption-data")
                }) {
                    counts.skipped += 1;
                    continue;
                }
                for entry in zip.entries() {
                    if entry
                        .name
                        .strip_prefix("Contents/section")
                        .and_then(|name| name.strip_suffix(".xml"))
                        .is_some_and(|index| {
                            !index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit())
                        })
                    {
                        let xml = zip.read_entry(entry).expect("read HWPX section");
                        let root = dom::parse(&xml).expect("parse HWPX section XML");
                        hwpx_cells(&root, &mut counts);
                    }
                }
            }
            _ => {
                counts.skipped += 1;
                continue;
            }
        }
        let parsed = parse(&bytes, &ParseOptions::default())
            .unwrap_or_else(|fatal| panic!("configured corpus parse failed: {}", fatal.kind()));
        let value =
            serde_json::to_value(parsed.document).expect("serialize document for margin checks");
        check_inherited(&value);
        counts.documents += 1;
    }
    assert!(counts.documents > 0, "no corpus documents checked");
    for bins in [&counts.hwp5, &counts.hwpx] {
        assert!(
            bins[0][1] > 0 && bins[1][1] > 0,
            "missing specified or inherited differing margins"
        );
    }
    write_report("f10-margins.json", serde_json::to_vec(&counts).unwrap());
    println!("documents={}", counts.documents);
}

#[test]
fn margin_report_counts_raw_flags_and_nested_cells() {
    let mut table = vec![0; 18];
    for (index, margin) in [10i16, 20, 30, 40].iter().enumerate() {
        table[10 + index * 2..12 + index * 2].copy_from_slice(&margin.to_le_bytes());
    }
    let cell = |attr: u32, equal: bool| {
        let mut data = vec![0; 34];
        data[4..8].copy_from_slice(&attr.to_le_bytes());
        if equal {
            data[24..32].copy_from_slice(&table[10..18]);
        }
        Record {
            tag: 72,
            level: 2,
            data,
            children: vec![],
        }
    };
    let children = vec![
        cell(0, false),
        Record {
            tag: 77,
            level: 2,
            data: table.clone(),
            children: vec![],
        },
        cell(0, true),
        cell(0, false),
        cell(1 << 16, true),
        cell(1 << 16, false),
        cell((1 << 17) | (1 << 18), false),
    ];
    let nested = Record {
        tag: 71,
        level: 1,
        data: b" lbt".to_vec(),
        children,
    };
    let mut counts = Distribution::default();
    hwp5_cells(
        &[Record {
            tag: 66,
            level: 0,
            data: vec![],
            children: vec![nested],
        }],
        &mut counts,
    );
    assert_eq!(counts.hwp5, [[1, 2], [1, 1]]);
    let xml = br#"<sec><tbl><inMargin left="10"/><tr>
<tc hasMargin="0"><cellMargin left="20"/></tc>
<tc hasMargin="1"><cellMargin left="20"/></tc>
<tc hasMargin="true"><cellMargin left="10"/></tc>
<tc/><tc><cellMargin left="20"/></tc>
</tr></tbl></sec>"#;
    hwpx_cells(&dom::parse(xml).unwrap(), &mut counts);
    assert_eq!(counts.hwpx, [[0, 1], [1, 1]]);
    assert_eq!(counts.hwpx_missing_attribute, [1, 1]);
    let value = serde_json::json!({"nested": [{
        "inMargins": {"left": 10}, "cells": [{"hasMargin": false, "margins": {"left": 10}}]
    }]});
    assert_eq!(check_inherited(&value), 1);
}

#[test]
fn margin_report_reads_compressed_and_plain_hwp5_sections() {
    let mut table = vec![0; 18];
    table[10..12].copy_from_slice(&10i16.to_le_bytes());
    let mut cell = vec![0; 34];
    cell[4..8].copy_from_slice(&0x0001_0000u32.to_le_bytes());
    let mut body = support::rec::record(71, 0, b" lbt");
    body.extend(support::rec::record(77, 1, &table));
    body.extend(support::rec::record(72, 1, &cell));
    for flags in [0u32, 1, 2, 4] {
        let mut header = vec![0; 40];
        header[..17].copy_from_slice(b"HWP Document File");
        header[32..36].copy_from_slice(&[0, 5, 0, 5]);
        header[36..40].copy_from_slice(&flags.to_le_bytes());
        let section = if flags & 1 == 0 {
            body.clone()
        } else {
            support::cfbw::compress(&body)
        };
        let bytes = support::cfbw::build(&[
            ("FileHeader".into(), header),
            ("BodyText/Section0".into(), section),
            ("BodyText/NotASection".into(), vec![0xFF]),
        ]);
        let mut counts = Distribution::default();
        assert_eq!(raw_hwp5(&bytes, &mut counts), flags & 6 == 0);
        assert_eq!(counts.hwp5[1][1], usize::from(flags & 6 == 0));
    }
}

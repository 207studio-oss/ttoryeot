#[path = "support/mod.rs"]
mod support;

use std::collections::BTreeMap;
use std::fs;

use hwp_core::probe::shape_fill_distribution;
use hwp_core::{parse, ParseOptions};
use serde::Serialize;
use support::golden::{corpus_dir, corpus_files, write_report, Depth};

#[derive(Default, Serialize)]
struct Counts {
    documents: usize,
    parsed: usize,
    fatal: usize,
    shapes: usize,
    solid: usize,
    gradient: usize,
    image: usize,
    unfilled: usize,
}

#[test]
fn golden_f12_shape_fill_distribution() {
    let Some(dir) = corpus_dir() else {
        return;
    };
    let inputs = corpus_files(&dir, &["hwp", "hwpx"], Depth::Recursive);
    assert!(!inputs.is_empty(), "no HWP/HWPX corpus inputs");
    let mut report: BTreeMap<&str, Counts> = BTreeMap::new();
    for path in inputs {
        let format = if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("hwpx"))
        {
            "hwpx"
        } else {
            "hwp5"
        };
        let counts = report.entry(format).or_default();
        counts.documents += 1;
        let bytes = fs::read(path).expect("read corpus input");
        match parse(&bytes, &ParseOptions::default()) {
            Ok(parsed) => {
                counts.parsed += 1;
                let fills = shape_fill_distribution(&parsed.document);
                counts.shapes += fills.shapes;
                counts.solid += fills.solid;
                counts.gradient += fills.gradient;
                counts.image += fills.image;
                counts.unfilled += fills.unfilled;
            }
            Err(_) => counts.fatal += 1,
        }
    }
    let report = serde_json::to_string(&report).expect("serialize numeric shape report");
    write_report("shape-fills.json", format!("{report}\n"));
    println!("{report}");
}

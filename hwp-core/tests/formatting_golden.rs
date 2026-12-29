#[path = "support/mod.rs"]
mod support;

use std::fs;

use hwp_core::{parse, ParseOptions};
use support::golden::{corpus_dir, hancom_inputs, hancom_manifest};

#[test]
fn golden_f13_manifest_documents_parse() {
    let Some(dir) = corpus_dir() else {
        return;
    };
    let Some(manifest) = hancom_manifest() else {
        return;
    };
    let inputs = hancom_inputs(&manifest, &dir);
    for path in inputs.values() {
        let bytes = fs::read(path).expect("read configured corpus document");
        parse(&bytes, &ParseOptions::default())
            .unwrap_or_else(|fatal| panic!("configured document parse failed: {}", fatal.kind()));
    }
    println!("documents={}", inputs.len());
}

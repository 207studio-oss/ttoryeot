#[path = "support/mod.rs"]
mod support;

use serde_json::Value;
use support::golden::{corpus_dir, corpus_files, parse_unless_allowed, Depth};

const WRAPS: [&str; 6] = [
    "SQUARE",
    "TIGHT",
    "THROUGH",
    "TOP_AND_BOTTOM",
    "BEHIND_TEXT",
    "IN_FRONT_OF_TEXT",
];

fn count_wraps(value: &Value, counts: &mut [usize; 6]) {
    match value {
        Value::Object(fields) => {
            if let Some(wrap) = fields.get("textWrap") {
                let index = WRAPS
                    .iter()
                    .position(|name| wrap.as_str() == Some(name))
                    .expect("unknown text wrap in parsed position");
                counts[index] += 1;
            }
            for child in fields.values() {
                count_wraps(child, counts);
            }
        }
        Value::Array(children) => {
            for child in children {
                count_wraps(child, counts);
            }
        }
        _ => {}
    }
}

#[test]
fn golden_f9_text_wrap_distribution() {
    let Some(dir) = corpus_dir() else {
        return;
    };
    let mut counts = [0; 6];
    let mut documents = 0;
    for file in corpus_files(&dir, &["hwp"], Depth::TopLevel) {
        let Some(parsed) = parse_unless_allowed(&file) else {
            continue;
        };
        let value = serde_json::to_value(&parsed.document).expect("serialize parsed document");
        count_wraps(&value, &mut counts);
        documents += 1;
    }
    assert!(documents > 0, "no HWP5 documents were checked");
    assert!(
        counts[1..].iter().sum::<usize>() > 0,
        "textWrap is only SQUARE"
    );
    println!("documents={documents}");
    for (name, count) in WRAPS.iter().zip(counts) {
        println!("{name}={count}");
    }
}

#[test]
fn wrap_distribution_visits_nested_objects() {
    let value = serde_json::json!({
        "pos": {"textWrap": "SQUARE"},
        "paragraphs": [{"items": [
            {"pos": {"textWrap": "TOP_AND_BOTTOM"}},
            {"children": [{"pos": {"textWrap": "THROUGH"}}]}
        ]}]
    });
    let mut counts = [0; 6];
    count_wraps(&value, &mut counts);
    assert_eq!(counts, [1, 0, 1, 1, 0, 0]);
}

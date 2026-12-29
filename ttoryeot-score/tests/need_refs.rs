use std::fs;
use std::process::Command;

#[test]
fn relative_documents_and_root_resolve_to_the_same_tree() {
    let scratch = std::env::temp_dir().join(format!(
        "ttoryeot-score-need-refs-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(scratch.join("corpus")).unwrap();
    for name in ["corpus/done.hwp", "corpus/todo.hwp", "done.pdf"] {
        fs::write(scratch.join(name), b"").unwrap();
    }
    fs::write(
        scratch.join("manifest.json"),
        r#"{"docs": [{"input": "done.hwp", "reference": "done.pdf"}]}"#,
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ttoryeot-score"))
        .current_dir(&scratch)
        .args([
            "need-refs",
            "--documents",
            "corpus",
            "--manifest",
            "manifest.json",
            "--root",
            ".",
            "--out",
            "needed.txt",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let needed = fs::read_to_string(scratch.join("needed.txt")).unwrap();
    let listed: Vec<&str> = needed
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| line.split('\t').next().unwrap())
        .collect();
    assert_eq!(listed, ["corpus/todo.hwp"]);
    fs::remove_dir_all(scratch).unwrap();
}

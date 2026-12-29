use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use ttoryeot::notes::{self, Draft};
use ttoryeot::scene::Rect;

const DOCUMENT: &str = "two-processes.hwpx";
const READY: &str = "child-ready";

fn add(dir: &Path, comment: &str, inside: impl FnOnce()) {
    notes::update(dir, Path::new(DOCUMENT), |book| {
        inside();
        book.add(
            Draft {
                page: 1,
                area: true,
                bounds: Rect::new(1.0, 2.0, 3.0, 4.0),
                targets: Vec::new(),
                comment: comment.into(),
                replacement: None,
            },
            String::new(),
            0,
        )
        .unwrap();
    })
    .unwrap();
}

#[test]
#[ignore = "run by updates_from_two_processes_both_survive"]
fn second_process() {
    if Path::new("notes").is_dir() {
        std::fs::write(READY, "").unwrap();
        add(Path::new("notes"), "child", || ());
    }
}

#[test]
fn updates_from_two_processes_both_survive() {
    let dir = std::env::temp_dir().join(format!("ttoryeot-processes-{}", std::process::id()));
    let notes_dir = dir.join("notes");
    std::fs::create_dir_all(&notes_dir).unwrap();
    let mut child: Option<Child> = None;
    add(&notes_dir, "parent", || {
        let process = child.insert(
            Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "second_process", "--ignored"])
                .current_dir(&dir)
                .spawn()
                .unwrap(),
        );
        let started = Instant::now();
        while !dir.join(READY).exists() {
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "child never started"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(200));
        assert!(
            process.try_wait().unwrap().is_none(),
            "child was not locked out"
        );
    });
    assert!(child.unwrap().wait().unwrap().success());
    let book = notes::load(&notes_dir, Path::new(DOCUMENT)).unwrap();
    let comments: Vec<&str> = book
        .notes
        .iter()
        .map(|note| note.comment.as_str())
        .collect();
    assert_eq!(comments, ["parent", "child"]);
    std::fs::remove_dir_all(dir).unwrap();
}

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

use ttoryeot::files::{create_new_file, replace_file, replace_file_if_unchanged};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ttoryeot-files-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn entries(dir: &Path) -> usize {
    std::fs::read_dir(dir).unwrap().count()
}

#[test]
fn create_new_file_never_overwrites() {
    let dir = scratch("create");
    let path = dir.join("output.pdf");
    create_new_file(&path, b"first").unwrap();
    let error = create_new_file(&path, b"second").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read(&path).unwrap(), b"first");
    assert_eq!(entries(&dir), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn competing_creators_only_see_the_complete_winning_file() {
    let dir = scratch("competing");
    let path = dir.join("output.pdf");
    let barrier = std::sync::Barrier::new(4);
    std::thread::scope(|scope| {
        for byte in 0..4u8 {
            let (path, barrier) = (&path, &barrier);
            scope.spawn(move || {
                let bytes = vec![byte; 256 * 1024];
                barrier.wait();
                match create_new_file(path, &bytes) {
                    Ok(()) => assert_eq!(std::fs::read(path).unwrap(), bytes),
                    Err(error) => {
                        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
                        let winner = std::fs::read(path).unwrap();
                        assert_eq!(winner.len(), bytes.len());
                        assert_ne!(winner[0], byte);
                        assert!(winner.iter().all(|&value| value == winner[0]));
                    }
                }
            });
        }
    });
    assert_eq!(entries(&dir), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_stale_replace_is_refused() {
    let dir = scratch("stale");
    let path = dir.join("document.hwpx");
    std::fs::write(&path, b"read").unwrap();
    replace_file_if_unchanged(&path, b"edited", b"read").unwrap();
    let error = replace_file_if_unchanged(&path, b"stale", b"read").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WouldBlock);
    assert_eq!(std::fs::read(&path).unwrap(), b"edited");
    assert_eq!(entries(&dir), 1);
    std::fs::remove_file(&path).unwrap();
    let error = replace_file_if_unchanged(&path, b"stale", b"edited").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WouldBlock);
    assert_eq!(entries(&dir), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_failed_replace_leaves_no_temporary_file() {
    let dir = scratch("failed");
    let path = dir.join("occupied");
    std::fs::create_dir(&path).unwrap();
    assert!(replace_file(&path, b"content").is_err());
    assert_eq!(entries(&dir), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn planted_symlinks_and_existing_temporary_names_are_untouched() {
    let dir = scratch("planted");
    let victim = dir.join("victim");
    std::fs::write(&victim, b"victim").unwrap();
    let planted: Vec<PathBuf> = (0..100)
        .map(|sequence| dir.join(format!(".ttoryeot.{}.{sequence}.tmp", std::process::id())))
        .collect();
    for (index, path) in planted.iter().enumerate() {
        let linked = index % 2 == 0
            && Command::new("ln")
                .arg("-s")
                .arg(&victim)
                .arg(path)
                .status()
                .is_ok_and(|status| status.success());
        if !linked {
            std::fs::write(path, b"victim").unwrap();
        }
    }
    let path = dir.join("output");
    replace_file(&path, b"content").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"content");
    assert_eq!(std::fs::read(&victim).unwrap(), b"victim");
    for path in &planted {
        assert_eq!(std::fs::read(path).unwrap(), b"victim");
    }
    assert_eq!(entries(&dir), planted.len() + 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn replacing_keeps_permissions() {
    let dir = scratch("permissions");
    let path = dir.join("locked");
    std::fs::write(&path, b"before").unwrap();
    let mut permissions = std::fs::metadata(&path).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&path, permissions).unwrap();
    let replaced = replace_file(&path, b"after");
    assert!(replaced.is_ok() || std::path::MAIN_SEPARATOR == '\\');
    let expected: &[u8] = if replaced.is_ok() {
        b"after"
    } else {
        b"before"
    };
    assert_eq!(std::fs::read(&path).unwrap(), expected);
    assert!(std::fs::metadata(&path).unwrap().permissions().readonly());
    assert_eq!(entries(&dir), 1);
}

#[test]
fn concurrent_writers_never_mix_content() {
    let dir = scratch("concurrent");
    let path = dir.join("note.json");
    let barrier = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        for byte in 0..8u8 {
            let (path, barrier) = (&path, &barrier);
            scope.spawn(move || {
                let content = vec![byte; 64 * 1024];
                barrier.wait();
                for _ in 0..20 {
                    replace_file(path, &content).unwrap();
                }
            });
        }
    });
    let content = std::fs::read(&path).unwrap();
    assert_eq!(content.len(), 64 * 1024);
    assert!(content.iter().all(|byte| *byte == content[0]));
    assert_eq!(entries(&dir), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

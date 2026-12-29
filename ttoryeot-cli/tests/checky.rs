use serde_json::Value;
use std::{fs, process::Command};

const IMAGE_DOCUMENT: &[u8] = br#"<HWPML Version="2.91"><BODY><SECTION><P><TEXT><CONNECTLINE Type="1" StartX="0" StartY="0" EndX="10" EndY="10"><CONTROLPOINT X="10" Y="10" Type="26"/></CONNECTLINE></TEXT></P></SECTION></BODY>
<TAIL><BINDATASTORAGE><BINDATA Encoding="Base64" Compress="false" Id="1" Size="8">iVBORw0KGgo=</BINDATA></BINDATASTORAGE></TAIL></HWPML>"#;

#[test]
fn checky_refuses_an_asset_that_would_overwrite_the_input() {
    let dir = std::env::temp_dir().join(format!("checky-input-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let input = dir.join("0000_1.png");
    fs::write(&input, IMAGE_DOCUMENT).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_ttoryeot-checky"))
        .arg("--assets-dir")
        .arg(dir.join("new/.."))
        .arg(&input)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(fs::read(&input).unwrap(), IMAGE_DOCUMENT);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn checky_cli_exports_images_and_reports_unwritable_asset_destination() {
    let scratch = std::env::temp_dir().join(format!("ttoryeot-checky-test-{}", std::process::id()));
    fs::create_dir_all(&scratch).unwrap();
    let input = scratch.join("image.hml");
    let assets = scratch.join("assets");
    fs::write(&input, IMAGE_DOCUMENT).unwrap();
    let run = |dir| {
        Command::new(env!("CARGO_BIN_EXE_ttoryeot-checky"))
            .arg("--assets-dir")
            .arg(dir)
            .arg(&input)
            .output()
            .unwrap()
    };
    let result = run(&assets);
    assert!(result.status.success());
    let reply: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(reply["schema"], 1);
    assert_eq!(reply["ok"], true);
    assert_eq!(
        fs::read(assets.join(reply["assets"]["1"].as_str().unwrap())).unwrap(),
        b"\x89PNG\r\n\x1a\n"
    );
    let shape = &reply["document"]["sections"][0]["paragraphs"][0]["runs"][0]["items"][0]["v"];
    assert_eq!(shape["kind"], "line");
    assert_eq!(shape["connector"]["kind"], "STRAIGHT_ONEWAY");
    assert_eq!(shape["connector"]["controlPoints"][0]["type"], 26);
    let failure = run(&input);
    assert!(!failure.status.success());
    let reply: Value = serde_json::from_slice(&failure.stdout).unwrap();
    assert_eq!(reply["ok"], false);
    assert!(reply["fatal"].to_string().contains("asset export failed"));
    fs::remove_dir_all(scratch).unwrap();
}

fn checky() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ttoryeot-checky"));
    command.arg(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../hwp-core/tests/fixtures/synthetic.hwpx"
    ));
    command
}

#[test]
fn checky_rejects_an_unusable_password_variable() {
    const VARIABLE: &str = "TTORYEOT_CHECKY_PASSWORD";
    let mut unset = checky();
    unset.env_remove(VARIABLE);
    let mut empty = checky();
    empty.env(VARIABLE, "");
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut commands = vec![unset, empty];
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let mut binary = checky();
        binary.env(VARIABLE, std::ffi::OsStr::from_bytes(b"\xff"));
        commands.push(binary);
    }
    for mut command in commands {
        let result = command.args(["--password-env", VARIABLE]).output().unwrap();
        assert_eq!(result.status.code(), Some(2));
        assert!(result.stdout.is_empty());
        assert!(String::from_utf8_lossy(&result.stderr).contains(VARIABLE));
    }
}

#[test]
fn checky_fails_when_its_reply_cannot_be_delivered() {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let result = checky().stdout(writer).output().unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(String::from_utf8_lossy(&result.stderr), "");
}

#[cfg(unix)]
#[test]
fn checky_fails_when_stdout_cannot_be_written() {
    let path = std::env::temp_dir().join(format!("ttoryeot-checky-full-{}", std::process::id()));
    let result = Command::new("sh")
        .args(["-c", r#"trap "" XFSZ; ulimit -f 0; exec "$0" "$@""#])
        .arg(env!("CARGO_BIN_EXE_ttoryeot-checky"))
        .args(checky().get_args())
        .stdout(fs::File::create(&path).unwrap())
        .output()
        .unwrap();
    let _ = fs::remove_file(&path);
    assert_eq!(result.status.code(), Some(1));
}

#[test]
fn checky_refuses_a_second_input() {
    let result = checky().arg("second.hwpx").output().unwrap();
    assert_eq!(result.status.code(), Some(2));
    assert!(result.stdout.is_empty());
}

#[cfg(unix)]
#[test]
fn checky_replaces_a_symlinked_asset_without_touching_its_target() {
    let scratch =
        std::env::temp_dir().join(format!("ttoryeot-checky-symlink-{}", std::process::id()));
    let assets = scratch.join("assets");
    fs::create_dir_all(&assets).unwrap();
    let input = scratch.join("image.hml");
    fs::write(&input, IMAGE_DOCUMENT).unwrap();
    let run = || {
        let result = Command::new(env!("CARGO_BIN_EXE_ttoryeot-checky"))
            .arg("--assets-dir")
            .arg(&assets)
            .arg(&input)
            .output()
            .unwrap();
        assert!(result.status.success());
        let reply: Value = serde_json::from_slice(&result.stdout).unwrap();
        assets.join(reply["assets"]["1"].as_str().unwrap())
    };
    let asset = run();
    let target = scratch.join("target");
    fs::write(&target, b"untouched").unwrap();
    fs::remove_file(&asset).unwrap();
    std::os::unix::fs::symlink(&target, &asset).unwrap();
    run();
    assert_eq!(fs::read(&target).unwrap(), b"untouched");
    assert!(fs::symlink_metadata(&asset).unwrap().file_type().is_file());
    assert_eq!(fs::read(&asset).unwrap(), b"\x89PNG\r\n\x1a\n");
    fs::remove_dir_all(scratch).unwrap();
}

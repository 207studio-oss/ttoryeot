use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_ttoryeot")
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../hwp-core/tests/fixtures")
        .join(name)
}

fn fonts() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/fonts")
}

fn temp(name: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join(name)
}

fn run(arguments: &[&str]) -> Output {
    Command::new(binary())
        .args(arguments)
        .output()
        .expect("run ttoryeot")
}

fn run_with_password(arguments: &[&str], password: &str) -> Output {
    Command::new(binary())
        .args(arguments)
        .env("TTORYEOT_TEST_PASSWORD", password)
        .output()
        .expect("run ttoryeot")
}

#[test]
fn help_lists_both_commands() {
    let output = run(&["--help"]);
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("render"), "{text}");
    assert!(text.contains("fonts"), "{text}");
}

#[test]
fn renders_a_hwpx_document_to_pdf() {
    let input = fixture("synthetic.hwpx");
    let output = temp("cli-render.pdf");
    let _ = std::fs::remove_file(&output);
    let result = run(&[
        "render",
        input.to_str().unwrap(),
        "--output",
        output.to_str().unwrap(),
        "--font",
        fonts().to_str().unwrap(),
        "--json",
    ]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&result.stdout).expect("JSON report");
    assert!(report["pages"].as_u64().unwrap() >= 1, "{report}");
    assert!(report["bytes"].as_u64().unwrap() > 1_000, "{report}");
    assert_eq!(report["warnings"], 0);
    let pdf = std::fs::read(&output).expect("read pdf");
    assert!(pdf.starts_with(b"%PDF-"), "not a PDF");
    let _ = std::fs::remove_file(&output);
}

#[test]
fn encrypt_version_0_opens_with_the_password_from_the_environment() {
    let input = fixture("synthetic-password-v0.hwp");
    let output = temp("cli-password-v0.pdf");
    let _ = std::fs::remove_file(&output);
    let result = run_with_password(
        &[
            "render",
            input.to_str().unwrap(),
            "--output",
            output.to_str().unwrap(),
            "--font",
            fonts().to_str().unwrap(),
            "--password-env",
            "TTORYEOT_TEST_PASSWORD",
            "--json",
        ],
        "12345",
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&result.stdout).expect("JSON report");
    assert!(report["pages"].as_u64().unwrap() >= 1, "{report}");
    assert_eq!(report["warnings"], 0);
    let pdf = std::fs::read(&output).expect("read pdf");
    assert!(pdf.starts_with(b"%PDF-"), "not a PDF");
    let _ = std::fs::remove_file(&output);
}

#[test]
fn encrypt_version_0_keeps_missing_and_wrong_password_distinct() {
    let input = fixture("synthetic-password-v0.hwp");
    let missing = run(&["render", input.to_str().unwrap()]);
    assert_eq!(missing.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("암호가 필요한 문서"),
        "{}",
        String::from_utf8_lossy(&missing.stderr)
    );

    let wrong = run_with_password(
        &[
            "render",
            input.to_str().unwrap(),
            "--password-env",
            "TTORYEOT_TEST_PASSWORD",
        ],
        "not-12345",
    );
    assert_eq!(wrong.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&wrong.stderr).contains("암호가 맞지 않습니다"),
        "{}",
        String::from_utf8_lossy(&wrong.stderr)
    );
}

#[test]
fn unsupported_encrypt_version_names_the_version() {
    let input = fixture("synthetic-unsupported-encryption-v3.hwp");
    let result = run_with_password(
        &[
            "render",
            input.to_str().unwrap(),
            "--password-env",
            "TTORYEOT_TEST_PASSWORD",
        ],
        "12345",
    );
    assert_eq!(result.status.code(), Some(1));
    let text = String::from_utf8_lossy(&result.stderr);
    assert!(text.contains("EncryptVersion 3"), "{text}");
    assert!(text.contains("지원하지 않습니다"), "{text}");
}

#[test]
fn unsupported_encrypt_version_is_named_without_a_password() {
    let input = fixture("synthetic-unsupported-encryption-v3.hwp");
    let result = run(&["render", input.to_str().unwrap()]);
    assert_eq!(result.status.code(), Some(1));
    let text = String::from_utf8_lossy(&result.stderr);
    assert!(text.contains("EncryptVersion 3"), "{text}");
    assert!(text.contains("지원하지 않습니다"), "{text}");
    assert!(!text.contains("암호가 필요한 문서"), "{text}");
}

#[test]
fn missing_input_explains_the_failure() {
    let result = run(&["render", "없는-문서.hwp"]);
    assert_eq!(result.status.code(), Some(1));
    let text = String::from_utf8_lossy(&result.stderr);
    assert!(text.contains("읽지 못했습니다"), "{text}");
}

#[test]
fn fonts_reports_indexed_faces() {
    let result = run(&["fonts", "--font", fonts().to_str().unwrap(), "--json"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&result.stdout).expect("JSON report");
    assert!(report["faces"].as_u64().unwrap() >= 1, "{report}");
    assert_eq!(report["fonts"]["함초롬바탕"], false);
}

#[test]
fn fonts_counts_embedded_faces_without_installed_fonts() {
    let dir = fresh_empty_dir("cli-embedded-font");
    let input = temp("cli-embedded.hwpx");
    let bytes = std::fs::read(fixture("synthetic-native.hwpx")).unwrap();
    let zip = hwp_core::hwpx::zip::MiniZip::new(&bytes).unwrap();
    let header = br#"<hh:head xmlns:hh="urn:hh"><hh:fontfaces><hh:fontface lang="HANGUL">
        <hh:font id="0" face="Embedded" type="TTF" isEmbedded="1" binaryItemIDRef="logo"/>
        </hh:fontface></hh:fontfaces></hh:head>"#;
    let font = std::fs::read(fonts().join("LiberationSans-Regular.ttf")).unwrap();
    let document = zip
        .rewrite(&std::collections::BTreeMap::from([
            ("Contents/header.xml".into(), header.to_vec()),
            ("BinData/logo.png".into(), font),
        ]))
        .unwrap();
    std::fs::write(&input, document).unwrap();
    let report = stdout_json(&run(&[
        "fonts",
        "--document",
        input.to_str().unwrap(),
        "--font",
        dir.to_str().unwrap(),
        "--json",
    ]));
    assert_eq!(report["faces"], 1);
    std::fs::remove_file(input).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn fonts_reports_a_restricted_document_font_as_missing() {
    let dir = fresh_empty_dir("cli-restricted-font");
    let input = dir.join("latin.hml");
    std::fs::write(
        &input,
        r#"<HWPML Version="2.91"><HEAD><MAPPINGTABLE><FACENAMELIST><FONTFACE Lang="Latin"><FONT Id="0" Name="Liberation Sans"/></FONTFACE></FACENAMELIST><CHARSHAPELIST><CHARSHAPE Id="0"><FONTID Latin="0"/></CHARSHAPE></CHARSHAPELIST></MAPPINGTABLE></HEAD><BODY><SECTION><P><TEXT CharShape="0"><CHAR>word</CHAR></TEXT></P></SECTION></BODY></HWPML>"#,
    )
    .unwrap();
    let mut bytes = std::fs::read(fonts().join("LiberationSans-Regular.ttf")).unwrap();
    let face = dir.join("face.ttf");
    let available = |bytes: &[u8]| {
        std::fs::write(&face, bytes).unwrap();
        let report = stdout_json(&run(&[
            "fonts",
            "--font",
            face.to_str().unwrap(),
            "--document",
            input.to_str().unwrap(),
            "--json",
        ]));
        report["fonts"]["Liberation Sans"].as_bool()
    };
    assert_eq!(available(&bytes), Some(true));
    let tables = usize::from(u16::from_be_bytes([bytes[4], bytes[5]]));
    let record = (0..tables)
        .map(|table| 12 + 16 * table)
        .find(|at| &bytes[*at..*at + 4] == b"OS/2")
        .expect("OS/2 table");
    let offset = u32::from_be_bytes(bytes[record + 8..record + 12].try_into().unwrap());
    let fs_type = offset as usize + 8;
    bytes[fs_type..fs_type + 2].copy_from_slice(&2u16.to_be_bytes());
    assert_eq!(available(&bytes), Some(false));
}

fn stdout_json(output: &Output) -> serde_json::Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("JSON report")
}

fn fresh_dir(name: &str) -> PathBuf {
    let dir = temp(name);
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn info_reports_pages_fonts_and_encryption() {
    let input = fixture("synthetic.hwpx");
    let report = stdout_json(&run(&[
        "info",
        input.to_str().unwrap(),
        "--font",
        fonts().to_str().unwrap(),
        "--json",
    ]));
    assert_eq!(report["format"], "hwpx");
    assert_eq!(report["encrypted"], false);
    assert_eq!(report["opened"], true);
    assert!(report["pages"].as_u64().unwrap() >= 1, "{report}");
    assert!(report["fonts"].is_array(), "{report}");
    assert!(report["metadata"].is_object(), "{report}");
}

#[test]
fn info_describes_a_locked_document_without_a_password_or_fonts() {
    let input = fixture("synthetic-password-v0.hwp");
    let report = stdout_json(&run(&[
        "info",
        input.to_str().unwrap(),
        "--font",
        fresh_empty_dir("cli-locked-fonts").to_str().unwrap(),
        "--json",
    ]));
    assert_eq!(report["encrypted"], true);
    assert_eq!(report["opened"], false);
}

#[test]
fn info_opens_a_locked_document_with_the_password_variable() {
    let input = fixture("synthetic-password-v0.hwp");
    let report = stdout_json(&run_with_password(
        &[
            "info",
            input.to_str().unwrap(),
            "--font",
            fonts().to_str().unwrap(),
            "--password-env",
            "TTORYEOT_TEST_PASSWORD",
            "--json",
        ],
        "12345",
    ));
    assert_eq!(report["encrypted"], true);
    assert_eq!(report["opened"], true, "{report}");
}

#[test]
fn password_cannot_be_given_on_the_command_line() {
    let input = fixture("synthetic-password-v0.hwp");
    let output = run(&["info", input.to_str().unwrap(), "--password", "secret"]);
    assert!(!output.status.success());
}

#[test]
fn text_prints_plain_text_of_the_chosen_page() {
    let input = fixture("synthetic.hwpx");
    let font = fonts();
    let all = stdout_json(&run(&[
        "text",
        input.to_str().unwrap(),
        "--font",
        font.to_str().unwrap(),
        "--json",
    ]));
    let total = all["page_count"].as_u64().unwrap();
    assert!(total >= 2, "{all}");
    assert!(all["text"].as_str().unwrap().contains('\u{C}'), "{all}");

    let first = stdout_json(&run(&[
        "text",
        input.to_str().unwrap(),
        "--font",
        font.to_str().unwrap(),
        "--pages",
        "1",
        "--json",
    ]));
    assert_eq!(first["pages"], serde_json::json!([1]));
    let text = first["text"].as_str().unwrap();
    assert!(!text.trim().is_empty(), "{first}");
    assert!(!text.contains('\u{C}'), "{first}");
    assert!(all["text"].as_str().unwrap().starts_with(text), "{all}");
}

#[test]
fn text_writes_identical_markdown_to_stdout_and_a_file() {
    let input = fixture("synthetic.hwpx");
    let font = fonts();
    let output = temp("cli-text.md");
    let _ = std::fs::remove_file(&output);
    let args = [
        "text",
        input.to_str().unwrap(),
        "--font",
        font.to_str().unwrap(),
        "--format",
        "markdown",
    ];
    let result = Command::new(binary())
        .args(args)
        .arg("--output")
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let markdown = std::fs::read_to_string(&output).expect("read markdown");
    assert!(!markdown.trim().is_empty());
    let stdout = run(&args);
    assert!(stdout.status.success());
    assert_eq!(String::from_utf8(stdout.stdout).unwrap(), markdown);
    let _ = std::fs::remove_file(&output);
}

#[test]
fn a_page_range_outside_the_document_fails() {
    let input = fixture("synthetic.hwpx");
    let output = run(&[
        "text",
        input.to_str().unwrap(),
        "--font",
        fonts().to_str().unwrap(),
        "--pages",
        "9999",
    ]);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
}

#[test]
fn png_writes_the_chosen_pages_at_the_chosen_dpi() {
    let input = fixture("synthetic.hwpx");
    let dir = fresh_dir("cli-png");
    let report = stdout_json(&run(&[
        "png",
        input.to_str().unwrap(),
        "--font",
        fonts().to_str().unwrap(),
        "--output",
        dir.to_str().unwrap(),
        "--pages",
        "1-2",
        "--dpi",
        "72",
        "--json",
    ]));
    assert_eq!(report["files"].as_array().unwrap().len(), 2, "{report}");
    let first = &report["files"][0];
    let path = PathBuf::from(first["path"].as_str().unwrap());
    let bytes = std::fs::read(&path).expect("read png");
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
    assert_eq!(u64::from(width), first["width"].as_u64().unwrap());
    assert!((500..700).contains(&width), "{width}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn png_rejects_an_impossible_dpi() {
    let input = fixture("synthetic.hwpx");
    let dir = fresh_dir("cli-png-dpi");
    let output = run(&[
        "png",
        input.to_str().unwrap(),
        "--font",
        fonts().to_str().unwrap(),
        "--output",
        dir.to_str().unwrap(),
        "--dpi",
        "0",
    ]);
    assert!(!output.status.success());
}

#[test]
fn render_refuses_to_overwrite_its_input() {
    let copy = temp("cli-own-input.hwpx");
    std::fs::copy(fixture("synthetic.hwpx"), &copy).unwrap();
    let before = std::fs::read(&copy).unwrap();
    let output = run(&[
        "render",
        copy.to_str().unwrap(),
        "--output",
        copy.to_str().unwrap(),
        "--font",
        fonts().to_str().unwrap(),
    ]);
    assert!(!output.status.success());
    assert_eq!(std::fs::read(&copy).unwrap(), before);
    let _ = std::fs::remove_file(&copy);
}

fn fresh_empty_dir(name: &str) -> PathBuf {
    let dir = fresh_dir(name);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn hwpml_a4(path: &Path, pages: usize) {
    let paragraphs: String = (0..pages)
        .map(|index| {
            let section = if index == 0 {
                r#"<SECDEF><PAGEDEF Width="59500" Height="84200"/></SECDEF>"#
            } else {
                ""
            };
            format!(
                r#"<P PageBreak="{}"><TEXT>{section}<CHAR>{index}</CHAR></TEXT></P>"#,
                index > 0
            )
        })
        .collect();
    let xml =
        format!(r#"<HWPML Version="2.91"><BODY><SECTION>{paragraphs}</SECTION></BODY></HWPML>"#);
    std::fs::write(path, xml).unwrap();
}

#[test]
fn render_never_uses_a_neighbour_of_the_output_as_its_temporary() {
    let dir = fresh_empty_dir("cli-part-input");
    let input = dir.join("doc.pdf.part");
    let output = dir.join("doc.pdf");
    std::fs::copy(fixture("synthetic.hwpx"), &input).unwrap();
    let before = std::fs::read(&input).unwrap();
    let result = run(&[
        "render",
        input.to_str().unwrap(),
        "--output",
        output.to_str().unwrap(),
        "--font",
        fonts().to_str().unwrap(),
    ]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(std::fs::read(&input).unwrap(), before);
    assert!(std::fs::read(&output).unwrap().starts_with(b"%PDF-"));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_closed_stdout_pipe_ends_quietly() {
    let input = fixture("synthetic.hwpx");
    let input = input.to_str().unwrap();
    let font = fonts();
    let font = font.to_str().unwrap();
    let dir = fresh_empty_dir("cli-closed-pipe");
    let out = dir.to_str().unwrap();
    let pdf = dir.join("closed.pdf");
    let pdf = pdf.to_str().unwrap();
    let commands: [&[&str]; 8] = [
        &["render", input, "--font", font, "--output", pdf],
        &["render", input, "--font", font, "--output", pdf, "--json"],
        &[
            "png", input, "--font", font, "--output", out, "--pages", "1",
        ],
        &["text", input, "--font", font],
        &["info", input, "--font", font],
        &["info", input, "--font", font, "--json"],
        &["fonts", "--font", font],
        &["fonts", "--font", font, "--json"],
    ];
    for arguments in commands {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let result = Command::new(binary())
            .args(arguments)
            .stdout(writer)
            .output()
            .expect("run ttoryeot");
        assert_eq!(result.status.code(), Some(0), "{arguments:?}");
        assert_eq!(String::from_utf8_lossy(&result.stderr), "", "{arguments:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn a_failed_stdout_write_exits_non_zero() {
    let dir = fresh_empty_dir("cli-full-stdout");
    let result = Command::new("sh")
        .args(["-c", r#"trap "" XFSZ; ulimit -f 0; exec "$0" "$@""#])
        .arg(binary())
        .args(["fonts", "--font", fonts().to_str().unwrap()])
        .stdout(std::fs::File::create(dir.join("stdout")).unwrap())
        .output()
        .expect("run ttoryeot");
    assert_eq!(result.status.code(), Some(1));
    let text = String::from_utf8_lossy(&result.stderr);
    assert!(text.contains("표준 출력에 쓰지 못했습니다"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn info_names_unsupported_encryption_instead_of_asking_for_a_password() {
    let input = fixture("synthetic-unsupported-encryption-v3.hwp");
    let plain = ["info", input.to_str().unwrap()];
    let with_password = [
        "info",
        input.to_str().unwrap(),
        "--json",
        "--password-env",
        "TTORYEOT_TEST_PASSWORD",
    ];
    for result in [run(&plain), run_with_password(&with_password, "12345")] {
        assert_eq!(result.status.code(), Some(1));
        assert!(result.stdout.is_empty());
        let text = String::from_utf8_lossy(&result.stderr);
        assert!(text.contains("지원하지 않습니다"), "{text}");
        assert!(text.contains("EncryptVersion 3"), "{text}");
        assert!(!text.contains("--password-env"), "{text}");
    }
}

#[test]
fn png_size_error_names_the_document_page() {
    let dir = fresh_empty_dir("cli-png-fifth");
    let input = dir.join("six.hml");
    hwpml_a4(&input, 6);
    let result = run(&[
        "png",
        input.to_str().unwrap(),
        "--font",
        fonts().to_str().unwrap(),
        "--pages",
        "5",
        "--dpi",
        "1200",
    ]);
    assert_eq!(result.status.code(), Some(1));
    let text = String::from_utf8_lossy(&result.stderr);
    assert!(text.contains("5쪽은 1200 DPI"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[path = "support/mod.rs"]
mod support;

use hwp_core::hwpx::{edit, text_copy, zip::MiniZip};
use hwp_core::{detect, parse, Format, ParseOptions};

#[test]
fn legacy_hwp5_text_round_trips_as_an_editable_hwpx_package() {
    use support::{cfbw, rec};
    let mut header = vec![0; 40];
    header[..17].copy_from_slice(b"HWP Document File");
    header[32..36].copy_from_slice(&[4, 3, 2, 5]);
    let mut body = rec::paragraph_header();
    let text: Vec<_> = "한글 <&> 😀"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    body.extend(rec::record(rec::T_PARA_TEXT, 1, &text));
    let legacy = cfbw::build(&[
        ("FileHeader".into(), header),
        ("DocInfo".into(), rec::document_properties(1)),
        ("BodyText/Section0".into(), body),
    ]);
    assert_eq!(detect(&legacy), Format::Cfb);
    let document = parse(&legacy, &ParseOptions::default()).unwrap().document;
    let output = text_copy(&document).unwrap();
    assert_eq!(detect(&output), Format::Zip);
    let zip = MiniZip::new(&output).unwrap();
    assert_eq!(zip.entries()[0].name, "mimetype");
    assert_eq!(&output[8..10], &[0, 0]);
    assert_eq!(zip.read("mimetype").unwrap(), b"application/hwp+zip");
    assert_eq!(
        edit::find_text(&output, "한글 <&> 😀", 20).unwrap().total,
        1
    );
    let edited = edit::replace_text(&output, "<&>", "바꾼 글", None).unwrap();
    assert_eq!(
        edit::find_text(&edited, "한글 바꾼 글 😀", 20)
            .unwrap()
            .total,
        1
    );
}

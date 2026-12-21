use hwp_core::{ParseOptions, parse};
use ttoryeot::fonts::FontBook;

#[test]
fn component_recording_preserves_the_pdf_and_parser_warnings() {
    let bytes = include_bytes!("../../hwp-core/tests/fixtures/synthetic.hwpx");
    let parsed = parse(bytes, &ParseOptions::default()).unwrap();
    let mut fonts =
        FontBook::scan(&[concat!(env!("CARGO_MANIFEST_DIR"), "/../assets/fonts").into()]);
    let pages = ttoryeot_layout::render(&parsed.document, &mut fonts);
    assert!(!pages.is_empty());
    let expected = ttoryeot::pdf::write(pages, &mut fonts).unwrap();

    let (output, components) = ttoryeot::to_pdf_with_components(bytes, None, &mut fonts).unwrap();
    assert_eq!(output.warnings, parsed.warnings);
    assert_eq!(output.pages, components.len());
    assert!(components.iter().any(|page| !page.components.is_empty()));
    assert_eq!(output.pdf, expected);
}

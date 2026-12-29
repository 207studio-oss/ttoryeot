use std::path::{Path, PathBuf};
use ttoryeot::{
    annotation_export,
    fonts::FontBook,
    notes::{Draft, NoteBook},
    notes_pdf::pages,
    pdf,
    scene::{Item, Page, Rect},
};

#[test]
#[ignore = "TTORYEOT_PDF_FONT_FIXTURE에 배포 글꼴 폴더 지정"]
fn bundled_font_coverage_and_missing_glyphs_are_preserved() {
    const MISSING: [u32; 37] = [
        0x0126, 0x0127, 0x0131, 0x0132, 0x0133, 0x0138, 0x013F, 0x0140, 0x0141, 0x0142, 0x0149,
        0x014A, 0x014B, 0x0166, 0x0167, 0x02D0, 0x02D8, 0x02DA, 0x02DB, 0x02DD, 0x207F, 0x2081,
        0x2082, 0x2083, 0x2084, 0x2153, 0x2154, 0x215B, 0x215C, 0x215D, 0x215E, 0x223C, 0x2252,
        0x25C8, 0x9699, 0xF95F, 0xF9AA,
    ];
    let dir = PathBuf::from(
        std::env::var_os("TTORYEOT_PDF_FONT_FIXTURE")
            .expect("set TTORYEOT_PDF_FONT_FIXTURE to the packaged fonts folder"),
    );
    let paths: Vec<_> = [
        "NotoSansKR-Regular-subset.otf",
        "NotoSansKR-Bold-subset.otf",
    ]
    .iter()
    .map(|name| dir.join(name))
    .collect();
    for path in &paths {
        let mut fonts = FontBook::scan(std::slice::from_ref(path));
        let face = fonts.any_face().expect("packaged Noto face");
        for code in (0x20..=0x7e).chain(0xac00..=0xd7a3) {
            let c = char::from_u32(code).unwrap();
            assert!(
                fonts.glyph(face, c).is_some(),
                "{} lacks U+{code:04X}",
                path.display()
            );
        }
        let absent: Vec<u32> = include_str!("fixtures/ksx1001.txt")
            .chars()
            .filter(|c| fonts.glyph(face, *c).is_none())
            .map(u32::from)
            .collect();
        assert_eq!(absent, MISSING, "{}", path.display());
    }
    let comment: String = MISSING
        .into_iter()
        .map(|code| char::from_u32(code).unwrap())
        .chain(std::iter::once('\u{e000}'))
        .collect();
    let mut book = NoteBook::new(Path::new("input.hwp"));
    book.add(
        Draft {
            page: 1,
            area: true,
            bounds: Rect::new(20.0, 30.0, 40.0, 50.0),
            targets: vec![],
            comment: comment.clone(),
            replacement: None,
        },
        String::new(),
        0,
    )
    .unwrap();
    let notes = annotation_export::prepare(&book, b"", &[(595.0, 842.0)], false).unwrap();
    let body = Page {
        width: 595.0,
        height: 842.0,
        scale: 1.0,
        items: vec![],
    };
    let mut fonts = FontBook::scan(&paths);
    let pages = pages(
        vec![body],
        &notes,
        "input.hwp",
        "2026년 11월 24일",
        &mut fonts,
    )
    .unwrap();
    let text: String = pages[1..]
        .iter()
        .flat_map(|page| page.items.iter())
        .filter_map(|item| {
            if let Item::Glyphs(run) = item {
                Some(run.text.as_str())
            } else {
                None
            }
        })
        .collect();
    assert!(text.contains(&comment));
    assert!(pdf::write(pages, &mut fonts).is_ok());
}

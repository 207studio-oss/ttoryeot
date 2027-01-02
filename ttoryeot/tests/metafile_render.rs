use hwp_core::{Blob, BlobKind, Document, Paragraph, Picture, Run, RunItem, Section};
use ttoryeot::fonts::FontBook;
use ttoryeot::scene::Item;

fn words(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn dwords(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn wmf_rec(func: u16, payload: &[u8]) -> Vec<u8> {
    let mut r = dwords(&[((6 + payload.len()).div_ceil(2)) as u32]);
    r.extend(words(&[func]));
    r.extend(payload);
    if !r.len().is_multiple_of(2) {
        r.push(0);
    }
    r
}

fn vector_wmf() -> Vec<u8> {
    let mut body = Vec::new();
    body.extend(wmf_rec(0x020B, &words(&[0, 0])));
    body.extend(wmf_rec(0x020C, &words(&[100, 200])));
    body.extend(wmf_rec(0x02FA, &words(&[0, 2, 0, 0x00FF, 0x0000])));
    body.extend(wmf_rec(0x012D, &words(&[0])));
    body.extend(wmf_rec(0x02FC, &words(&[0, 0xFF00, 0x0000, 0])));
    body.extend(wmf_rec(0x012D, &words(&[1])));
    body.extend(wmf_rec(0x041B, &words(&[80, 160, 10, 20])));
    body.extend(wmf_rec(0x0521, &[3, 0, b'A', b'B', b'C', 0, 40, 0, 30, 0]));
    body.extend(wmf_rec(0, &[]));
    let mut file = words(&[1, 9, 0x300]);
    file.extend(dwords(&[((18 + body.len()) / 2) as u32]));
    file.resize(18, 0);
    file.extend(body);
    file
}

fn emf_rec(kind: u32, payload: &[u8]) -> Vec<u8> {
    let size = (8 + payload.len()).next_multiple_of(4);
    let mut r = dwords(&[kind, size as u32]);
    r.extend(payload);
    r.resize(size, 0);
    r
}

fn vector_emf() -> Vec<u8> {
    let mut body = Vec::new();
    body.extend(emf_rec(19, &dwords(&[1])));
    body.extend(emf_rec(39, &dwords(&[1, 0, 0x0000_00FF, 0])));
    body.extend(emf_rec(37, &dwords(&[1])));
    body.extend(emf_rec(43, &dwords(&[10, 10, 90, 40])));
    body.extend(emf_rec(14, &dwords(&[0, 0, 20])));
    let total = (88 + body.len()) as u32;
    let mut hdr = dwords(&[
        1,
        88,
        0,
        0,
        99,
        49,
        0,
        0,
        1000,
        500,
        0x464d_4520,
        0x0001_0000,
        total,
        6,
    ]);
    hdr.resize(88, 0);
    hdr.extend(body);
    hdr
}

fn doc_with_picture(data: Vec<u8>) -> Document {
    Document {
        bins: vec![Blob {
            id: "bin1".to_string(),
            kind: BlobKind::Picture,
            data: data.into(),
        }],
        sections: vec![Section {
            paragraphs: vec![Paragraph {
                runs: vec![Run {
                    items: vec![RunItem::Picture(Box::new(Picture {
                        binary_id: "bin1".to_string(),
                        width: 20_000.0,
                        height: 10_000.0,
                        ..Picture::default()
                    }))],
                    ..Run::default()
                }],
                ..Paragraph::default()
            }],
            ..Section::default()
        }],
        ..Document::default()
    }
}

fn fonts() -> FontBook {
    let mut book = FontBook::default();
    book.add_bytes(
        "LiberationSans-Regular.ttf".into(),
        include_bytes!("../../assets/fonts/LiberationSans-Regular.ttf").to_vec(),
    );
    book
}

#[test]
fn vector_only_wmf_renders_native_paths_text_and_pdf() {
    let mut book = fonts();
    let doc = doc_with_picture(vector_wmf());
    let pages = ttoryeot::render(&doc, &mut book);
    let items = &pages[0].items;
    assert!(
        items
            .iter()
            .any(|item| matches!(item, Item::Fill { .. } | Item::FillEvenOdd { .. }))
    );
    assert!(items.iter().any(|item| matches!(item, Item::Stroke { .. })));
    assert!(
        items
            .iter()
            .any(|item| matches!(item, Item::Glyphs(run) if run.text == "ABC"))
    );
    let pdf = ttoryeot::pdf::write(pages, &mut book).expect("write PDF");
    assert!(pdf.starts_with(b"%PDF-"));
}

#[test]
fn vector_only_emf_renders_even_odd_fills_and_pdf() {
    let mut book = fonts();
    let doc = doc_with_picture(vector_emf());
    let pages = ttoryeot::render(&doc, &mut book);
    let items = &pages[0].items;
    assert!(items.iter().any(|item| matches!(
        item,
        Item::FillEvenOdd {
            color: 0xFF0000,
            ..
        }
    )));
    assert!(items.iter().any(|item| matches!(item, Item::Stroke { .. })));
    let pdf = ttoryeot::pdf::write(pages, &mut book).expect("write PDF");
    assert!(pdf.starts_with(b"%PDF-"));
}

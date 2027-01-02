use hwp_core::{
    Arc as HwpArc, Blob, BlobKind, Document, Paragraph, Picture, Run, RunItem, Section, Shape,
};
use ttoryeot::fonts::FontBook;
use ttoryeot::scene::{ImageData, ImageEffect, Item, PathOp};

fn rgb_bmp(width: u32, height: u32, r: u8, g: u8, b: u8) -> Vec<u8> {
    let row = (width * 3).div_ceil(4) * 4;
    let img_size = row * height;
    let total = 54 + img_size;
    let mut out = Vec::with_capacity(total as usize);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&total.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&img_size.to_le_bytes());
    out.extend_from_slice(&[0u8; 16]);
    for _ in 0..height {
        for _ in 0..width {
            out.extend_from_slice(&[b, g, r]);
        }
        out.resize(out.len() + (row - width * 3) as usize, 0);
    }
    out
}

fn empty_book() -> FontBook {
    let font = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../assets/fonts/LiberationSans-Regular.ttf"
    );
    let mut book = FontBook::scan(&[]);
    book.add_bytes(font.into(), std::fs::read(font).unwrap());
    book
}

fn doc_with_item(item: RunItem, bins: Vec<Blob>) -> Document {
    Document {
        bins,
        sections: vec![Section {
            paragraphs: vec![Paragraph {
                runs: vec![Run {
                    char_pr_id: 0,
                    items: vec![item],
                    supscript: false,
                }],
                ..Paragraph::default()
            }],
            ..Section::default()
        }],
        ..Document::default()
    }
}

#[test]
fn picture_clip_uses_origin_and_extent_not_two_corners() {
    let bmp = rgb_bmp(400, 200, 200, 80, 40);
    let picture = Picture {
        binary_id: "bin1".to_string(),
        width: 10000.0,
        height: 5000.0,
        orig_width: 40000.0,
        orig_height: 20000.0,
        clip: Some([[15000.0, 10000.0], [5000.0, 5000.0]]),
        ..Picture::default()
    };
    let doc = doc_with_item(
        RunItem::Picture(Box::new(picture)),
        vec![Blob {
            id: "bin1".to_string(),
            kind: BlobKind::Picture,
            data: bmp.into(),
        }],
    );
    let mut book = empty_book();
    let page = ttoryeot::render(&doc, &mut book).swap_remove(0);
    let clip = page
        .items
        .iter()
        .find_map(|item| match item {
            Item::Clip(rect) => Some(*rect),
            _ => None,
        })
        .expect("clipped");
    let img = page
        .items
        .iter()
        .find_map(|item| match item {
            Item::Image { rect, .. } => Some(*rect),
            _ => None,
        })
        .expect("image");
    assert!((clip.width - 100.0).abs() < 0.05);
    assert!((clip.height - 50.0).abs() < 0.05);
    assert!((img.width - 800.0).abs() < 1.0, "full width {}", img.width);
    assert!(
        (img.height - 200.0).abs() < 1.0,
        "full height {}",
        img.height
    );
    assert!(
        ((clip.x - img.x) - 300.0).abs() < 1.0,
        "left offset {} -> {}",
        img.x,
        clip.x
    );
    assert!(
        ((clip.y - img.y) - 100.0).abs() < 1.0,
        "top offset {} -> {}",
        img.y,
        clip.y
    );
}

#[test]
fn arc_shapes_render_normal_pie_and_chord_beziers() {
    for (kind, expect_fill, expect_close) in [
        ("NORMAL", false, false),
        ("PIE", true, true),
        ("CHORD", true, true),
    ] {
        let shape = Shape {
            kind: "arc".to_string(),
            width: 2600.0,
            height: 2200.0,
            line_type: "SOLID".to_string(),
            line_width: 0.2,
            line_color: 0x112233,
            fill_color: Some(0xF1CB7E),
            arc: Some(HwpArc {
                kind: kind.to_string(),
                center: [2600.0, 2200.0],
                axis1: [2600.0, 0.0],
                axis2: [0.0, 2200.0],
            }),
            ..Shape::default()
        };
        let doc = doc_with_item(RunItem::Shape(Box::new(shape)), Vec::new());
        let mut book = empty_book();
        let page = ttoryeot::render(&doc, &mut book).swap_remove(0);
        let has_fill = page
            .items
            .iter()
            .any(|item| matches!(item, Item::Fill { .. }));
        assert_eq!(has_fill, expect_fill, "arc kind {kind} fill");
        let stroke = page
            .items
            .iter()
            .find_map(|item| match item {
                Item::Stroke { path, .. } => Some(path),
                _ => None,
            })
            .expect("arc stroke");
        assert!(
            stroke.iter().any(|op| matches!(op, PathOp::Cubic(..))),
            "arc kind {kind} missing cubic bezier"
        );
        assert_eq!(
            stroke.iter().any(|op| matches!(op, PathOp::Close)),
            expect_close,
            "arc kind {kind} close"
        );
    }
}

#[test]
fn picture_grayscale_and_black_white_effects_emit_luma_in_pdf() {
    let bmp = rgb_bmp(4, 4, 240, 20, 10);
    for (effect_name, expected_effect, expect_gray) in [
        ("REAL_PIC", ImageEffect::None, false),
        ("GRAY_SCALE", ImageEffect::GrayScale, true),
        ("BLACK_WHITE", ImageEffect::BlackWhite, true),
    ] {
        let picture = Picture {
            binary_id: "bin1".to_string(),
            width: 2000.0,
            height: 2000.0,
            effect: effect_name.to_string(),
            ..Picture::default()
        };
        let doc = doc_with_item(
            RunItem::Picture(Box::new(picture)),
            vec![Blob {
                id: "bin1".to_string(),
                kind: BlobKind::Picture,
                data: bmp.clone().into(),
            }],
        );
        let mut book = empty_book();
        let pages = ttoryeot::render(&doc, &mut book);
        let got_effect = pages[0]
            .items
            .iter()
            .find_map(|item| match item {
                Item::Image { data, .. } => Some(match data.as_ref() {
                    ImageData::Filtered { effect, .. } => *effect,
                    _ => ImageEffect::None,
                }),
                _ => None,
            })
            .expect("image item");
        assert_eq!(got_effect, expected_effect, "effect {effect_name}");
        let pdf = ttoryeot::pdf::write(pages, &mut book).expect("pdf");
        let has_device_gray = pdf.windows(11).any(|w| w == b"/DeviceGray");
        assert_eq!(
            has_device_gray, expect_gray,
            "effect {effect_name}: /DeviceGray={has_device_gray}"
        );
    }
}

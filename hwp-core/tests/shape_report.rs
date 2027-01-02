#[path = "support/mod.rs"]
mod support;

use hwp_core::probe::{shape_fill_distribution, ShapeFillDistribution};
use hwp_core::*;
use support::zipw::{self, Entry};

fn paragraphs(item: RunItem) -> Vec<Paragraph> {
    vec![Paragraph {
        runs: vec![Run {
            items: vec![item],
            ..Run::default()
        }],
        ..Paragraph::default()
    }]
}

#[test]
fn fill_distribution_visits_every_shape_location_and_combined_fills() {
    let filled = RunItem::Shape(Box::new(Shape {
        fill_color: Some(0x112233),
        gradient: Some(Gradient {
            kind: "LINEAR".into(),
            angle: 0.0,
            center_x: 50.0,
            center_y: 50.0,
            step: 0,
            step_center: 50,
            colors: vec![0, 0xFFFFFF],
            positions: vec![],
        }),
        image_fill: Some(ImageFill {
            mode: "TOTAL".into(),
            binary_id: "bin1".into(),
            bright: 0,
            contrast: 0,
            effect: "REAL_PIC".into(),
        }),
        ..Shape::default()
    }));
    let nested = paragraphs(filled.clone());
    let caption = Some(Caption {
        paragraphs: nested.clone(),
        ..Caption::default()
    });
    let items = vec![
        RunItem::Shape(Box::new(Shape {
            kind: "container".into(),
            paragraphs: nested.clone(),
            caption: caption.clone(),
            children: vec![ShapeChild {
                item: Box::new(filled.clone()),
                frame: [[0.0; 2]; 2],
                transform: None,
            }],
            ..Shape::default()
        })),
        RunItem::Table(Box::new(Table {
            cells: vec![Cell {
                paragraphs: nested.clone(),
                ..Cell::default()
            }],
            caption: caption.clone(),
            ..Table::default()
        })),
        RunItem::Picture(Box::new(Picture {
            caption,
            ..Picture::default()
        })),
        RunItem::Note(Box::new(Note {
            paragraphs: nested.clone(),
            ..Note::default()
        })),
        RunItem::Header {
            paragraphs: nested.clone(),
            applies: "BOTH".into(),
        },
        RunItem::Footer {
            paragraphs: nested.clone(),
            applies: "BOTH".into(),
        },
        RunItem::Text("synthetic".into()),
    ];
    let document = Document {
        sections: vec![Section {
            paragraphs: vec![Paragraph {
                runs: vec![Run {
                    items,
                    ..Run::default()
                }],
                memos: vec![Memo {
                    paragraphs: nested.clone(),
                    ..Memo::default()
                }],
                ..Paragraph::default()
            }],
            header: nested.clone(),
            footer: nested.clone(),
            master_pages: vec![MasterPage {
                applies: "BOTH".into(),
                paragraphs: nested,
            }],
            ..Section::default()
        }],
        ..Document::default()
    };
    assert_eq!(
        shape_fill_distribution(&document),
        ShapeFillDistribution {
            shapes: 12,
            solid: 11,
            gradient: 11,
            image: 11,
            unfilled: 1,
        }
    );
}

#[test]
fn parsed_header_rectangle_is_counted_once() {
    let section = r#"<hs:sec xmlns:hs="urn:hs" xmlns:hp="urn:hp"><hp:p><hp:run><hp:ctrl><hp:header applyPageType="BOTH"><hp:subList><hp:p><hp:run><hp:rect/></hp:run></hp:p></hp:subList></hp:header></hp:ctrl></hp:run></hp:p></hs:sec>"#;
    let entry = |name, data| Entry {
        name,
        data,
        deflate: true,
    };
    let bytes = zipw::build(&[
        entry("mimetype", b"application/hwp+zip".as_slice()),
        entry(
            "Contents/header.xml",
            br#"<hh:head xmlns:hh="urn:hh" secCnt="1"/>"#,
        ),
        entry("Contents/section0.xml", section.as_bytes()),
        entry(
            "Contents/content.hpf",
            br#"<opf:package xmlns:opf="http://www.idpf.org/2007/opf/"><opf:manifest><opf:item id="section0" href="Contents/section0.xml"/></opf:manifest></opf:package>"#,
        ),
    ]);
    let document = parse(&bytes, &ParseOptions::default())
        .expect("parse hwpx header shape")
        .document;
    assert_eq!(document.sections[0].header.len(), 1);
    assert_eq!(shape_fill_distribution(&document).shapes, 1);
}

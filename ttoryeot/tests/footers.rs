use hwp_core::{
    Border, BorderFill, Cell, Document, LineSeg, Margins, Paragraph, Pos, Run, RunItem, Section,
    Table,
};
use ttoryeot::fonts::FontBook;
use ttoryeot::scene::{Item, PathOp};

fn footer_with_table() -> Paragraph {
    let table = Table {
        rows: 1,
        cols: 1,
        width: 10000.0,
        height: 1582.0,
        pos: Pos {
            treat_as_char: false,
            text_wrap: "TOP_AND_BOTTOM".to_string(),
            ..Pos::default()
        },
        out_margins: Margins {
            top: 283.0,
            bottom: 283.0,
            ..Margins::default()
        },
        cells: vec![Cell {
            width: 10000.0,
            height: 1582.0,
            border_fill_id: 1,
            ..Cell::default()
        }],
        ..Table::default()
    };
    Paragraph {
        runs: vec![Run {
            char_pr_id: 0,
            items: vec![RunItem::Table(Box::new(table))],
            supscript: false,
        }],
        line_segs: vec![LineSeg {
            vertsize: 1000.0,
            textheight: 1000.0,
            baseline: 850.0,
            ..LineSeg::default()
        }],
        ..Paragraph::default()
    }
}

const GRID: f64 = 72.0 / 600.0;

fn footer_table_top(footer: f64) -> f32 {
    let mut section = Section {
        paragraphs: vec![Paragraph {
            line_segs: vec![LineSeg {
                vertsize: 1000.0,
                ..LineSeg::default()
            }],
            ..Paragraph::default()
        }],
        footer: vec![footer_with_table()],
        ..Section::default()
    };
    section.page.footer = footer;
    let doc = Document {
        border_fills: vec![BorderFill {
            id: 1,
            top: Border {
                border_type: "SOLID".to_string(),
                width: 0.4,
                color: 0,
            },
            ..BorderFill::default()
        }],
        sections: vec![section],
        ..Document::default()
    };
    let pages = ttoryeot::render(&doc, &mut FontBook::scan(&[]));
    let tops: Vec<f32> = pages[0]
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Stroke { path, .. } => match path.as_slice() {
                [PathOp::Move(_, y0), PathOp::Line(_, y1)] if y0 == y1 => Some(*y0),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(tops.len(), 1, "lines {tops:?}");
    tops[0]
}

#[test]
fn footer_that_fits_sits_on_the_bottom_margin() {
    let page = Section::default().page;
    let expected = (page.height - page.margin_bottom - 2148.0 + 283.0) / 100.0;
    let top = footer_table_top(4252.0);
    assert!(
        (f64::from(top) - expected).abs() <= GRID / 2.0,
        "top {top} expected {expected}"
    );
}

#[test]
fn footer_taller_than_its_area_starts_at_the_area_top() {
    let page = Section::default().page;
    let expected = (page.height - page.margin_bottom - 1417.0 + 283.0) / 100.0;
    let top = footer_table_top(1417.0);
    assert!(
        (f64::from(top) - expected).abs() <= GRID / 2.0,
        "top {top} expected {expected}"
    );
}

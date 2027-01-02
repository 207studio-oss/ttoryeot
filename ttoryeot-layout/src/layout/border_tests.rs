use crate::fonts::FontBook;
use crate::scene::{Item, Page, PathOp};
use hwp_model::{
    Border, BorderFill, Cell, CellZone, CharPr, ColumnDef, Document, Note, NoteShape, Paragraph,
    Run, RunItem, Section, Shape, Table,
};

#[derive(Debug, Clone, PartialEq)]
struct Line {
    from: (f32, f32),
    to: (f32, f32),
    width: f32,
    color: u32,
    dash: Vec<f32>,
}

impl Line {
    fn vertical_at(&self, x: f32) -> bool {
        self.from.0 == self.to.0 && (self.from.0 - x).abs() < 1.5
    }
}

fn lines(page: &Page) -> Vec<Line> {
    page.items
        .iter()
        .filter_map(|item| match item {
            Item::Stroke { path, stroke } => match path[..] {
                [PathOp::Move(x1, y1), PathOp::Line(x2, y2)] => Some(Line {
                    from: (x1, y1),
                    to: (x2, y2),
                    width: stroke.width,
                    color: stroke.color,
                    dash: stroke.dash.clone(),
                }),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn render(doc: &Document) -> Vec<Page> {
    crate::render(
        doc,
        &mut FontBook::scan(&["../assets/fonts/LiberationSans-Regular.ttf".into()]),
    )
}

fn paragraph(items: Vec<RunItem>) -> Paragraph {
    Paragraph {
        runs: vec![Run {
            items,
            ..Run::default()
        }],
        ..Paragraph::default()
    }
}

fn document(paragraphs: Vec<Paragraph>, border_fills: Vec<BorderFill>) -> Document {
    let mut section = Section {
        paragraphs,
        ..Section::default()
    };
    section.page.width = 60_000.0;
    section.page.height = 70_000.0;
    section.page.margin_left = 5_000.0;
    section.page.margin_right = 5_000.0;
    section.page.margin_top = 5_000.0;
    section.page.margin_bottom = 5_000.0;
    section.page.header = 0.0;
    section.page.footer = 0.0;
    section.page.gutter = 0.0;
    Document {
        sections: vec![section],
        border_fills,
        ..Document::default()
    }
}

fn border(kind: &str, width: f64, color: u32) -> Border {
    Border {
        border_type: kind.into(),
        width,
        color,
    }
}

fn fill(id: i32, side: Border) -> BorderFill {
    BorderFill {
        id,
        left: side.clone(),
        right: side.clone(),
        top: side.clone(),
        bottom: side,
        ..BorderFill::default()
    }
}

fn cell(row: i32, col: i32, border_fill_id: i32) -> Cell {
    Cell {
        row,
        col,
        col_span: 1,
        row_span: 1,
        width: 10_000.0,
        height: 5_000.0,
        border_fill_id,
        paragraphs: vec![Paragraph::default()],
        ..Cell::default()
    }
}

fn table(rows: i32, cols: i32, cells: Vec<Cell>) -> Table {
    Table {
        rows,
        cols,
        cells,
        page_break_mode: "CELL".into(),
        ..Table::default()
    }
}

fn drawn(table: Table, fills: Vec<BorderFill>) -> Vec<Line> {
    let doc = document(
        vec![paragraph(vec![RunItem::Table(Box::new(table))])],
        fills,
    );
    lines(&render(&doc)[0])
}

fn verticals(all: &[Line]) -> Vec<f32> {
    let mut xs: Vec<f32> = all
        .iter()
        .filter(|line| line.from.0 == line.to.0)
        .map(|line| line.from.0)
        .collect();
    xs.sort_by(f32::total_cmp);
    xs.dedup_by(|a, b| (*a - *b).abs() < 1.5);
    xs
}

fn middle(all: &[Line]) -> Vec<Line> {
    let xs = verticals(all);
    assert_eq!(xs.len(), 3, "{xs:?}");
    all.iter()
        .filter(|line| line.vertical_at(xs[1]))
        .cloned()
        .collect()
}

#[test]
fn shared_internal_edges_are_drawn_once() {
    let cells = vec![cell(0, 0, 1), cell(0, 1, 1), cell(1, 0, 1), cell(1, 1, 1)];
    let all = drawn(table(2, 2, cells), vec![fill(1, border("SOLID", 0.12, 0))]);
    assert_eq!(all.len(), 12, "{all:#?}");
}

#[test]
fn spaced_cells_keep_both_edges() {
    let mut spaced = table(1, 2, vec![cell(0, 0, 1), cell(0, 1, 1)]);
    spaced.cell_spacing = 200.0;
    let all = drawn(spaced, vec![fill(1, border("SOLID", 0.12, 0))]);
    assert_eq!(all.len(), 8, "{all:#?}");
}

#[test]
fn the_stronger_shared_border_wins_from_either_side() {
    let thin = border("SOLID", 0.12, 0);
    for (strong, rails) in [
        (border("SOLID", 0.4, 0), 1),
        (border("DOUBLE_SLIM", 0.5, 0), 2),
        (border("SOLID", 0.12, 0x00FF_0000), 1),
    ] {
        for (left, right) in [(1, 2), (2, 1)] {
            let weak = if strong.width == thin.width {
                border("SOLID", 0.12, 0x00FF_FF00)
            } else {
                thin.clone()
            };
            let all = drawn(
                table(1, 2, vec![cell(0, 0, left), cell(0, 1, right)]),
                vec![fill(1, weak), fill(2, strong.clone())],
            );
            let shared = middle(&all);
            assert_eq!(shared.len(), rails, "{shared:#?}");
            assert!(shared.iter().all(|line| line.color == strong.color));
        }
    }
}

#[test]
fn a_merged_cell_draws_only_the_segments_it_wins() {
    let mut tall = cell(0, 0, 1);
    tall.row_span = 2;
    tall.height = 10_000.0;
    let all = drawn(
        table(2, 2, vec![tall, cell(0, 1, 2), cell(1, 1, 3)]),
        vec![
            fill(1, border("SOLID", 0.25, 1)),
            fill(2, border("SOLID", 0.4, 2)),
            fill(3, border("SOLID", 0.12, 3)),
        ],
    );
    let mut shared = middle(&all);
    shared.sort_by(|a, b| a.from.1.total_cmp(&b.from.1));
    let colors: Vec<u32> = shared.iter().map(|line| line.color).collect();
    assert_eq!(colors, [2, 1], "{shared:#?}");
    assert!(shared[0].to.1 <= shared[1].from.1 + 1.0, "{shared:#?}");
}

#[test]
fn a_cell_without_its_own_fill_takes_the_last_matching_zone() {
    let mut zoned = table(1, 1, vec![cell(0, 0, 0)]);
    let zone = |border_fill_id| CellZone {
        start_row: 0,
        start_col: 0,
        end_row: 0,
        end_col: 0,
        border_fill_id,
    };
    zoned.cell_zones = vec![zone(1), zone(2)];
    let all = drawn(
        zoned,
        vec![
            fill(1, border("SOLID", 0.12, 1)),
            fill(2, border("SOLID", 0.12, 2)),
        ],
    );
    assert_eq!(all.len(), 4);
    assert!(all.iter().all(|line| line.color == 2));
}

#[test]
fn split_table_pages_keep_their_boundary_edges() {
    let cells = (0..20)
        .map(|row| Cell {
            paragraphs: vec![paragraph(vec![RunItem::Text("row".into())])],
            ..cell(row, 0, 1)
        })
        .collect();
    let doc = document(
        vec![paragraph(vec![RunItem::Table(Box::new(table(
            20, 1, cells,
        )))])],
        vec![fill(1, border("SOLID", 0.12, 0))],
    );
    let pages = render(&doc);
    assert!(pages.len() > 1);
    for page in &pages {
        let all = lines(page);
        let horizontal: Vec<f32> = all
            .iter()
            .filter(|line| line.from.1 == line.to.1)
            .map(|line| line.from.1)
            .collect();
        let rows = all.iter().filter(|line| line.from.0 == line.to.0).count() / 2;
        assert_eq!(horizontal.len(), rows + 1, "{all:#?}");
    }
}

fn noted(line_type: i32, line_length: f64) -> Vec<Line> {
    let note = Note {
        paragraphs: vec![paragraph(vec![RunItem::Text("note".into())])],
        ..Note::default()
    };
    let mut doc = document(
        vec![paragraph(vec![RunItem::Note(Box::new(note))])],
        Vec::new(),
    );
    doc.sections[0].footnote_shape = NoteShape {
        line_type,
        line_length,
        line_width: 0.4,
        ..doc.sections[0].footnote_shape.clone()
    };
    lines(&render(&doc)[0])
}

#[test]
fn footnote_divider_follows_its_line_type() {
    assert!(noted(1, -1.0)[0].dash.is_empty());
    assert_eq!(noted(2, -1.0)[0].dash.len(), 2);
    assert_eq!(noted(3, -1.0)[0].dash.len(), 2);
    assert_eq!(noted(4, -1.0)[0].dash.len(), 4);
    assert_eq!(noted(8, -1.0).len(), 2);
    assert_eq!(noted(99, -1.0).len(), 1);
    assert!(noted(0, -1.0).is_empty());
}

#[test]
fn footnote_divider_follows_its_length_code() {
    let length = |code: f64| noted(1, code).first().map(|line| line.to.0 - line.from.0);
    let column = 500.0;
    for (code, expected) in [
        (-1.0, 50.0 * 72.0 / 25.4),
        (-2.0, 20.0 * 72.0 / 25.4),
        (-3.0, column / 3.0),
        (-4.0, column),
        (10_000.0, 100.0),
        (90_000.0, column),
    ] {
        let got = length(code).unwrap_or_default();
        assert!((got - expected).abs() < 0.01, "{code}: {got}");
    }
    assert_eq!(length(0.0), None);
}

#[test]
fn multi_rail_line_shapes_draw_every_rail() {
    for (line_type, rails) in [("DOUBLE_SLIM", 2), ("SLIM_THICK_SLIM", 3), ("DASH_DOT", 1)] {
        let shape = Shape {
            kind: "line".into(),
            width: 20_000.0,
            height: 0.0,
            line_type: line_type.into(),
            line_width: 0.7,
            points: vec![[0.0, 0.0], [20_000.0, 0.0]],
            ..Shape::default()
        };
        let doc = document(
            vec![paragraph(vec![RunItem::Shape(Box::new(shape))])],
            Vec::new(),
        );
        assert_eq!(lines(&render(&doc)[0]).len(), rails, "{line_type}");
    }
}

fn underlined(shape: &str) -> (Vec<Line>, usize) {
    let mut doc = document(
        vec![paragraph(vec![RunItem::Text("under".into())])],
        Vec::new(),
    );
    doc.char_prs = vec![CharPr {
        underline: "BOTTOM".into(),
        underline_shape: shape.into(),
        ..CharPr::default()
    }];
    let pages = render(&doc);
    let fills = pages[0]
        .items
        .iter()
        .filter(|item| matches!(item, Item::Fill { .. } | Item::FillRect { .. }))
        .count();
    (lines(&pages[0]), fills)
}

#[test]
fn underline_shapes_are_stroked_and_solid_stays_filled() {
    let (solid, fills) = underlined("SOLID");
    assert!(solid.is_empty());
    assert_eq!(fills, 1);
    for (shape, rails, dashes) in [("DOT", 1, 2), ("DASH", 1, 2), ("DOUBLE_SLIM", 2, 0)] {
        let (strokes, fills) = underlined(shape);
        assert_eq!(fills, 0, "{shape}");
        assert_eq!(strokes.len(), rails, "{shape}");
        assert!(strokes.iter().all(|line| line.dash.len() == dashes));
    }
}

#[test]
fn column_divider_sits_between_uneven_columns() {
    let columns = ColumnDef {
        count: 2,
        same_width: false,
        widths: vec![1.0, 3.0],
        gap: 1_000.0,
        ..ColumnDef::default()
    };
    let body = crate::scene::Rect::new(10.0, 0.0, 410.0, 100.0);
    let dividers =
        |def: &ColumnDef| super::ColumnTrack::resolve(Some(def), 1, 0.0, body, true).dividers;
    assert_eq!(dividers(&columns), [115.0]);
    let even = ColumnDef {
        count: 2,
        gap: 1_000.0,
        ..ColumnDef::default()
    };
    assert_eq!(dividers(&even), [215.0]);
}

#[test]
fn components_only_matches_the_full_render() {
    let total = paragraph(vec![RunItem::AutoNum("TOTAL_PAGE".into())]);
    let cells = vec![cell(0, 0, 1), cell(0, 1, 1)];
    let mut doc = document(
        vec![
            total,
            paragraph(vec![RunItem::Table(Box::new(table(1, 2, cells)))]),
        ],
        vec![fill(1, border("SOLID", 0.12, 0))],
    );
    doc.sections[0].header = vec![paragraph(vec![RunItem::Text("head".into())])];
    let mut fonts = FontBook::scan(&["../assets/fonts/LiberationSans-Regular.ttf".into()]);
    let (pages, full) = crate::render_with_components(&doc, &mut fonts);
    let only = crate::render_components_only(&doc, &mut fonts, Some(1)).unwrap();
    assert_eq!(format!("{only:?}"), format!("{full:?}"));
    assert_eq!(pages.len(), 1);
    assert_eq!(
        crate::render_components_only(&doc, &mut fonts, Some(0)).err(),
        Some(1)
    );
}

#[test]
fn cell_zone_fill_layers_under_cell_borders_and_diagonal() {
    let mut zoned = table(1, 1, vec![cell(0, 0, 1)]);
    zoned.cell_zones = vec![CellZone {
        start_row: 0,
        start_col: 0,
        end_row: 0,
        end_col: 0,
        border_fill_id: 2,
    }];
    let mut cell_bf = fill(1, border("SOLID", 0.3, 0x111111));
    cell_bf.back_slash = "CENTER".into();
    cell_bf.diagonal = border("SOLID", 0.12, 0x111111);
    let zone_bf = BorderFill {
        id: 2,
        fill_color: Some(0xB3C5F3),
        ..BorderFill::default()
    };
    let doc = document(
        vec![paragraph(vec![RunItem::Table(Box::new(zoned))])],
        vec![cell_bf, zone_bf],
    );
    let page = &render(&doc)[0];
    let has_zone_fill = page.items.iter().any(|item| {
        matches!(
            item,
            Item::Fill {
                color: 0xB3C5F3,
                ..
            } | Item::FillRect {
                color: 0xB3C5F3,
                ..
            }
        )
    });
    assert!(has_zone_fill);
    assert_eq!(lines(page).len(), 5);
}

#[test]
fn page_border_empty_parity_falls_back_to_visible_both() {
    let mut doc = document(
        vec![paragraph(vec![RunItem::Text("body".into())])],
        vec![
            BorderFill {
                id: 1,
                ..BorderFill::default()
            },
            BorderFill {
                id: 2,
                fill_color: Some(0xDDEEFF),
                ..BorderFill::default()
            },
        ],
    );
    doc.sections[0].page_border_fills = vec![
        hwp_model::PageBorderFill {
            kind: "BOTH".into(),
            border_fill_id: 2,
            ..hwp_model::PageBorderFill::default()
        },
        hwp_model::PageBorderFill {
            kind: "EVEN".into(),
            border_fill_id: 1,
            ..hwp_model::PageBorderFill::default()
        },
        hwp_model::PageBorderFill {
            kind: "ODD".into(),
            border_fill_id: 1,
            ..hwp_model::PageBorderFill::default()
        },
    ];
    let page = &render(&doc)[0];
    let has_back_fill = page.items.iter().any(|item| {
        matches!(
            item,
            Item::Fill {
                color: 0xDDEEFF,
                ..
            } | Item::FillRect {
                color: 0xDDEEFF,
                ..
            }
        )
    });
    assert!(has_back_fill);
}

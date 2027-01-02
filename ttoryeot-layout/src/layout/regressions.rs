use super::Renderer;
use crate::fonts::FontBook;
use crate::scene::{Item, Rect};
use hwp_model::{
    Border, BorderFill, Caption, Cell, Document, LineSeg, Margins, Note, Page, ParaPr, Paragraph,
    Picture, Run, RunItem, Section, Shape, Tab, Table,
};

fn fonts() -> FontBook {
    FontBook::scan(&["../assets/fonts/LiberationSans-Regular.ttf".into()])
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

fn text(value: &str) -> Paragraph {
    paragraph(vec![RunItem::Text(value.into())])
}

fn document(paragraphs: Vec<Paragraph>) -> Document {
    Document {
        sections: vec![Section {
            paragraphs,
            page: Page {
                width: 60_000.0,
                height: 70_000.0,
                margin_left: 5_000.0,
                margin_right: 5_000.0,
                margin_top: 0.0,
                margin_bottom: 0.0,
                header: 0.0,
                footer: 0.0,
                gutter: 0.0,
                ..Page::default()
            },
            ..Section::default()
        }],
        ..Document::default()
    }
}

fn lines(doc: &Document) -> (usize, Vec<String>) {
    let layout = crate::render_with_text(doc, &mut fonts());
    (
        layout.pages.len(),
        layout.text.into_iter().flatten().collect(),
    )
}

fn count(lines: &[String], wanted: &str) -> usize {
    lines.iter().map(|line| line.matches(wanted).count()).sum()
}

fn cell(row: i32, col: i32, paragraphs: Vec<Paragraph>) -> Cell {
    Cell {
        row,
        col,
        col_span: 1,
        row_span: 1,
        width: 20_000.0,
        paragraphs,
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

#[test]
fn nested_inline_text_boxes_are_measured_once() {
    let mut inner = text("core");
    for _ in 0..30 {
        inner = paragraph(vec![
            RunItem::Text("a".into()),
            RunItem::Shape(Box::new(Shape {
                kind: "rect".into(),
                width: 40_000.0,
                height: 100.0,
                paragraphs: vec![inner],
                ..Shape::default()
            })),
        ]);
    }
    let (_, lines) = lines(&document(vec![inner]));
    assert_eq!(count(&lines, "core"), 1);
}

#[test]
fn wide_tab_leaders_stay_bounded_by_the_line() {
    let tab = RunItem::FormattedTab(Tab {
        width: Some(1e9),
        leader: "DOT".into(),
        ..Tab::default()
    });
    let mut para = paragraph(vec![tab; 20_000]);
    para.line_segs = vec![LineSeg {
        vertsize: 1_000.0,
        baseline: 850.0,
        horzsize: 50_000.0,
        ..LineSeg::default()
    }];
    let pages = crate::render(&document(vec![para]), &mut fonts());
    let marks: usize = pages
        .iter()
        .flat_map(|page| &page.items)
        .map(|item| match item {
            Item::Glyphs(run) => run.glyphs.len(),
            Item::FillRect { .. } => 4,
            Item::Fill { path, .. } | Item::Stroke { path, .. } => path.len(),
            _ => 0,
        })
        .sum();
    assert!(marks > 0 && marks < 10_000, "{marks}");
}

fn repeating_table(rows: i32, headers: i32) -> Table {
    let cells = (0..rows)
        .map(|row| Cell {
            height: 2_000.0,
            header: row < headers,
            ..cell(row, 0, vec![text(&format!("r{row}."))])
        })
        .collect();
    Table {
        repeat_header: true,
        ..table(rows, 1, cells)
    }
}

fn baseline(page: &crate::scene::Page, label: &str) -> f32 {
    page.items
        .iter()
        .find_map(|item| match item {
            Item::Glyphs(run) if run.text == label => Some(run.origin.1),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing {label}"))
}

fn table_caption(side: &str) -> Caption {
    Caption {
        side: side.into(),
        gap: 500.0,
        paragraphs: vec![text("caption")],
        ..Caption::default()
    }
}

#[test]
fn split_table_captions_follow_the_first_or_last_fragment_once() {
    for inline in [true, false] {
        for side in ["TOP", "BOTTOM"] {
            let mut table = repeating_table(5, 0);
            table.pos.treat_as_char = inline;
            table.height = 10_000.0;
            table.caption = Some(table_caption(side));
            let mut doc = document(vec![
                paragraph(vec![RunItem::Table(Box::new(table))]),
                text("after"),
            ]);
            doc.sections[0].page.height = 7_250.0;
            let layout = crate::render_with_text(&doc, &mut fonts());
            assert_eq!(
                layout
                    .text
                    .iter()
                    .map(|page| count(page, "caption"))
                    .sum::<usize>(),
                1
            );
            let [first, last] = layout.pages.as_slice() else {
                panic!("unexpected pages: {:?}", layout.text);
            };
            let row = baseline(last, "r4.");
            if side == "TOP" {
                let caption = baseline(first, "caption");
                assert!(caption >= 8.5);
                assert_eq!(baseline(first, "r0.") - caption, 15.0);
                assert_eq!(baseline(last, "r2."), 8.5);
            } else {
                assert_eq!(baseline(first, "r2."), 48.5);
                assert_eq!(baseline(last, "caption") - row, 25.0);
            }
            assert!(baseline(last, "after") >= row + if side == "TOP" { 20.0 } else { 35.0 });
        }
    }
}

#[test]
fn a_bottom_caption_reserves_space_only_on_the_final_fragment() {
    let mut table = repeating_table(6, 0);
    table.height = 12_000.0;
    table.caption = Some(table_caption("BOTTOM"));
    let mut doc = document(vec![paragraph(vec![RunItem::Table(Box::new(table))])]);
    doc.sections[0].page.height = 6_000.0;
    let pages = crate::render(&doc, &mut fonts());
    assert_eq!(pages.len(), 3);
    assert_eq!(baseline(&pages[0], "r2."), 48.5);
    assert_eq!(baseline(&pages[2], "r5."), 8.5);
    assert_eq!(baseline(&pages[2], "caption"), 33.5);
}

#[test]
fn the_last_line_of_a_split_cell_stays_with_the_bottom_caption() {
    let paragraphs = (0..8).map(|i| text(&format!("line{i}"))).collect();
    let mut table = table(1, 1, vec![cell(0, 0, paragraphs)]);
    table.caption = Some(table_caption("BOTTOM"));
    let mut doc = document(vec![paragraph(vec![RunItem::Table(Box::new(table))])]);
    doc.sections[0].page.height = 6_000.0;
    let pages = crate::render(&doc, &mut fonts());
    let last = pages.last().unwrap();
    assert_eq!(baseline(&pages[0], "line3"), 56.5);
    assert!(baseline(last, "caption") >= baseline(last, "line7") + 15.0);
    assert!(baseline(last, "caption") < last.height);
}

#[test]
fn a_short_paragraph_uses_the_space_after_the_last_table_fragment() {
    let mut doc = document(vec![
        paragraph(vec![RunItem::Table(Box::new(repeating_table(4, 0)))]),
        text("after"),
    ]);
    doc.sections[0].page.height = 6_000.0;
    let pages = crate::render(&doc, &mut fonts());
    assert_eq!(pages.len(), 2);
    assert!(baseline(&pages[1], "after") >= baseline(&pages[1], "r3.") + 20.0);
}

#[test]
fn restarted_footnotes_keep_distinct_origins_and_repeated_headers_do_not_duplicate_them() {
    let note = |label| {
        RunItem::Note(Box::new(Note {
            paragraphs: vec![text(label)],
            ..Note::default()
        }))
    };
    let mut table = repeating_table(5, 1);
    table.cells[0].paragraphs[0].runs[0]
        .items
        .push(note("first note"));
    let mut doc = document(vec![
        paragraph(vec![RunItem::Table(Box::new(table))]),
        paragraph(vec![note("second note")]),
    ]);
    doc.sections[0].page.height = 6_000.0;
    let (_, lines) = lines(&doc);
    assert_eq!(count(&lines, "first note"), 1);
    assert_eq!(count(&lines, "second note"), 1);
}

#[test]
fn forced_breaks_leave_footnote_reserve_in_the_previous_column() {
    for column in [false, true] {
        let mut doc = document(vec![
            paragraph(vec![RunItem::Note(Box::new(Note {
                paragraphs: vec![text("note")],
                ..Note::default()
            }))]),
            Paragraph {
                page_break: !column,
                column_break: column,
                ..paragraph(vec![
                    RunItem::Text("a".into()),
                    RunItem::LineBreak,
                    RunItem::Text("b".into()),
                    RunItem::LineBreak,
                    RunItem::Text("c".into()),
                ])
            },
            text("d"),
        ]);
        doc.sections[0].page.height = 6_500.0;
        doc.sections[0].columns = if column { 2 } else { 1 };
        let pages = crate::render(&doc, &mut fonts());
        assert_eq!(pages.len(), if column { 1 } else { 2 });
        let page = pages.last().unwrap();
        assert_eq!(baseline(page, "d") - baseline(page, "a"), 48.0);
    }
}

#[test]
fn section_tab_stops_apply_to_the_first_line_break_decision() {
    let mut doc = document(vec![paragraph(vec![
        RunItem::Tab,
        RunItem::Text("x".into()),
    ])]);
    doc.sections[0].page.width = 13_000.0;
    doc.sections[0].tab_stop = 1_000.0;
    let mut second = doc.sections[0].clone();
    second.tab_stop = 4_000.0;
    doc.sections.push(second);
    let pages = crate::render(&doc, &mut fonts());
    assert_eq!(baseline(&pages[0], "x"), 8.5);
    assert_eq!(baseline(&pages[1], "x"), 24.5);
}

#[test]
fn paragraph_style_break_starts_at_the_top_of_a_new_page() {
    let mut doc = document(vec![
        text("before"),
        Paragraph {
            para_pr_id: 1,
            ..text("after")
        },
    ]);
    doc.sections[0].columns = 2;
    doc.para_prs.push(ParaPr {
        id: 1,
        page_break_before: true,
        ..ParaPr::default()
    });
    let pages = crate::render(&doc, &mut fonts());
    assert_eq!(pages.len(), 2);
    assert_eq!(baseline(&pages[0], "before"), baseline(&pages[1], "after"));
}

#[test]
fn floating_alignment_uses_the_outer_box_and_paper_height() {
    let doc = document(Vec::new());
    let mut fonts = fonts();
    for (align, y) in [("BOTTOM", 620.0), ("CENTER", 319.5)] {
        let item = RunItem::Picture(Box::new(Picture {
            width: 10_000.0,
            height: 7_000.0,
            out_margins: Margins {
                left: 200.0,
                right: 300.0,
                top: 400.0,
                bottom: 500.0,
            },
            pos: hwp_model::Pos {
                treat_as_char: false,
                horz_align: "RIGHT".into(),
                horz_offset: 600.0,
                vert_rel_to: "PAPER".into(),
                vert_align: align.into(),
                vert_offset: 500.0,
                ..hwp_model::Pos::default()
            },
            ..Picture::default()
        }));
        let rect = Renderer::new(&doc, &mut fonts).floating_rect(
            &item,
            &doc.sections[0],
            &ParaPr::default(),
            50.0,
            500.0,
            100.0,
        );
        assert_eq!(rect.x, 441.0);
        assert_eq!(rect.y, y);
    }
}

#[test]
fn a_header_block_taller_than_the_page_is_paginated_once() {
    let (pages, lines) = lines(&document(vec![paragraph(vec![RunItem::Table(Box::new(
        repeating_table(100, 100),
    ))])]));
    assert_eq!(pages, 3);
    for row in 0..100 {
        assert_eq!(count(&lines, &format!("r{row}.")), 1, "{row}");
    }
}

#[test]
fn a_header_row_that_fits_repeats_on_every_page() {
    let (pages, lines) = lines(&document(vec![paragraph(vec![RunItem::Table(Box::new(
        repeating_table(100, 1),
    ))])]));
    assert_eq!(pages, 3);
    assert_eq!(count(&lines, "r0."), pages);
    assert_eq!(count(&lines, "r99."), 1);
}

#[test]
fn a_fifty_thousand_row_bordered_table_finishes() {
    let cells = (0..50_000)
        .flat_map(|row| (0..2).map(move |col| (row, col)))
        .map(|(row, col)| Cell {
            height: 2_000.0,
            border_fill_id: 1,
            header: row == 0,
            ..cell(
                row,
                col,
                vec![Paragraph {
                    line_segs: vec![LineSeg {
                        vertsize: 1_000.0,
                        ..LineSeg::default()
                    }],
                    ..Paragraph::default()
                }],
            )
        })
        .collect();
    let line = Border {
        border_type: "SOLID".into(),
        width: 0.12,
        color: 0,
    };
    let mut doc = document(vec![paragraph(vec![RunItem::Table(Box::new(Table {
        repeat_header: true,
        ..table(50_000, 2, cells)
    }))])]);
    doc.border_fills = vec![BorderFill {
        id: 1,
        left: line.clone(),
        right: line.clone(),
        top: line.clone(),
        bottom: line,
        ..BorderFill::default()
    }];
    assert!(crate::render(&doc, &mut fonts()).len() > 1_000);
}

#[test]
fn pushing_below_a_float_ends_when_rounding_leaves_an_overlap() {
    let doc = Document::default();
    let mut fonts = fonts();
    let mut renderer = Renderer::new(&doc, &mut fonts);
    renderer.floats.push(Rect::new(0.0, 0.0, 100.0, 1000.1));
    let item = RunItem::Picture(Box::new(Picture {
        out_margins: Margins {
            top: 3e8,
            ..Margins::default()
        },
        ..Picture::default()
    }));
    let rect = renderer.below_floats(&item, Rect::new(0.0, 0.0, 10.0, 10.0), f32::MAX);
    assert!(rect.is_some());
}

#[test]
fn a_reflowed_cell_taller_than_the_page_keeps_all_its_text() {
    let paragraphs = (0..200).map(|line| text(&format!("p{line}."))).collect();
    let doc = document(vec![paragraph(vec![RunItem::Table(Box::new(table(
        1,
        1,
        vec![cell(0, 0, paragraphs)],
    )))])]);
    let layout = crate::render_with_text(&doc, &mut fonts());
    assert!(layout.pages.len() > 1);
    let lines: Vec<String> = layout.text.into_iter().flatten().collect();
    for line in 0..200 {
        assert_eq!(count(&lines, &format!("p{line}.")), 1, "{line}");
    }
    for page in &layout.pages {
        for item in &page.items {
            if let Item::Glyphs(run) = item {
                assert!(run.origin.1 <= page.height, "{}", run.origin.1);
            }
        }
    }
}

fn endnote(value: &str) -> RunItem {
    RunItem::Note(Box::new(Note {
        endnote: true,
        paragraphs: vec![text(value)],
        ..Note::default()
    }))
}

#[test]
fn endnote_text_is_drawn_once_after_the_body() {
    let mut header = repeating_table(100, 1);
    header.cells[0].paragraphs[0].runs[0]
        .items
        .push(endnote("from header"));
    let (_, lines) = lines(&document(vec![
        paragraph(vec![endnote("endtext")]),
        paragraph(vec![RunItem::Table(Box::new(header))]),
        text("last body"),
    ]));
    assert_eq!(count(&lines, "endtext"), 1);
    assert_eq!(count(&lines, "from header"), 1);
    let at = |wanted: &str| lines.iter().position(|line| line.contains(wanted));
    assert!(at("last body") < at("endtext"));
}

#[test]
fn a_two_paragraph_caption_is_measured_as_drawn() {
    let item = RunItem::Picture(Box::new(Picture {
        width: 20_000.0,
        height: 1_000.0,
        caption: Some(Caption {
            side: "TOP".into(),
            gap: 500.0,
            paragraphs: vec![text("first"), text("second")],
            ..Caption::default()
        }),
        ..Picture::default()
    }));
    let mut doc = document(Vec::new());
    doc.para_prs = vec![ParaPr {
        prev: 1_000.0,
        next: 1_000.0,
        ..ParaPr::default()
    }];
    let mut fonts = fonts();
    let mut renderer = Renderer::new(&doc, &mut fonts);
    renderer.new_page(&doc.sections[0], 0);
    renderer.draw_caption(&item, Rect::new(10.0, 500.0, 200.0, 10.0), &doc.sections[0]);
    let drawn: Vec<(f32, f32)> = renderer.pages[0]
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs(run) => Some((run.origin.1, run.size)),
            _ => None,
        })
        .collect();
    let (baseline, size) = drawn[drawn.len() - 1];
    let bottom = baseline + size * 0.15;
    assert!((bottom - 495.0).abs() < 0.01, "{bottom}");
    let top = drawn[0].0 - size * 0.85;
    let [_, space, _, _] = renderer.caption_space(&item, 200.0);
    assert!((500.0 - space - (top - 10.0)).abs() < 0.01, "{top} {space}");
}

#[test]
fn a_new_page_number_shows_in_the_body_and_the_furniture() {
    let numbered = |label: &str| {
        paragraph(vec![
            RunItem::Text(label.into()),
            RunItem::AutoNum("PAGE".into()),
        ])
    };
    let mut doc = document(vec![paragraph(vec![RunItem::NewNum(7)]), numbered("body=")]);
    doc.sections[0].header = vec![numbered("head=")];
    let (_, lines) = lines(&doc);
    assert_eq!(count(&lines, "body=7"), 1, "{lines:?}");
    assert_eq!(count(&lines, "head=7"), 1, "{lines:?}");
}

#[test]
fn a_footnote_is_measured_with_its_number() {
    let doc = Document::default();
    let note = Note {
        prefix: "number ".repeat(40),
        paragraphs: vec![paragraph(vec![RunItem::AutoNum("FOOTNOTE".into())])],
        ..Note::default()
    };
    let mut fonts = fonts();
    let mut renderer = Renderer::new(&doc, &mut fonts);
    assert!(renderer.footnote_height(&note, 100.0) > 20.0);
}

mod page_border {
    use super::{fonts, paragraph, text};
    use crate::fonts::FontBook;
    use crate::scene::{Item, PathOp, Rect};
    use hwp_model::{
        Border, BorderFill, Document, Gradient, Margins, MasterPage, Page, PageBorderFill,
        Paragraph, Pos, RunItem, Section, Shape,
    };

    fn spec(kind: &str, id: i32) -> PageBorderFill {
        PageBorderFill {
            kind: kind.into(),
            border_fill_id: id,
            fill_area: "BORDER".into(),
            offsets: Margins {
                left: 500.0,
                right: 600.0,
                top: 700.0,
                bottom: 800.0,
            },
            ..PageBorderFill::default()
        }
    }

    fn background(id: i32, color: u32) -> BorderFill {
        BorderFill {
            id,
            fill_color: Some(color),
            ..BorderFill::default()
        }
    }

    fn document() -> Document {
        Document {
            border_fills: vec![background(1, 0xabcdef)],
            sections: vec![Section {
                page: Page {
                    width: 60_000.0,
                    height: 70_000.0,
                    margin_left: 5_000.0,
                    margin_right: 6_000.0,
                    margin_top: 4_000.0,
                    margin_bottom: 3_000.0,
                    gutter: 1_000.0,
                    header: 2_000.0,
                    footer: 1_500.0,
                    ..Page::default()
                },
                page_border_fills: vec![spec("BOTH", 1)],
                ..Section::default()
            }],
            ..Document::default()
        }
    }

    fn items(doc: &Document) -> Vec<Item> {
        crate::render(doc, &mut FontBook::default()).remove(0).items
    }

    fn fill_bounds(item: &Item) -> (f32, f32, f32, f32) {
        if let Item::FillRect { rect, .. } = item {
            return (rect.x, rect.y, rect.right(), rect.bottom());
        }
        let Item::Fill { path, .. } = item else {
            panic!("expected a solid fill")
        };
        let [
            PathOp::Move(l, t),
            PathOp::Line(r, _),
            PathOp::Line(_, b),
            PathOp::Line(..),
            PathOp::Close,
        ] = path.as_slice()
        else {
            panic!("expected a rectangle")
        };
        (*l, *t, *r, *b)
    }

    fn solid(color: u32) -> Border {
        Border {
            border_type: "SOLID".into(),
            color,
            ..Border::default()
        }
    }

    #[test]
    fn paper_insets_bound_the_fill_and_each_border_side() {
        let mut doc = document();
        doc.border_fills[0] = BorderFill {
            top: solid(1),
            bottom: solid(2),
            left: solid(3),
            right: solid(4),
            ..background(1, 0xabcdef)
        };
        let items = items(&doc);
        assert_eq!(items.len(), 5);
        assert_eq!(fill_bounds(&items[0]), (5.0, 7.0, 594.0, 692.0));
        for (index, expected) in [
            (1, 5.0, 7.0, 594.0, 7.0),
            (2, 5.0, 692.0, 594.0, 692.0),
            (3, 5.0, 7.0, 5.0, 692.0),
            (4, 594.0, 7.0, 594.0, 692.0),
        ]
        .into_iter()
        .enumerate()
        {
            let Item::Stroke { path, stroke } = &items[index + 1] else {
                panic!("expected a stroke")
            };
            let [PathOp::Move(x, y), PathOp::Line(u, v)] = path.as_slice() else {
                panic!("expected one segment")
            };
            assert_eq!((stroke.color, *x, *y, *u, *v), expected);
        }
    }

    #[test]
    fn content_expands_around_the_selected_header_and_footer() {
        for (header, top) in [(false, 53.0), (true, 33.0)] {
            for (footer, bottom) in [(false, 663.0), (true, 678.0)] {
                let mut doc = document();
                let spec = &mut doc.sections[0].page_border_fills[0];
                spec.text_border = "CONTENT".into();
                spec.header_inside = header;
                spec.footer_inside = footer;
                assert_eq!(fill_bounds(&items(&doc)[0]), (55.0, top, 546.0, bottom));
            }
        }
    }

    #[test]
    fn page_fill_excludes_margins_and_gutter_while_paper_is_full_bleed() {
        for (area, expected) in [
            ("PAGE", (60.0, 40.0, 540.0, 670.0)),
            ("PAPER", (0.0, 0.0, 600.0, 700.0)),
            ("UNKNOWN", (0.0, 0.0, 600.0, 700.0)),
        ] {
            let mut doc = document();
            doc.sections[0].page_border_fills[0].fill_area = area.into();
            assert_eq!(fill_bounds(&items(&doc)[0]), expected, "{area}");
        }
    }

    #[test]
    fn numbered_pages_prefer_the_last_parity_match_then_the_first_both() {
        let mut doc = document();
        doc.sections[0].paragraphs = vec![
            paragraph(vec![RunItem::NewNum(2), RunItem::Text("a".into())]),
            Paragraph {
                page_break: true,
                ..text("b")
            },
        ];
        doc.border_fills = vec![background(1, 10), background(2, 20), background(3, 30)];
        doc.sections[0].page_border_fills = vec![
            spec("BOTH", 1),
            spec("BOTH", 2),
            spec("ODD", 1),
            spec("ODD", 2),
            spec("EVEN", 3),
        ];
        for expected in [[30, 20], [10, 20]] {
            let pages = crate::render(&doc, &mut fonts());
            assert_eq!(pages.len(), 2);
            for (page, color) in pages.iter().zip(expected) {
                assert!(matches!(
                    page.items.first(),
                    Some(Item::Fill { color: c, .. } | Item::FillRect { color: c, .. }) if *c == color
                ));
            }
            doc.sections[0].page_border_fills.pop();
        }
    }

    #[test]
    fn missing_and_invisible_page_styles_leave_the_page_empty() {
        let mut doc = document();
        doc.sections[0].page_border_fills = vec![spec("EVEN", 1)];
        assert!(items(&doc).is_empty());
        doc.sections[0].page_border_fills = vec![spec("BOTH", 2)];
        assert!(items(&doc).is_empty());
        doc.border_fills = vec![BorderFill {
            id: 2,
            ..BorderFill::default()
        }];
        assert!(items(&doc).is_empty());
        let fill = &mut doc.border_fills[0];
        fill.top.border_type.clear();
        fill.left = Border {
            width: 0.0,
            ..solid(1)
        };
        fill.right = Border {
            width: -1.0,
            ..solid(2)
        };
        assert!(items(&doc).is_empty());
        doc.border_fills[0].bottom = solid(3);
        assert!(
            matches!(items(&doc).as_slice(), [Item::Stroke { stroke, .. }] if stroke.color == 3)
        );
    }

    #[test]
    fn borders_are_clipped_to_paper_and_collapsed_bounds_are_skipped() {
        let mut doc = document();
        doc.border_fills[0].top = solid(1);
        doc.sections[0].page_border_fills[0].offsets = Margins {
            left: -500.0,
            right: -500.0,
            top: -500.0,
            bottom: -500.0,
        };
        assert_eq!(fill_bounds(&items(&doc)[0]), (0.0, 0.0, 600.0, 700.0));
        doc.sections[0].page_border_fills[0].offsets.left = 60_000.0;
        assert!(items(&doc).is_empty());
        doc.sections[0].page.width = f64::NAN;
        assert!(items(&doc).is_empty());
    }

    #[test]
    fn gradient_and_border_precede_master_behind_text_shape_and_body_glyphs() {
        let mut doc = document();
        doc.border_fills[0].top = solid(1);
        doc.border_fills[0].gradation = Some(Gradient {
            kind: "LINEAR".into(),
            angle: 0.0,
            center_x: 50.0,
            center_y: 50.0,
            step: 10,
            step_center: 50,
            colors: vec![0, 0xffffff],
            positions: vec![],
        });
        doc.sections[0].master_pages.push(MasterPage {
            applies: "BOTH".into(),
            paragraphs: vec![text("M")],
        });
        doc.sections[0].paragraphs = vec![paragraph(vec![
            RunItem::Shape(Box::new(Shape {
                width: 1_000.0,
                height: 1_000.0,
                fill_color: Some(42),
                line_width: 0.0,
                pos: Pos {
                    treat_as_char: false,
                    text_wrap: "BEHIND_TEXT".into(),
                    ..Pos::default()
                },
                ..Shape::default()
            })),
            RunItem::Text("B".into()),
        ])];
        let pages = crate::render(&doc, &mut fonts());
        let items = &pages[0].items;
        assert!(
            matches!(&items[0], Item::LinearFill(f) if f.rect == Rect::new(5.0, 7.0, 589.0, 685.0))
        );
        assert!(matches!(items[1], Item::Stroke { .. }));
        assert!(matches!(&items[2], Item::Glyphs(run) if run.text == "M"));
        assert!(matches!(
            items[3],
            Item::FillRect { color: 42, .. } | Item::Fill { color: 42, .. }
        ));
        assert!(matches!(&items[4], Item::Glyphs(run) if run.text == "B"));
    }
}

#[test]
fn non_split_table_taller_than_page_splits_at_row_boundary() {
    let mut t = table(
        3,
        1,
        (0..3)
            .map(|r| {
                let mut c = cell(
                    r,
                    0,
                    vec![
                        text(&format!("row{r}a")),
                        text(&format!("row{r}b")),
                        text(&format!("row{r}c")),
                    ],
                );
                c.height = 3_000.0;
                c
            })
            .collect(),
    );
    t.height = 6_000.0;
    let mut doc = document(vec![paragraph(vec![RunItem::Table(Box::new(t))])]);
    doc.sections[0].page.height = 10_000.0;
    let (pages, all) = lines(&doc);
    assert!(pages >= 2);
    assert_eq!(count(&all, "row0a"), 1);
    assert_eq!(count(&all, "row2c"), 1);
}

#[test]
fn splittable_table_after_heading_starts_on_first_page() {
    let mut t = table(
        4,
        1,
        (0..4)
            .map(|r| {
                let mut c = cell(r, 0, vec![text(&format!("trow{r}"))]);
                c.height = 3_000.0;
                c
            })
            .collect(),
    );
    t.height = 12_000.0;
    let mut doc = document(vec![
        text("Heading"),
        paragraph(vec![RunItem::Table(Box::new(t))]),
    ]);
    doc.sections[0].page.height = 11_000.0;
    let layout = crate::render_with_text(&doc, &mut fonts());
    assert!(layout.pages.len() >= 2);
    let page1_text = layout.text[0].join(" ");
    assert!(page1_text.contains("Heading"));
    assert!(page1_text.contains("trow0"));
}

fn path_bbox(ops: &[crate::scene::PathOp]) -> (f32, f32, f32, f32) {
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for op in ops {
        match *op {
            crate::scene::PathOp::Move(x, y) | crate::scene::PathOp::Line(x, y) => {
                xs.push(x);
                ys.push(y);
            }
            crate::scene::PathOp::Cubic(x1, y1, x2, y2, x3, y3) => {
                xs.extend([x1, x2, x3]);
                ys.extend([y1, y2, y3]);
            }
            crate::scene::PathOp::Close => {}
        }
    }
    let min_x = xs.iter().copied().fold(f32::INFINITY, f32::min);
    let max_x = xs.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let min_y = ys.iter().copied().fold(f32::INFINITY, f32::min);
    let max_y = ys.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    (min_x, min_y, max_x, max_y)
}

#[test]
fn multiline_para_float_anchors_to_continuation_line_y() {
    let mut p = paragraph(vec![
        RunItem::Text("first line ".into()),
        RunItem::Text("second line".into()),
        RunItem::Shape(Box::new(Shape {
            width: 1_000.0,
            height: 1_000.0,
            fill_color: Some(0x112233),
            line_width: 0.0,
            pos: hwp_model::Pos {
                treat_as_char: false,
                vert_rel_to: "PARA".into(),
                horz_rel_to: "PARA".into(),
                text_wrap: "IN_FRONT_OF_TEXT".into(),
                ..hwp_model::Pos::default()
            },
            ..Shape::default()
        })),
    ]);
    p.line_segs = vec![
        LineSeg {
            textpos: 0,
            vertpos: 0.0,
            vertsize: 1_000.0,
            textheight: 1_000.0,
            baseline: 850.0,
            spacing: 600.0,
            horzpos: 0.0,
            horzsize: 40_000.0,
            ..LineSeg::default()
        },
        LineSeg {
            textpos: 11,
            vertpos: 1_600.0,
            vertsize: 1_000.0,
            textheight: 1_000.0,
            baseline: 850.0,
            spacing: 600.0,
            horzpos: 0.0,
            horzsize: 40_000.0,
            ..LineSeg::default()
        },
    ];
    let doc = document(vec![p]);
    let pages = crate::render(&doc, &mut fonts());
    let (_, min_y, _, _) = pages[0]
        .items
        .iter()
        .find_map(|item| match item {
            Item::Fill {
                color: 0x112233,
                path,
                ..
            } => Some(path_bbox(path)),
            Item::FillRect {
                color: 0x112233,
                rect,
                ..
            } => Some((rect.x, rect.y, rect.right(), rect.bottom())),
            _ => None,
        })
        .expect("floating shape");
    assert!(min_y >= 14.0);
}

#[test]
fn square_float_wraps_multiple_following_lines() {
    let mut doc = document(vec![paragraph(vec![
        RunItem::Shape(Box::new(Shape {
            width: 10_000.0,
            height: 4_000.0,
            fill_color: Some(0x445566),
            line_width: 0.0,
            pos: hwp_model::Pos {
                treat_as_char: false,
                vert_rel_to: "PARA".into(),
                horz_rel_to: "COLUMN".into(),
                text_wrap: "SQUARE".into(),
                ..hwp_model::Pos::default()
            },
            ..Shape::default()
        })),
        RunItem::Text("word ".repeat(35)),
    ])]);
    doc.sections[0].page.width = 24_000.0;
    doc.sections[0].page.margin_left = 0.0;
    doc.sections[0].page.margin_right = 0.0;
    let pages = crate::render(&doc, &mut fonts());
    let glyph_xs: Vec<(f32, f32)> = pages[0]
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs(run) => Some((run.origin.0, run.origin.1)),
            _ => None,
        })
        .collect();
    let shifted_lines = glyph_xs.iter().filter(|(x, _)| *x >= 95.0).count();
    let unshifted_lines = glyph_xs.iter().filter(|(x, _)| *x < 5.0).count();
    assert!(shifted_lines >= 2);
    assert!(unshifted_lines >= 1);
}

#[test]
fn underlined_centered_tabs_stay_inside_page_margins_and_consecutive_tabs_wrap() {
    let mut doc = document(vec![paragraph(vec![
        RunItem::Text("Label".into()),
        RunItem::Tab,
        RunItem::Tab,
        RunItem::Tab,
        RunItem::Tab,
        RunItem::Tab,
        RunItem::Tab,
        RunItem::Tab,
        RunItem::Tab,
        RunItem::Tab,
        RunItem::Tab,
        RunItem::Tab,
        RunItem::Tab,
    ])]);
    doc.char_prs.push(hwp_model::CharPr {
        id: 0,
        height: 1_000.0,
        underline: "BOTTOM".into(),
        ..hwp_model::CharPr::default()
    });
    doc.para_prs.push(ParaPr {
        id: 0,
        align: "CENTER".into(),
        ..ParaPr::default()
    });
    doc.sections[0].tab_stop = 4_000.0;
    doc.sections[0].page.width = 26_000.0;
    doc.sections[0].page.margin_left = 2_000.0;
    doc.sections[0].page.margin_right = 2_000.0;
    let pages = crate::render(&doc, &mut fonts());
    let max_x = pages[0]
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs(run) => Some(run.origin.0),
            Item::Fill { path, .. } => Some(path_bbox(path).2),
            Item::FillRect { rect, .. } => Some(rect.right()),
            _ => None,
        })
        .fold(0.0f32, f32::max);
    assert!(max_x <= 245.0);
    let underline_ys: std::collections::BTreeSet<i32> = pages[0]
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Fill { path, .. } => Some(path_bbox(path).1.round() as i32),
            Item::FillRect { rect, .. } => Some(rect.y.round() as i32),
            _ => None,
        })
        .collect();
    assert!(underline_ys.len() >= 2);
}

#[test]
fn reflowed_at_least_cell_reserves_full_line_spacing() {
    let mut t = table(1, 1, vec![cell(0, 0, vec![text("one"), text("two")])]);
    t.cells[0].border_fill_id = 1;
    let mut doc = document(vec![paragraph(vec![RunItem::Table(Box::new(t))])]);
    doc.para_prs.push(ParaPr {
        id: 0,
        line_spacing_type: "AT_LEAST".into(),
        line_spacing: 2_000.0,
        ..ParaPr::default()
    });
    doc.border_fills.push(BorderFill {
        id: 1,
        fill_color: Some(0xEEEEEE),
        ..BorderFill::default()
    });
    let pages = crate::render(&doc, &mut fonts());
    let (_, min_y, _, max_y) = pages[0]
        .items
        .iter()
        .find_map(|item| match item {
            Item::Fill {
                color: 0xEEEEEE,
                path,
                ..
            } => Some(path_bbox(path)),
            Item::FillRect {
                color: 0xEEEEEE,
                rect,
                ..
            } => Some((rect.x, rect.y, rect.right(), rect.bottom())),
            _ => None,
        })
        .expect("cell fill");
    assert!(max_y - min_y >= 38.0);
}

#[test]
fn non_displacing_para_float_anchors_to_displaced_line_top() {
    let mut p = paragraph(vec![
        RunItem::Shape(Box::new(Shape {
            width: 10_000.0,
            height: 5_115.0,
            fill_color: Some(0x111111),
            line_width: 0.0,
            pos: hwp_model::Pos {
                treat_as_char: false,
                vert_rel_to: "PARA".into(),
                horz_rel_to: "COLUMN".into(),
                text_wrap: "TOP_AND_BOTTOM".into(),
                ..hwp_model::Pos::default()
            },
            ..Shape::default()
        })),
        RunItem::Shape(Box::new(Shape {
            width: 4_000.0,
            height: 1_600.0,
            fill_color: Some(0x223344),
            line_width: 0.0,
            pos: hwp_model::Pos {
                treat_as_char: false,
                vert_rel_to: "PARA".into(),
                horz_rel_to: "PARA".into(),
                text_wrap: "IN_FRONT_OF_TEXT".into(),
                vert_offset: -4_326.0,
                flow_with_text: true,
                ..hwp_model::Pos::default()
            },
            ..Shape::default()
        })),
    ]);
    p.line_segs = vec![LineSeg {
        textpos: 0,
        vertpos: 5_115.0,
        vertsize: 1_600.0,
        textheight: 1_600.0,
        baseline: 1_360.0,
        spacing: 960.0,
        horzpos: 0.0,
        horzsize: 40_000.0,
        ..LineSeg::default()
    }];
    let doc = document(vec![p]);
    let pages = crate::render(&doc, &mut fonts());
    let (_, min_y, _, _) = pages[0]
        .items
        .iter()
        .find_map(|item| match item {
            Item::Fill {
                color: 0x223344,
                path,
                ..
            } => Some(path_bbox(path)),
            Item::FillRect {
                color: 0x223344,
                rect,
                ..
            } => Some((rect.x, rect.y, rect.right(), rect.bottom())),
            _ => None,
        })
        .expect("overlay shape");
    assert!((min_y - 7.89).abs() < 0.5, "min_y={min_y}");
}

#[test]
fn reflowed_at_least_cell_includes_para_after() {
    let mut t = table(1, 1, vec![cell(0, 0, vec![text("line1")])]);
    t.cells[0].border_fill_id = 1;
    let mut doc = document(vec![paragraph(vec![RunItem::Table(Box::new(t))])]);
    doc.para_prs.push(ParaPr {
        id: 0,
        line_spacing_type: "AT_LEAST".into(),
        line_spacing: 1_400.0,
        next: 300.0,
        ..ParaPr::default()
    });
    doc.border_fills.push(BorderFill {
        id: 1,
        fill_color: Some(0xDDDDDD),
        ..BorderFill::default()
    });
    let pages = crate::render(&doc, &mut fonts());
    let (_, min_y, _, max_y) = pages[0]
        .items
        .iter()
        .find_map(|item| match item {
            Item::Fill {
                color: 0xDDDDDD,
                path,
                ..
            } => Some(path_bbox(path)),
            Item::FillRect {
                color: 0xDDDDDD,
                rect,
                ..
            } => Some((rect.x, rect.y, rect.right(), rect.bottom())),
            _ => None,
        })
        .expect("cell fill");
    assert!(max_y - min_y >= 16.5, "h={}", max_y - min_y);
}

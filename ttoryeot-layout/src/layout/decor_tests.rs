use crate::fonts::FontBook;
use crate::scene::{Item, Page, PathOp, Rect};
use hwp_model::{
    Border, BorderFill, Cell, CharPr, ColumnDef, Document, Margins, ParaPr, Paragraph, Run,
    RunItem, Section, Table,
};

const BLUE: u32 = 0x0000_00FF;

fn fonts() -> FontBook {
    FontBook::scan(&["../assets/fonts/LiberationSans-Regular.ttf".into()])
}

fn render(doc: &Document) -> Vec<Page> {
    crate::render(doc, &mut fonts())
}

fn millimetres(kind: &str, width: f64) -> Border {
    Border {
        border_type: kind.into(),
        width,
        color: 0,
    }
}

fn boxed(fill_color: Option<u32>) -> BorderFill {
    let side = millimetres("SOLID", 0.12);
    BorderFill {
        id: 1,
        left: side.clone(),
        right: side.clone(),
        top: side.clone(),
        bottom: side,
        fill_color,
        ..BorderFill::default()
    }
}

fn text(value: &str) -> Paragraph {
    Paragraph {
        runs: vec![Run {
            items: vec![RunItem::Text(value.into())],
            ..Run::default()
        }],
        ..Paragraph::default()
    }
}

fn styled(value: &str, para_pr_id: i32) -> Paragraph {
    Paragraph {
        para_pr_id,
        ..text(value)
    }
}

fn document(paragraphs: Vec<Paragraph>) -> Document {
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
        ..Document::default()
    }
}

fn bordered(paragraphs: Vec<Paragraph>, fill: BorderFill, pp: ParaPr) -> Document {
    let mut doc = document(paragraphs);
    doc.border_fills = vec![fill];
    doc.para_prs = vec![
        ParaPr::default(),
        ParaPr {
            id: 1,
            border_fill_id_ref: 1,
            ..pp
        },
    ];
    doc
}

fn fills(page: &Page) -> Vec<(usize, Rect)> {
    page.items
        .iter()
        .enumerate()
        .filter_map(|(at, item)| {
            if let Item::FillRect { rect, .. } = item {
                return Some((at, *rect));
            }
            let Item::Fill { path, .. } = item else {
                return None;
            };
            let points: Vec<(f32, f32)> = path
                .iter()
                .filter_map(|op| match *op {
                    PathOp::Move(x, y) | PathOp::Line(x, y) => Some((x, y)),
                    _ => None,
                })
                .collect();
            let min = |values: &dyn Fn(&(f32, f32)) -> f32| {
                points.iter().map(values).fold(f32::MAX, f32::min)
            };
            let max = |values: &dyn Fn(&(f32, f32)) -> f32| {
                points.iter().map(values).fold(f32::MIN, f32::max)
            };
            let (x, y) = (min(&|p| p.0), min(&|p| p.1));
            Some((at, Rect::new(x, y, max(&|p| p.0) - x, max(&|p| p.1) - y)))
        })
        .collect()
}

struct Stroke {
    at: usize,
    from: (f32, f32),
    to: (f32, f32),
}

fn strokes(page: &Page) -> Vec<Stroke> {
    page.items
        .iter()
        .enumerate()
        .filter_map(|(at, item)| match item {
            Item::Stroke { path, .. } => match path[..] {
                [PathOp::Move(x1, y1), PathOp::Line(x2, y2)] => Some(Stroke {
                    at,
                    from: (x1, y1),
                    to: (x2, y2),
                }),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn horizontals(page: &Page) -> Vec<Stroke> {
    let mut all = strokes(page);
    all.retain(|line| line.from.1 == line.to.1);
    all
}

fn verticals(page: &Page) -> Vec<Stroke> {
    let mut all = strokes(page);
    all.retain(|line| line.from.0 == line.to.0);
    all
}

struct Glyphs {
    at: usize,
    left: f32,
    right: f32,
    y: f32,
    text: String,
}

fn glyphs(page: &Page) -> Vec<Glyphs> {
    page.items
        .iter()
        .enumerate()
        .filter_map(|(at, item)| match item {
            Item::Glyphs(run) => Some(Glyphs {
                at,
                left: run.origin.0 + run.glyphs.first()?.1,
                right: run.origin.0 + run.glyphs.last()?.1,
                y: run.origin.1,
                text: run.text.clone(),
            }),
            _ => None,
        })
        .collect()
}

fn left_of(page: &Page, value: &str) -> f32 {
    glyphs(page)
        .into_iter()
        .find(|run| run.text.starts_with(value))
        .map(|run| run.left)
        .unwrap_or_else(|| panic!("{value} is missing"))
}

fn y_of(page: &Page, value: &str) -> f32 {
    glyphs(page)
        .into_iter()
        .find(|run| run.text.starts_with(value))
        .map(|run| run.y)
        .unwrap_or_else(|| panic!("{value} is missing"))
}

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 0.6, "{a} != {b}");
}

#[test]
fn paragraph_bottom_border_is_drawn_behind_the_text() {
    for (kind, width, rails) in [("SOLID", 0.7, 1), ("DOUBLE_SLIM", 0.5, 2)] {
        let fill = BorderFill {
            id: 1,
            bottom: millimetres(kind, width),
            ..BorderFill::default()
        };
        let doc = bordered(vec![styled("divider", 1)], fill, ParaPr::default());
        let page = &render(&doc)[0];
        let lines = strokes(page);
        assert_eq!(lines.len(), rails, "{kind}");
        let first_text = glyphs(page)[0].at;
        for line in lines {
            assert!(line.at < first_text);
            assert!((line.from.1 - 60.0).abs() < 2.0, "{}", line.from.1);
            near(line.from.0.min(line.to.0), 50.0);
            near(line.from.0.max(line.to.0), 550.0);
        }
    }
}

#[test]
fn paragraph_shading_follows_margins_and_offsets() {
    let shade = BorderFill {
        id: 1,
        fill_color: Some(BLUE),
        ..BorderFill::default()
    };
    let margins = ParaPr {
        margin_left: 2_000.0,
        margin_right: 1_000.0,
        ..ParaPr::default()
    };
    let offsets = Margins {
        left: 300.0,
        right: 200.0,
        top: 100.0,
        bottom: 400.0,
    };
    for (ignore_margin, offsets, x, right, top, bottom) in [
        (false, Margins::default(), 70.0, 540.0, 50.0, 60.0),
        (true, Margins::default(), 50.0, 550.0, 50.0, 60.0),
        (false, offsets.clone(), 67.0, 542.0, 49.0, 64.0),
        (true, offsets, 47.0, 552.0, 49.0, 64.0),
    ] {
        let pp = ParaPr {
            ignore_margin,
            border_offsets: offsets,
            ..margins.clone()
        };
        let doc = bordered(vec![styled("shaded", 1)], shade.clone(), pp);
        let page = &render(&doc)[0];
        let all = fills(page);
        assert_eq!(all.len(), 1);
        let (at, rect) = all[0];
        assert!(at < glyphs(page)[0].at);
        near(rect.x, x);
        near(rect.right(), right);
        near(rect.y, top);
        near(rect.bottom(), bottom);
    }
}

#[test]
fn connected_paragraphs_share_one_box() {
    for (connect, boxes) in [(true, 1), (false, 2)] {
        let pp = ParaPr {
            connect,
            ..ParaPr::default()
        };
        let doc = bordered(
            vec![styled("one", 1), styled("two", 1), styled("after", 0)],
            boxed(Some(BLUE)),
            pp,
        );
        let page = &render(&doc)[0];
        let all = fills(page);
        assert_eq!(all.len(), boxes);
        assert_eq!(horizontals(page).len(), 2 * boxes);
        assert_eq!(verticals(page).len(), 2 * boxes);
        let text = glyphs(page);
        assert!(all[0].0 < text[0].at);
        if connect {
            near(all[0].1.y, 50.0);
            near(all[0].1.bottom(), 76.0);
        }
    }
}

#[test]
fn a_paragraph_split_across_columns_stays_open_at_the_break() {
    let mut doc = bordered(
        vec![styled(&"word ".repeat(60), 1)],
        boxed(None),
        ParaPr::default(),
    );
    doc.sections[0].page.height = 15_000.0;
    doc.sections[0].columns = 2;
    doc.sections[0].column_gap = 2_000.0;
    let pages = render(&doc);
    assert_eq!(pages.len(), 2);
    let (first, last) = (horizontals(&pages[0]), horizontals(&pages[1]));
    assert_eq!((first.len(), last.len()), (1, 1));
    near(first[0].from.1, 50.0);
    assert!(first[0].from.0 < 300.0 && last[0].from.0 < 300.0);
    assert!(last[0].from.1 > 51.0);
    assert_eq!(verticals(&pages[0]).len(), 4);
    assert_eq!(verticals(&pages[1]).len(), 2);
}

#[test]
fn a_table_inside_a_bordered_paragraph_keeps_the_outer_box() {
    let cell = Cell {
        col_span: 1,
        row_span: 1,
        width: 10_000.0,
        height: 2_000.0,
        paragraphs: vec![styled("inner", 2)],
        ..Cell::default()
    };
    let table = Table {
        rows: 1,
        cols: 1,
        width: 10_000.0,
        cells: vec![cell],
        ..Table::default()
    };
    let mut host = styled("", 1);
    host.runs[0].items = vec![RunItem::Table(Box::new(table))];
    let pp = ParaPr {
        connect: true,
        ..ParaPr::default()
    };
    let mut doc = bordered(
        vec![styled("before", 1), host, styled("after", 1)],
        boxed(Some(BLUE)),
        pp,
    );
    doc.border_fills.push(BorderFill {
        id: 2,
        fill_color: Some(0x00FF_0000),
        ..BorderFill::default()
    });
    doc.para_prs.push(ParaPr {
        id: 2,
        border_fill_id_ref: 2,
        ..ParaPr::default()
    });
    let page = &render(&doc)[0];
    let all = fills(page);
    assert_eq!(all.len(), 2);
    let (outer, inner) = (all[0], all[1]);
    assert!(outer.0 < glyphs(page)[0].at);
    near(outer.1.width, 500.0);
    assert!(inner.1.width < 101.0);
    assert!(outer.1.bottom() > inner.1.bottom());
}

#[test]
fn cached_rendering_matches_with_paragraph_borders() {
    let mut doc = bordered(
        vec![styled("one", 1), styled("two", 0), styled("three", 1)],
        boxed(Some(BLUE)),
        ParaPr::default(),
    );
    let mut fonts = fonts();
    let mut cache = crate::ParagraphCache::default();
    for value in ["two", "changed"] {
        doc.sections[0].paragraphs[1] = styled(value, 0);
        for _ in 0..2 {
            let (cached, _) = cache.render(&doc, &mut fonts);
            let full = crate::render(&doc, &mut fonts);
            let order = |page: &Page| {
                let boxes: Vec<usize> = fills(page).iter().map(|(at, _)| *at).collect();
                let lines: Vec<usize> = strokes(page).iter().map(|line| line.at).collect();
                let text: Vec<(usize, String)> = glyphs(page)
                    .into_iter()
                    .map(|run| (run.at, run.text))
                    .collect();
                (page.items.len(), boxes, lines, text)
            };
            assert_eq!(order(&cached[0]), order(&full[0]));
        }
    }
}

#[test]
fn character_border_wraps_exactly_its_run() {
    let mut para = text("xx ");
    para.runs.push(Run {
        char_pr_id: 1,
        items: vec![RunItem::Text("ab".into())],
        ..Run::default()
    });
    para.runs.push(Run {
        char_pr_id: 0,
        items: vec![RunItem::Text(" yy".into())],
        ..Run::default()
    });
    let mut doc = document(vec![para]);
    doc.border_fills = vec![boxed(Some(BLUE))];
    doc.char_prs = vec![
        CharPr::default(),
        CharPr {
            id: 1,
            border_fill_id_ref: 1,
            ..CharPr::default()
        },
    ];
    let page = &render(&doc)[0];
    let all = fills(page);
    assert_eq!(all.len(), 1);
    let (at, rect) = all[0];
    let text = glyphs(page);
    assert!(text.iter().all(|run| at < run.at));
    assert!(strokes(page).iter().all(|line| line.at < text[0].at));
    assert_eq!(strokes(page).len(), 4);
    near(rect.x, left_of(page, "a"));
    near(rect.width, 11.12);
    near(rect.height, 13.0);
}

#[test]
fn invisible_border_fills_emit_nothing() {
    let mut doc = bordered(
        vec![styled("plain", 1)],
        BorderFill {
            id: 1,
            ..BorderFill::default()
        },
        ParaPr::default(),
    );
    doc.char_prs = vec![CharPr {
        border_fill_id_ref: 1,
        ..CharPr::default()
    }];
    let page = &render(&doc)[0];
    assert!(fills(page).is_empty() && strokes(page).is_empty());
}

fn uneven(count: i32, widths: &[f64], gaps: &[f64], direction: &str) -> ColumnDef {
    ColumnDef {
        count,
        same_width: false,
        widths: widths.to_vec(),
        gaps: gaps.to_vec(),
        line_type: "SOLID".into(),
        direction: direction.into(),
        ..ColumnDef::default()
    }
}

fn hancom_three(direction: &str) -> ColumnDef {
    uneven(
        3,
        &[6552.0, 12234.0, 12236.0],
        &[873.0, 873.0, 0.0],
        direction,
    )
}

fn in_columns(def: ColumnDef, labels: &[&str]) -> Document {
    let paragraphs = labels
        .iter()
        .enumerate()
        .map(|(index, label)| Paragraph {
            column_break: index > 0,
            columns: (index == 0).then(|| def.clone()),
            ..text(label)
        })
        .collect();
    document(paragraphs)
}

const UNIT: f32 = 500.0 / 32768.0;

#[test]
fn uneven_columns_use_their_own_widths_and_gaps() {
    let page = &render(&in_columns(hancom_three("LEFT"), &["aa", "bb", "cc"]))[0];
    let second = 50.0 + (6552.0 + 873.0) * UNIT;
    let third = second + (12234.0 + 873.0) * UNIT;
    near(left_of(page, "aa"), 50.0);
    near(left_of(page, "bb"), second);
    near(left_of(page, "cc"), third);
    let dividers: Vec<f32> = verticals(page).iter().map(|line| line.from.0).collect();
    assert_eq!(dividers.len(), 2);
    near(dividers[0], 50.0 + (6552.0 + 873.0 / 2.0) * UNIT);
    near(dividers[1], second + (12234.0 + 873.0 / 2.0) * UNIT);
}

#[test]
fn right_to_left_columns_start_at_the_rightmost_slot() {
    let def = uneven(2, &[1.0, 3.0], &[0.0], "RIGHT");
    let def = ColumnDef {
        gap: 2_000.0,
        ..def
    };
    let page = &render(&in_columns(def, &["aa", "bb"]))[0];
    near(left_of(page, "aa"), 50.0 + 120.0 + 20.0);
    near(left_of(page, "bb"), 50.0);
    near(verticals(page)[0].from.0, 50.0 + 120.0 + 10.0);
}

#[test]
fn column_layout_changes_mid_section() {
    let mut paragraphs = vec![text("one")];
    let two = uneven(2, &[1.0, 3.0], &[1.0], "LEFT");
    paragraphs.push(Paragraph {
        columns: Some(two),
        ..text("two")
    });
    paragraphs.push(Paragraph {
        column_break: true,
        ..text("wide")
    });
    paragraphs.push(Paragraph {
        columns: Some(hancom_three("LEFT")),
        ..text("three_a")
    });
    paragraphs.push(Paragraph {
        column_break: true,
        ..text("three_b")
    });
    paragraphs.push(Paragraph {
        column_break: true,
        ..text("three_c")
    });
    let page = &render(&document(paragraphs))[0];
    near(left_of(page, "one"), 50.0);
    near(left_of(page, "two"), 50.0);
    near(left_of(page, "wide"), 50.0 + 2.0 * 100.0);
    near(left_of(page, "three_a"), 50.0);
    near(left_of(page, "three_b"), 50.0 + (6552.0 + 873.0) * UNIT);
    near(
        left_of(page, "three_c"),
        50.0 + (6552.0 + 12234.0 + 1746.0) * UNIT,
    );
    assert!(y_of(page, "two") > y_of(page, "one") + 10.0);
    near(y_of(page, "two"), y_of(page, "wide"));
    assert!(y_of(page, "three_a") > y_of(page, "two") + 10.0);
    near(y_of(page, "three_a"), y_of(page, "three_b"));
    near(y_of(page, "three_b"), y_of(page, "three_c"));
    let lines = verticals(page);
    assert_eq!(lines.len(), 3);
    near(lines[0].from.0, 50.0 + 1.5 * 100.0);
    near(lines[1].from.0, 50.0 + (6552.0 + 873.0 / 2.0) * UNIT);
    near(
        lines[2].from.0,
        50.0 + (6552.0 + 873.0 + 12234.0 + 873.0 / 2.0) * UNIT,
    );
    assert!(lines[1].from.1 > lines[0].to.1);
}

#[test]
fn stored_mid_section_zones_stack_and_break_pages_cleanly() {
    let seg = |vertpos: f64, vertsize: f64| hwp_model::LineSeg {
        vertpos,
        vertsize,
        textheight: vertsize,
        baseline: vertsize * 0.85,
        spacing: 600.0,
        horzsize: 10_000.0,
        ..hwp_model::LineSeg::default()
    };
    let one = Paragraph {
        line_segs: vec![seg(0.0, 1_000.0)],
        columns: Some(ColumnDef {
            count: 1,
            ..ColumnDef::default()
        }),
        ..text("first")
    };
    let two = Paragraph {
        line_segs: vec![seg(0.0, 1_000.0)],
        columns: Some(uneven(2, &[1.0, 1.0], &[0.2], "LEFT")),
        ..text("second")
    };
    let three = Paragraph {
        line_segs: vec![seg(0.0, 59_000.0)],
        columns: Some(uneven(3, &[1.0, 1.0, 1.0], &[0.2, 0.2], "LEFT")),
        ..text("third")
    };
    let pages = render(&document(vec![one, two, three]));
    assert_eq!(pages.len(), 2);
    assert!(y_of(&pages[0], "second") > y_of(&pages[0], "first") + 10.0);
    assert_eq!(verticals(&pages[0]).len(), 1);
    assert_eq!(verticals(&pages[1]).len(), 2);
    near(y_of(&pages[1], "third"), 50.0 + 590.0 * 0.85);
}

#[test]
fn flowed_text_reflows_to_the_next_column_width() {
    for widths in [[1.0, 3.0], [3.0, 1.0]] {
        let def = uneven(2, &widths, &[0.2], "LEFT");
        let mut doc = in_columns(def, &[&"word ".repeat(40)]);
        doc.sections[0].page.height = 15_000.0;
        let scale = 500.0 / 4.2;
        let split = 50.0 + (widths[0] as f32 + 0.2) * scale;
        let pages = render(&doc);
        let (first, second): (Vec<_>, Vec<_>) = glyphs(&pages[0])
            .into_iter()
            .partition(|run| run.left < split - 1.0);
        assert!(!first.is_empty() && !second.is_empty());
        let reach = |runs: &[Glyphs], left: f32| {
            runs.iter().map(|run| run.right - left).fold(0.0, f32::max)
        };
        for (runs, left, width) in [
            (&first, 50.0, widths[0] as f32 * scale),
            (&second, split, widths[1] as f32 * scale),
        ] {
            let reach = reach(runs, left);
            assert!(reach < width && reach > width - 40.0, "{reach} in {width}");
        }
    }
}

#[test]
fn split_tables_follow_uneven_column_offsets() {
    let cells = (0..6)
        .map(|row| Cell {
            row,
            col_span: 1,
            row_span: 1,
            width: 8_000.0,
            height: 2_000.0,
            paragraphs: vec![text(&format!("r{row}"))],
            ..Cell::default()
        })
        .collect();
    let table = Table {
        rows: 6,
        cols: 1,
        width: 8_000.0,
        page_break_mode: "CELL".into(),
        cells,
        ..Table::default()
    };
    let def = uneven(2, &[1.0, 3.0], &[0.2], "LEFT");
    let mut doc = in_columns(def, &[""]);
    doc.sections[0].paragraphs[0].runs[0].items = vec![RunItem::Table(Box::new(table))];
    doc.sections[0].page.height = 18_000.0;
    let page = &render(&doc)[0];
    near(left_of(page, "r5") - left_of(page, "r0"), 1.2 * 500.0 / 4.2);
}

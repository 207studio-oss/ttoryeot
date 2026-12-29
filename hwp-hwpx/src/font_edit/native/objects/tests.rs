use super::*;

const TRACK: i32 = 2000;
const GAP: i32 = 100;
const SPANNED: i32 = 2 * TRACK + GAP;

fn table_xml(dialect: Dialect, layout: &[&[u8]]) -> String {
    let rows = layout.len();
    let columns = layout[0].len();
    let width = columns as i32 * (TRACK + GAP) - GAP;
    let height = rows as i32 * (TRACK + GAP) - GAP;
    let mut body = String::new();
    for (row, band) in layout.iter().enumerate() {
        body.push_str(dialect.choose("<hp:tr>", "<ROW>"));
        for (column, &id) in band.iter().enumerate() {
            if (row > 0 && layout[row - 1][column] == id) || (column > 0 && band[column - 1] == id)
            {
                continue;
            }
            let rows = layout[row..].iter().take_while(|r| r[column] == id).count();
            let cols = band[column..].iter().take_while(|&&c| c == id).count();
            let width = cols as i32 * (TRACK + GAP) - GAP;
            let height = rows as i32 * (TRACK + GAP) - GAP;
            let text = char::from(id);
            body.push_str(&match dialect {
                Dialect::Hwpx => format!(
                    r#"<hp:tc borderFillIDRef="1"><hp:subList><hp:p><hp:run><hp:t>{text}</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="{column}" rowAddr="{row}"/><hp:cellSpan colSpan="{cols}" rowSpan="{rows}"/><hp:cellSz width="{width}" height="{height}"/></hp:tc>"#
                ),
                Dialect::Hml => format!(
                    r#"<CELL ColAddr="{column}" RowAddr="{row}" ColSpan="{cols}" RowSpan="{rows}" Width="{width}" Height="{height}" BorderFill="1"><PARALIST><P><TEXT><CHAR>{text}</CHAR></TEXT></P></PARALIST></CELL>"#
                ),
            });
        }
        body.push_str(dialect.choose("</hp:tr>", "</ROW>"));
    }
    match dialect {
        Dialect::Hwpx => format!(
            r#"<hp:tbl rowCnt="{rows}" colCnt="{columns}" cellSpacing="{GAP}"><hp:sz width="{width}" height="{height}"/><hp:cellzoneList itemCnt="1"><hp:cellzone startRowAddr="0" endRowAddr="1" startColAddr="0" endColAddr="1" borderFillIDRef="1"/></hp:cellzoneList>{body}</hp:tbl>"#
        ),
        Dialect::Hml => format!(
            r#"<TABLE RowCount="{rows}" ColCount="{columns}" CellSpacing="{GAP}"><SHAPEOBJECT><SIZE Width="{width}" Height="{height}"/></SHAPEOBJECT><CELLZONELIST Count="1"><CELLZONE StartRowAddr="0" EndRowAddr="1" StartColAddr="0" EndColAddr="1" BorderFill="1"/></CELLZONELIST>{body}</TABLE>"#
        ),
    }
}

fn source(dialect: Dialect, layout: &[&[u8]]) -> Vec<u8> {
    let table = table_xml(dialect, layout);
    match dialect {
        Dialect::Hml => format!(
            r#"<HWPML><HEAD/><BODY><SECTION><P><TEXT><CHAR>Before</CHAR>{table}<CHAR>After</CHAR></TEXT></P></SECTION></BODY></HWPML>"#
        ).into_bytes(),
        Dialect::Hwpx => {
            let binary = include_bytes!("../../../../../hwp-core/tests/fixtures/synthetic-native.hwpx");
            let zip = crate::zip::MiniZip::new(binary).unwrap();
            let path = "Contents/section0.xml";
            let data = String::from_utf8(zip.read(path).unwrap()).unwrap();
            let opening = data.find("<hp:tbl ").unwrap();
            let closing = data[opening..].find("</hp:tbl>").unwrap() + opening + "</hp:tbl>".len();
            let data = format!("{}{table}{}", &data[..opening], &data[closing..]);
            zip.rewrite(&[(path.into(), data.into_bytes())].into()).unwrap()
        }
    }
}

fn assert_grid(revision: &Revision, expected: &[&[u8]]) {
    let dialect = revision.dialect();
    let xml = revision.part(Part::Section(0)).unwrap();
    let root = revision.section_root(xml.body()).unwrap();
    let (node, kind) = objects(dialect, &root).next().unwrap();
    let ObjectKind::Table { rows, columns } = kind else {
        panic!("expected a table")
    };
    assert_eq!(
        (usize::from(rows), usize::from(columns)),
        (expected.len(), expected[0].len())
    );
    let table =
        Table::read(dialect, node, rows, columns).expect("grid is complete with no overlaps");
    for (row, band) in expected.iter().enumerate() {
        for (column, id) in band.iter().copied().enumerate() {
            let cell = table.cell(row as u16, column as u16).unwrap();
            let text = cell.node.text();
            assert_eq!(
                text.as_bytes(),
                if id == b'.' {
                    &[]
                } else {
                    std::slice::from_ref(&id)
                }
            );
            assert_eq!(
                cell.node
                    .number(dialect.choose("borderFillIDRef", "BorderFill")),
                Some(1)
            );
        }
    }
}

fn edit(revision: &Revision, action: ObjectChange) -> Revision {
    let mut document = revision.model().unwrap();
    let id = revision.objects().unwrap()[0].id;
    let (changed, preview) = revision.change_object(id, action, &document).unwrap();
    preview.apply(&mut document);
    let saved = changed.save().unwrap();
    assert_eq!(
        Revision::open(saved.into())
            .unwrap()
            .model()
            .unwrap()
            .sections,
        document.sections
    );
    changed
}

#[test]
fn merged_table_insertion_extends_only_crossed_cells() {
    for dialect in [Dialect::Hwpx, Dialect::Hml] {
        let revision = Revision::open(source(dialect, &[b"AAB", b"AAC", b"DDE"]).into()).unwrap();
        let row = edit(&revision, ObjectChange::InsertRow { after: 0 });
        assert_grid(&row, &[b"AAB", b"AA.", b"AAC", b"DDE"]);
        let column = edit(&row, ObjectChange::InsertColumn { after: 0 });
        assert_grid(&column, &[b"AAAB", b"AAA.", b"AAAC", b"DDDE"]);
        let edge = edit(&revision, ObjectChange::InsertColumn { after: 1 });
        assert_grid(&edge, &[b"AA.B", b"AA.C", b"DD.E"]);
        let xml = edge.part(Part::Section(0)).unwrap();
        let root = edge.section_root(xml.body()).unwrap();
        let (node, _) = objects(dialect, &root).next().unwrap();
        let table = Table::read(dialect, node, 3, 4).unwrap();
        assert_eq!(table.cell(1, 2).unwrap().row_span, 2);
        let zone = node
            .walk()
            .find(|node| node.local().eq_ignore_ascii_case("cellzone"))
            .unwrap();
        assert_eq!(
            zone.number(dialect.choose("endColAddr", "EndColAddr")),
            Some(1)
        );
        let xml = column.part(Part::Section(0)).unwrap();
        let root = column.section_root(xml.body()).unwrap();
        let (node, _) = objects(dialect, &root).next().unwrap();
        let zone = node
            .walk()
            .find(|node| node.local().eq_ignore_ascii_case("cellzone"))
            .unwrap();
        assert_eq!(
            zone.number(dialect.choose("endColAddr", "EndColAddr")),
            Some(2)
        );
        assert_eq!(
            zone.number(dialect.choose("endRowAddr", "EndRowAddr")),
            Some(2)
        );
    }
}

#[test]
fn merged_table_removal_moves_surviving_anchors_into_empty_row() {
    for dialect in [Dialect::Hwpx, Dialect::Hml] {
        let layout: &[&[u8]] = &[b"AAB", b"AAB", b"CCD"];
        let xml = source(dialect, layout);
        let xml = match dialect {
            Dialect::Hml => String::from_utf8(xml)
                .unwrap()
                .replace("<ROW></ROW>", "<ROW/>")
                .into_bytes(),
            Dialect::Hwpx => {
                let zip = crate::zip::MiniZip::new(&xml).unwrap();
                let path = "Contents/section0.xml";
                let data = String::from_utf8(zip.read(path).unwrap())
                    .unwrap()
                    .replace("<hp:tr></hp:tr>", "<hp:tr/>");
                zip.rewrite(&[(path.into(), data.into_bytes())].into())
                    .unwrap()
            }
        };
        let revision = Revision::open(xml.into()).unwrap();
        let row = edit(&revision, ObjectChange::RemoveRow { row: 0 });
        assert_grid(&row, &[b"AAB", b"CCD"]);
        let column = edit(&row, ObjectChange::RemoveColumn { column: 0 });
        assert_grid(&column, &[b"AB", b"CD"]);
        let xml = column.part(Part::Section(0)).unwrap();
        let root = column.section_root(xml.body()).unwrap();
        let (node, _) = objects(dialect, &root).next().unwrap();
        let zone = node
            .walk()
            .find(|node| node.local().eq_ignore_ascii_case("cellzone"))
            .unwrap();
        assert_eq!(
            zone.number(dialect.choose("endColAddr", "EndColAddr")),
            Some(0)
        );
        assert_eq!(
            zone.number(dialect.choose("endRowAddr", "EndRowAddr")),
            Some(0)
        );
    }
}

#[test]
fn merged_table_resize_changes_only_covered_dimensions() {
    for dialect in [Dialect::Hwpx, Dialect::Hml] {
        let revision = Revision::open(source(dialect, &[b"AAB", b"AAC", b"FEE"]).into()).unwrap();
        let row = edit(
            &revision,
            ObjectChange::RowHeight {
                row: 1,
                height: 3000,
            },
        );
        let column = edit(
            &row,
            ObjectChange::ColumnWidth {
                column: 1,
                width: 4000,
            },
        );
        assert_grid(&column, &[b"AAB", b"AAC", b"FEE"]);
        let xml = column.part(Part::Section(0)).unwrap();
        let root = column.section_root(xml.body()).unwrap();
        let (node, _) = objects(dialect, &root).next().unwrap();
        let table = Table::read(dialect, node, 3, 3).unwrap();
        let measures = |row, column| {
            let cell = table.cell(row, column).unwrap();
            let width = cell.size.number(dialect.choose("width", "Width")).unwrap();
            let height = cell
                .size
                .number(dialect.choose("height", "Height"))
                .unwrap();
            (width, height)
        };
        assert_eq!(measures(0, 0), (SPANNED + 2000, SPANNED + 1000));
        assert_eq!(measures(0, 2), (TRACK, TRACK));
        assert_eq!(measures(1, 2), (TRACK, 3000));
        assert_eq!(measures(2, 0), (TRACK, TRACK));
        assert_eq!(measures(2, 1), (SPANNED + 2000, TRACK));
    }
}

#[test]
fn merged_table_grid_remains_complete_across_all_boundaries() {
    for dialect in [Dialect::Hwpx, Dialect::Hml] {
        for layout in [
            [b"AAB", b"AAC", b"DDE"],
            [b"AAA", b"BBB", b"CCC"],
            [b"ABC", b"ABC", b"ABC"],
            [b"AAA", b"AAA", b"AAA"],
        ] {
            let layout: Vec<&[u8]> = layout.iter().map(|band| band.as_slice()).collect();
            let revision = Revision::open(source(dialect, &layout).into()).unwrap();
            for vertical in [true, false] {
                for index in 0..3_u16 {
                    let (insert, remove) = if vertical {
                        (
                            ObjectChange::InsertRow { after: index },
                            ObjectChange::RemoveRow { row: index + 1 },
                        )
                    } else {
                        (
                            ObjectChange::InsertColumn { after: index },
                            ObjectChange::RemoveColumn { column: index + 1 },
                        )
                    };
                    let inserted = edit(&revision, insert);
                    let restored = edit(&inserted, remove);
                    assert_grid(&restored, &layout);
                }
            }
        }
    }
}

#[test]
fn merged_table_resize_refuses_a_track_with_no_independent_measurement() {
    for dialect in [Dialect::Hwpx, Dialect::Hml] {
        let revision = Revision::open(source(dialect, &[b"AAA", b"AAA", b"AAA"]).into()).unwrap();
        let model = revision.model().unwrap();
        let id = revision.objects().unwrap()[0].id;
        let action = ObjectChange::ColumnWidth {
            column: 1,
            width: 4100,
        };
        let Err(EditError::Write(message)) = revision.change_object(id, action, &model) else {
            panic!("expected a message explaining that the column cannot be resized separately");
        };
        assert!(message.contains("따로 크기를"));
        assert_grid(&revision, &[b"AAA", b"AAA", b"AAA"]);
    }
}

#[test]
fn cell_merge_keeps_all_paragraphs_in_reading_order_and_split_keeps_them_once() {
    for dialect in [Dialect::Hwpx, Dialect::Hml] {
        for (layout, expected) in [
            ([b"AAB", b"AAC", b"DDE"], "ABC"),
            ([b"AFB", b"GHC", b"DDE"], "AFBGHC"),
        ] {
            let layout: Vec<_> = layout.iter().map(|row| row.as_slice()).collect();
            let original = Revision::open(source(dialect, &layout).into()).unwrap();
            let merged = edit(
                &original,
                ObjectChange::MergeCells {
                    first_row: 0,
                    first_column: 0,
                    last_row: 1,
                    last_column: 2,
                },
            );
            assert_merge_geometry(&merged, expected, (2, 3), 3);
            let split = edit(&merged, ObjectChange::SplitCell { row: 1, column: 2 });
            assert_merge_geometry(&split, expected, (1, 1), 8);
            let saved = split.save().unwrap();
            let reopened = Revision::open(saved.into()).unwrap();
            assert_merge_geometry(&reopened, expected, (1, 1), 8);
            if dialect == Dialect::Hwpx {
                let before = crate::zip::MiniZip::new(original.sources()).unwrap();
                let after = crate::zip::MiniZip::new(reopened.sources()).unwrap();
                for path in ["Contents/header.xml", "Contents/section2.xml"] {
                    assert_eq!(after.read(path).unwrap(), before.read(path).unwrap());
                }
            }
        }
    }
}

fn assert_merge_geometry(revision: &Revision, expected: &str, span: (u16, u16), cells: usize) {
    let dialect = revision.dialect();
    let xml = revision.part(Part::Section(0)).unwrap();
    let root = revision.section_root(xml.body()).unwrap();
    let (node, _) = objects(dialect, &root).next().unwrap();
    let table = Table::read(dialect, node, 3, 3).unwrap();
    assert_eq!(table.cells.len(), cells);
    let first = table.cell(0, 0).unwrap();
    assert_eq!(first.node.text(), expected);
    assert_eq!((first.row_span, first.column_span), span);
    assert_eq!(table.cell(2, 0).unwrap().node.text(), "D");
    assert_eq!(table.cell(2, 2).unwrap().node.text(), "E");
    for cell in table.cells {
        assert_eq!(
            cell.node
                .number(dialect.choose("borderFillIDRef", "BorderFill")),
            Some(1)
        );
        if cell.row < 2 && (cell.row, cell.column) != (0, 0) {
            assert!(cell.node.text().is_empty());
        }
    }
}

#[test]
fn cell_merge_refuses_to_cut_through_an_existing_span() {
    for dialect in [Dialect::Hwpx, Dialect::Hml] {
        let original = Revision::open(source(dialect, &[b"AAB", b"AAC", b"DDE"]).into()).unwrap();
        let model = original.model().unwrap();
        let id = original.objects().unwrap()[0].id;
        let change = ObjectChange::MergeCells {
            first_row: 0,
            first_column: 1,
            last_row: 1,
            last_column: 2,
        };
        let Err(EditError::Write(message)) = original.change_object(id, change, &model) else {
            panic!("the selection cut through the left edge of a merged cell");
        };
        assert!(message.contains("전체가 들어가게"));
        assert_grid(&original, &[b"AAB", b"AAC", b"DDE"]);
        assert_eq!(original.save().unwrap(), original.sources());
    }
}

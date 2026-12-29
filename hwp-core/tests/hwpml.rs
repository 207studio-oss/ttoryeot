use hwp_core::{detect, parse, Fatal, Format, ParseOptions, RunItem, WarningKind};
const SOURCE: &[u8] = include_bytes!("fixtures/synthetic.hml");

#[test]
fn hwpml_opens_sections_text_styles_page_and_table() {
    let parsed = parse(SOURCE, &ParseOptions::default()).unwrap();
    assert_eq!(parsed.document.sections.len(), 2);
    assert_eq!(parsed.info.version.as_deref(), Some("2.8"));
    assert_eq!(
        parsed.info.metadata.title.as_deref(),
        Some("직접 만든 HWPML 보기 시험")
    );
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    let first = &parsed.document.sections[0];
    assert_eq!(first.page.width, 59528.0);
    assert_eq!(first.page.margin_left, 7200.0);
    assert_eq!(first.paragraphs[0].para_pr_id, 4);
    assert_eq!(first.paragraphs[0].runs[0].char_pr_id, 7);
    let title = parsed
        .document
        .char_prs
        .iter()
        .find(|pr| pr.id == 7)
        .unwrap();
    assert!(title.bold);
    assert_eq!(title.text_color, 0xff0000);
    let centered = parsed
        .document
        .para_prs
        .iter()
        .find(|pr| pr.id == 4)
        .unwrap();
    assert_eq!(centered.align, "CENTER");
    assert_eq!(centered.line_spacing, 1200.0);
    let items = &first.paragraphs[1].runs[0].items;
    assert!(items.iter().any(|item| matches!(item, RunItem::Tab)));
    assert!(items.iter().any(|item| matches!(item, RunItem::LineBreak)));
    let text = items
        .iter()
        .filter_map(|item| {
            if let RunItem::Text(text) = item {
                Some(text.as_str())
            } else {
                None
            }
        })
        .collect::<String>();
    assert!(text.contains("한글 & 영문 ABC"));
    assert!(text.contains("<보기>"));
    let RunItem::Table(table) = &first.paragraphs[3].runs[0].items[0] else {
        panic!("table");
    };
    assert_eq!((table.rows, table.cols), (1, 2));
    assert_eq!(table.cells.len(), 2);
    assert_eq!(table.cells[1].col, 1);
    assert_eq!(table.width, 30000.0);
    assert!(
        matches!(&table.cells[1].paragraphs[0].runs[0].items[0], RunItem::Text(text) if text == "오른쪽 칸")
    );
}

#[test]
fn hwpml_detects_actual_root_not_filename_or_a_nested_tag() {
    assert_eq!(
        detect(b"<HWPML><BODY><SECTION/></BODY></HWPML>"),
        Format::Hwpml
    );
    assert_eq!(detect(b"<!-- test --><HWPML/>"), Format::Hwpml);
    assert_eq!(
        detect(b"<?xml version=\"1.0\"?><root><HWPML/></root>"),
        Format::Unknown
    );
    assert_eq!(
        detect(b"<?xml version=\"1.0\"?><!-- <HWPML/> --><root/>"),
        Format::Unknown
    );
    for little in [true, false] {
        let mut encoded = if little {
            vec![0xff, 0xfe]
        } else {
            vec![0xfe, 0xff]
        };
        for unit in std::str::from_utf8(SOURCE)
            .unwrap()
            .replace("encoding=\"UTF-8\"", "encoding=\"UTF-16\"")
            .encode_utf16()
        {
            encoded.extend(if little {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            });
        }
        assert_eq!(detect(&encoded), Format::Hwpml);
        let parsed = parse(&encoded, &ParseOptions::default()).unwrap();
        assert_eq!(
            parsed.document,
            parse(SOURCE, &ParseOptions::default()).unwrap().document
        );
    }
}

#[test]
fn hwpml_unsupported_graphics_are_visible_and_warned() {
    let xml = std::str::from_utf8(SOURCE).unwrap().replace(
        "<CHAR>기본 문단</CHAR>",
        "<CHAR>기본 문단</CHAR><OLE/><UNKNOWNOBJ/>",
    );
    let parsed = parse(xml.as_bytes(), &ParseOptions::default()).unwrap();
    assert_eq!(
        parsed
            .warnings
            .iter()
            .filter(|warning| warning.kind == WarningKind::UnsupportedObject)
            .count(),
        2
    );
    let items = &parsed.document.sections[0].paragraphs[2].runs[0].items;
    assert_eq!(
        items
            .iter()
            .filter(|item| matches!(item, RunItem::Text(text) if text.contains("개체 표시 생략")))
            .count(),
        2
    );
}

#[test]
fn hwpml_nested_section_settings_do_not_override_outer_page_size() {
    let xml = br#"<HWPML Version="2.91"><BODY><SECTION><P><TEXT>
      <SECDEF><PAGEDEF Width="59528" Height="84188"/></SECDEF>
      <TABLE RowCount="1" ColCount="1"><ROW><CELL><PARALIST><P><TEXT>
        <SECDEF><PAGEDEF Width="20000" Height="30000"/></SECDEF>
        <CHAR>Table cell</CHAR>
      </TEXT></P></PARALIST></CELL></ROW></TABLE>
    </TEXT></P></SECTION></BODY></HWPML>"#;
    let parsed = parse(xml, &ParseOptions::default()).unwrap();
    let page = &parsed.document.sections[0].page;

    assert_eq!((page.width, page.height), (59528.0, 84188.0));
}

#[test]
fn hwpml_column_count_stays_within_the_hwp_column_range() {
    for (count, expected) in [(1, 1), (2, 2), (255, 255), (256, 255)] {
        let xml = format!(
            r#"<HWPML Version="2.91"><BODY><SECTION><P><TEXT>
              <COLDEF Count="{count}"/>
            </TEXT></P></SECTION></BODY></HWPML>"#
        );
        let parsed = parse(xml.as_bytes(), &ParseOptions::default()).unwrap();
        let section = &parsed.document.sections[0];

        assert_eq!(section.columns, expected);
        assert_eq!(
            section.paragraphs[0].columns.as_ref().unwrap().count,
            expected
        );
    }
}

#[test]
fn hwpml_font_keys_margins_and_cell_inheritance_match_model_conventions() {
    let parsed = parse(SOURCE, &ParseOptions::default()).unwrap();
    assert!(parsed.document.font_faces.contains_key("hangul"));
    assert!(parsed.document.font_faces.contains_key("latin"));
    assert_eq!(parsed.document.char_prs[0].font_ref.get("hangul"), Some(&0));
    assert_eq!(
        parsed.document.para_prs[0].next, 300.0,
        "PARAMARGIN is in half HWPUNIT"
    );
    let RunItem::Table(table) = &parsed.document.sections[0].paragraphs[3].runs[0].items[0] else {
        panic!("expected table");
    };
    assert_eq!(table.cells[0].margins.left, 200.0, "inherits INSIDEMARGIN");
    assert_eq!(table.cells[0].margins.top, 200.0, "inherits INSIDEMARGIN");
}

#[test]
fn hwpml_parses_coldef_picture_equation_shapes_and_squeeze_cells() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<HWPML Version="2.91" SubVersion="10.0.0.0">
  <HEAD>
    <MAPPINGTABLE>
      <BINDATALIST Count="1"><BINITEM BinData="1" Format="png" Type="Embedding"/></BINDATALIST>
      <FACENAMELIST><FONTFACE Lang="Hangul"><FONT Id="0" Name="굴림" Type="ttf"/></FONTFACE></FACENAMELIST>
      <CHARSHAPELIST><CHARSHAPE Id="0" Height="1000" TextColor="0"><FONTID Hangul="0"/></CHARSHAPE></CHARSHAPELIST>
      <PARASHAPELIST><PARASHAPE Id="0" Align="Center" BreakNonLatinWord="true"><PARAMARGIN Indent="-2000" Left="0" Right="0" Prev="0" Next="0" LineSpacing="160" LineSpacingType="Percent"/></PARASHAPE></PARASHAPELIST>
      <BORDERFILLLIST><BORDERFILL Id="1"><LEFTBORDER Type="Solid" Width="0.12mm"/><RIGHTBORDER Type="Solid" Width="0.12mm"/><TOPBORDER Type="Solid" Width="0.12mm"/><BOTTOMBORDER Type="Solid" Width="0.12mm"/></BORDERFILL></BORDERFILLLIST>
    </MAPPINGTABLE>
  </HEAD>
  <BODY>
    <SECTION Id="0">
      <P ParaShape="0"><TEXT CharShape="0">
        <SECDEF><PAGEDEF Width="59528" Height="84188" Landscape="0"/><PAGEBORDERFILL Type="Both" BorferFill="1"/></SECDEF>
        <COLDEF Count="1" Layout="Left" SameGap="0" SameSize="true" Type="Newspaper"/>
        <PICTURE><SHAPEOBJECT ZOrder="1"><SIZE Width="2000" Height="1000"/><POSITION TreatAsChar="true"/></SHAPEOBJECT><IMAGE BinItem="1"/></PICTURE>
        <EQUATION BaseLine="66" BaseUnit="1200" TextColor="0"><SHAPEOBJECT ZOrder="2"><SIZE Width="1800" Height="2000"/><POSITION TreatAsChar="true"/></SHAPEOBJECT><SCRIPT>{1} over {2}</SCRIPT></EQUATION>
        <RECTANGLE Ratio="20"><SHAPEOBJECT ZOrder="3"><SIZE Width="1996" Height="902"/><POSITION TreatAsChar="true"/></SHAPEOBJECT><DRAWINGOBJECT><LINESHAPE Style="Solid" Width="43"/><DRAWTEXT><TEXTMARGIN Left="0" Right="0" Top="100" Bottom="0"/><PARALIST VertAlign="Center"><P ParaShape="0"><TEXT CharShape="0"><CHAR>1</CHAR></TEXT></P></PARALIST></DRAWTEXT></DRAWINGOBJECT></RECTANGLE>
        <CONTAINER><SHAPEOBJECT ZOrder="4"><SIZE Width="5000" Height="3000"/><POSITION TreatAsChar="true"/></SHAPEOBJECT><SHAPECOMPONENT CurWidth="5000" CurHeight="3000" OriWidth="5000" OriHeight="3000" XPos="0" YPos="0"/><LINE StartX="0" StartY="0" EndX="5000" EndY="3000"><DRAWINGOBJECT><SHAPECOMPONENT CurWidth="5000" CurHeight="3000" OriWidth="5000" OriHeight="3000" XPos="0" YPos="0"/><LINESHAPE Style="Solid" Width="33" Color="255"/></DRAWINGOBJECT></LINE><POLYGON><DRAWINGOBJECT><SHAPECOMPONENT CurWidth="1000" CurHeight="1000" OriWidth="1000" OriHeight="1000" XPos="0" YPos="0"/><LINESHAPE Style="Solid" Width="33"/></DRAWINGOBJECT><POINT X="0" Y="0"/><POINT X="1000" Y="0"/><POINT X="500" Y="1000"/></POLYGON></CONTAINER>
        <TABLE RowCount="1" ColCount="1" BorderFill="1"><SHAPEOBJECT TextWrap="TopAndBottom"><SIZE Width="5000" Height="1000"/><POSITION TreatAsChar="false" VertRelTo="Para" HorzRelTo="Column" FlowWithText="true"/></SHAPEOBJECT><INSIDEMARGIN Left="100" Right="100" Top="50" Bottom="50"/><CELLZONELIST Count="1"><CELLZONE BorderFill="1" StartColAddr="0" EndColAddr="0" StartRowAddr="0" EndRowAddr="0"/></CELLZONELIST><ROW><CELL ColAddr="0" RowAddr="0" Width="5000" Height="1000" BorderFill="1" HasMargin="false"><PARALIST LineWrap="Squeeze" VertAlign="Center"><P ParaShape="0"><TEXT CharShape="0"><CHAR>번호</CHAR></TEXT></P></PARALIST></CELL></ROW></TABLE>
      </TEXT></P>
    </SECTION>
  </BODY>
  <TAIL><BINDATASTORAGE><BINDATA Encoding="Base64" Compress="false" Id="1" Size="4">AQIDBA==</BINDATA></BINDATASTORAGE></TAIL>
</HWPML>"#;
    let parsed = parse(xml.as_bytes(), &ParseOptions::default()).unwrap();
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    assert_eq!(parsed.document.bins.len(), 1);
    assert_eq!(parsed.document.bins[0].id, "1");
    assert_eq!(&*parsed.document.bins[0].data, &[1, 2, 3, 4]);
    assert_eq!(parsed.document.para_prs[0].indent, -1000.0);
    assert_eq!(
        parsed.document.para_prs[0].break_non_latin_word,
        "KEEP_WORD"
    );
    let section = &parsed.document.sections[0];
    let zone = section.paragraphs[0].runs[0]
        .items
        .iter()
        .find_map(|i| match i {
            RunItem::Table(t) => t.cell_zones.first(),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        (zone.start_row, zone.end_col, zone.border_fill_id),
        (0, 0, 1)
    );
    assert_eq!(section.page_border_fills.len(), 1);
    assert_eq!(section.page_border_fills[0].border_fill_id, 1);
    let items = &section.paragraphs[0].runs[0].items;
    assert!(items
        .iter()
        .any(|i| matches!(i, RunItem::Picture(p) if p.binary_id == "1")));
    assert!(items.iter().any(|i| matches!(i, RunItem::Shape(s) if s.kind == "equation" && s.equation.as_ref().is_some_and(|e| e.script == "{1} over {2}"))));
    assert!(items
        .iter()
        .any(|i| matches!(i, RunItem::Shape(s) if s.kind == "rect" && !s.paragraphs.is_empty())));
    assert!(items
        .iter()
        .any(|i| matches!(i, RunItem::Shape(s) if s.kind == "container" && s.children.len() == 2)));
    let RunItem::Table(table) = items.last().unwrap() else {
        panic!("expected table");
    };
    assert_eq!(table.pos.text_wrap, "TOP_AND_BOTTOM");
    assert_eq!(table.cells[0].line_wrap, "SQUEEZE");
    assert_eq!(table.cells[0].margins.left, 100.0);
}

#[test]
fn hwpml_rejects_malformed_xml_and_bounds_adversarial_properties() {
    assert!(matches!(
        parse(b"<HWPML><BODY>", &ParseOptions::default()),
        Err(Fatal::CorruptDocument(_))
    ));
    assert!(matches!(
        parse(b"<HWPML/>", &ParseOptions::default()),
        Err(Fatal::NoReadableSection)
    ));
    let xml = std::str::from_utf8(SOURCE)
        .unwrap()
        .replace("Id=\"7\"", "Id=\"2147483647\"")
        .replace("RowCount=\"1\"", "RowCount=\"2147483647\"");
    let parsed = parse(xml.as_bytes(), &ParseOptions::default()).unwrap();
    assert!(parsed.document.char_prs.len() < 4096);
    assert!(parsed.warnings.len() >= 2);
    let options = ParseOptions {
        max_depth: 0,
        ..ParseOptions::default()
    };
    let limited = parse(SOURCE, &options).unwrap();
    assert!(limited
        .warnings
        .iter()
        .any(|warning| warning.detail.contains("depth limit")));
}

#[test]
fn hwpml_rejects_an_unbounded_number_of_small_elements_before_dom_allocation() {
    let xml = format!(
        "<HWPML><BODY><SECTION>{}</SECTION></BODY></HWPML>",
        "<P/>".repeat(100_001)
    );
    assert!(matches!(
        parse(xml.as_bytes(), &ParseOptions::default()),
        Err(Fatal::CorruptDocument(_))
    ));
    let trailing = "<HWPML><BODY><SECTION/></BODY></HWPML>trailing";
    assert!(matches!(
        parse(trailing.as_bytes(), &ParseOptions::default()),
        Err(Fatal::CorruptDocument(_))
    ));
}

#[test]
fn hwpml_landscape_and_explicit_paragraph_page_break_are_preserved() {
    let xml = std::str::from_utf8(SOURCE)
        .unwrap()
        .replace("Landscape=\"0\"", "Landscape=\"1\"")
        .replace(
            "<P ParaShape=\"4\">",
            "<P ParaShape=\"4\" PageBreak=\"true\">",
        );
    let parsed = parse(xml.as_bytes(), &ParseOptions::default()).unwrap();
    let section = &parsed.document.sections[0];
    assert!(section.page.landscape);
    assert_eq!(
        (section.page.width, section.page.height),
        (84188.0, 59528.0)
    );
    assert!(section.paragraphs[0].page_break);
}

#[test]
fn hwpml_rejects_excessive_attributes_and_unrepresentable_geometry() {
    let xml = format!(
        "<HWPML><BODY><SECTION>{}</SECTION></BODY></HWPML>",
        "<P A='1' B='2' C='3' D='4' E='5'/>".repeat(40_001)
    );
    assert!(matches!(
        parse(xml.as_bytes(), &ParseOptions::default()),
        Err(Fatal::CorruptDocument(_))
    ));
    let xml = std::str::from_utf8(SOURCE)
        .unwrap()
        .replace("Height=\"1200\"", "Height=\"1e308\"");
    assert!(matches!(
        parse(xml.as_bytes(), &ParseOptions::default()),
        Err(Fatal::CorruptDocument(_))
    ));
}

#[test]
fn hwpml_geometry_bounds_also_cover_whitespace_language_ratios_and_mm_borders() {
    let original = std::str::from_utf8(SOURCE).unwrap();
    for xml in [
        original.replace("Height=\"1200\"", "Height=\" 1e308 \""),
        original.replace("<BOLD/>", "<BOLD/><RATIO Hangul=\"1e308\"/>"),
        original.replace("Width=\"0.12mm\"", "Width=\"1e308mm\""),
    ] {
        assert!(matches!(
            parse(xml.as_bytes(), &ParseOptions::default()),
            Err(Fatal::CorruptDocument(_))
        ));
    }
}

#[test]
fn hwpml_bounds_diagnostics_for_many_distinct_unsupported_objects() {
    let objects = (0..1000)
        .map(|index| format!("<UNKNOWN{index}/>"))
        .collect::<String>();
    let xml =
        format!("<HWPML><BODY><SECTION><P><TEXT>{objects}</TEXT></P></SECTION></BODY></HWPML>");
    let parsed = parse(xml.as_bytes(), &ParseOptions::default()).unwrap();
    assert_eq!(parsed.warnings.len(), 129);
    assert!(parsed
        .warnings
        .last()
        .unwrap()
        .detail
        .contains("additional unsupported"));
}

#[test]
fn hwpml_unknown_font_languages_cannot_allocate_unbounded_sparse_vectors() {
    let faces = (0..1000)
        .map(|index| format!("<FONTFACE Lang='X{index}'><FONT Id='4095' Name='x'/></FONTFACE>"))
        .collect::<String>();
    let xml = format!("<HWPML><HEAD><MAPPINGTABLE><FONTFACELIST>{faces}</FONTFACELIST></MAPPINGTABLE></HEAD><BODY><SECTION/></BODY></HWPML>");
    let parsed = parse(xml.as_bytes(), &ParseOptions::default()).unwrap();
    assert!(parsed.document.font_faces.is_empty());
    assert_eq!(parsed.warnings.len(), 1);
}

#[test]
fn hwpml_preserves_group_connector_paint_and_fallback_frame() {
    let xml = br#"<HWPML Version="2.91"><BODY><SECTION><P><TEXT><CONTAINER>
<RECTANGLE Ratio="20"><DRAWINGOBJECT><SHAPECOMPONENT OriWidth="50" OriHeight="30" CurHeight="40" XPos="8" YPos="9"/>
<FILLBRUSH><WINDOWBRUSH FaceColor="255" Alpha="51"/></FILLBRUSH></DRAWINGOBJECT></RECTANGLE>
<CONNECTLINE Type="4" StartSubjectID="7" EndSubjectIndex="2" StartX="0" StartY="60" EndX="80" EndY="0">
<DRAWINGOBJECT><SHAPECOMPONENT OriWidth="80" OriHeight="60"><RENDERINGINFO><TRANSMATRIX E3="10" E6="25"/></RENDERINGINFO></SHAPECOMPONENT>
<LINESHAPE HeadStyle="EmptyDiamond" TailStyle="Arrow" TailSize="SmallSmall"/></DRAWINGOBJECT>
<CONTROLPOINT X="20" Y="60" Type="5"/></CONNECTLINE>
</CONTAINER></TEXT></P></SECTION></BODY></HWPML>"#;
    let doc = parse(xml, &ParseOptions::default()).unwrap().document;
    let RunItem::Shape(group) = &doc.sections[0].paragraphs[0].runs[0].items[0] else {
        panic!("container")
    };
    assert_eq!(group.children[0].frame, [[8.0, 9.0], [50.0, 40.0]]);
    let RunItem::Shape(rect) = &*group.children[0].item else {
        panic!("rect")
    };
    assert_eq!(
        (rect.round_ratio, rect.fill_color, rect.fill_alpha),
        (20.0, Some(0xff0000), 0.8)
    );
    let RunItem::Shape(line) = &*group.children[1].item else {
        panic!("connector")
    };
    assert_eq!(line.points, [[0.0, 60.0], [80.0, 0.0]]);
    assert!(!line.arrow_start.as_ref().unwrap().fill);
    assert!(line.arrow_end.as_ref().unwrap().fill);
    let route = line.connector.as_ref().unwrap();
    assert_eq!(route.kind, "STROKE_ONEWAY");
    assert_eq!(
        (route.start_subject_id, route.end_subject_idx),
        (Some(7), Some(2))
    );
    assert_eq!(route.control_points[0].point, [20.0, 60.0]);
    assert_eq!(route.control_points[0].point_type, 5);
}

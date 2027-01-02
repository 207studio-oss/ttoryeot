use super::{dom, font_faces, parse, parse_section, NoteCounters};
use hwp_model::{
    Cell, Document, Note, ParseOptions, Parsed, RunItem, Section, Warning, WarningKind,
};

fn read(xml: &str) -> Parsed {
    parse(xml.as_bytes(), &ParseOptions::default()).expect("HWPML")
}

fn document(mapping: &str, sections: &[&str], tail: &str) -> Parsed {
    let sections: String = sections
        .iter()
        .map(|section| format!("<SECTION>{section}</SECTION>"))
        .collect();
    read(&format!(
        "<HWPML><HEAD><MAPPINGTABLE>{mapping}</MAPPINGTABLE></HEAD><BODY>{sections}</BODY><TAIL>{tail}</TAIL></HWPML>"
    ))
}

fn body(text: &str) -> Parsed {
    document("", &[&format!("<P><TEXT>{text}</TEXT></P>")], "")
}

fn items(section: &Section) -> Vec<&RunItem> {
    section
        .paragraphs
        .iter()
        .flat_map(|paragraph| &paragraph.runs)
        .flat_map(|run| &run.items)
        .collect()
}

fn first_items(parsed: &Parsed) -> Vec<&RunItem> {
    items(&parsed.document.sections[0])
}

fn visible(items: &[&RunItem]) -> String {
    items
        .iter()
        .filter_map(|item| match item {
            RunItem::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn notes(document: &Document) -> Vec<&Note> {
    document
        .sections
        .iter()
        .flat_map(items)
        .filter_map(|item| match item {
            RunItem::Note(note) => Some(note.as_ref()),
            _ => None,
        })
        .collect()
}

fn warned(warnings: &[Warning], needle: &str) -> bool {
    warnings.iter().any(|warning| {
        warning.kind == WarningKind::UnsupportedObject && warning.detail.contains(needle)
    })
}

#[test]
fn wrapped_negative_offsets_survive_preflight_and_decode() {
    let parsed = body(
        r#"<RECTANGLE><SHAPEOBJECT><POSITION VertOffset="4294967093" HorzOffset="-7"/></SHAPEOBJECT></RECTANGLE>"#,
    );
    let RunItem::Shape(shape) = first_items(&parsed)[0] else {
        panic!("shape");
    };
    assert_eq!(shape.pos.vert_offset, -203.0);
    assert_eq!(shape.pos.horz_offset, -7.0);
    for value in ["10000001", "NaN", "1e300", "4000000000000"] {
        let xml = format!(
            r#"<HWPML><BODY><SECTION><POSITION VertOffset="{value}"/></SECTION></BODY></HWPML>"#
        );
        assert!(
            parse(xml.as_bytes(), &ParseOptions::default()).is_err(),
            "{value}"
        );
    }
}

#[test]
fn auto_and_new_numbers_read_number_and_number_type() {
    let parsed = body(concat!(
        r#"<NEWNUM Number="5" NumberType="Page"/>"#,
        r#"<NEWNUM Number="9" NumberType="Footnote"/>"#,
        r#"<AUTONUM Number="3" NumberType="Page"/>"#,
        r#"<AUTONUM NumberType="TotalPage"/>"#,
        r#"<AUTONUM NumberType="Footnote"/>"#,
        r#"<AUTONUM NumberType="Endnote"/>"#,
        r#"<AUTONUM Number="3" NumberType="Figure"><AUTONUMFORMAT Type="RomanCapital" PrefixChar="(" SuffixChar=")"/></AUTONUM>"#,
        r#"<AUTONUM Number="4" NumberType="Table"><AUTONUMFORMAT SuffixChar=""/></AUTONUM>"#,
        r#"<AUTONUM Number="2" NumberType="Equation"/>"#,
    ));
    let auto = |kind: &str| RunItem::AutoNum(kind.into());
    let text = |text: &str| RunItem::Text(text.into());
    let expected = [
        RunItem::NewNum(5),
        auto("PAGE"),
        auto("TOTAL_PAGE"),
        auto("FOOTNOTE"),
        auto("ENDNOTE"),
        text("(III)"),
        text("4"),
        text("2"),
    ];
    assert_eq!(first_items(&parsed), expected.iter().collect::<Vec<_>>());
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
}

#[test]
fn notes_use_their_own_auto_number_or_separate_document_counters() {
    let plain = |tag: &str| {
        format!("<{tag}><PARALIST><P><TEXT><CHAR>n</CHAR></TEXT></P></PARALIST></{tag}>")
    };
    let own = r#"<FOOTNOTE><PARALIST><P><TEXT><AUTONUM Number="7" NumberType="Footnote"><AUTONUMFORMAT Type="LatinSmall" PrefixChar="[" SuffixChar="]"/></AUTONUM></TEXT></P></PARALIST></FOOTNOTE>"#;
    let first = format!(
        "<P><TEXT>{}{}{}</TEXT></P>",
        plain("FOOTNOTE"),
        plain("ENDNOTE"),
        plain("FOOTNOTE")
    );
    let second = format!(
        "<P><TEXT>{}{own}{}{}</TEXT></P>",
        plain("FOOTNOTE"),
        plain("FOOTNOTE"),
        plain("ENDNOTE")
    );
    let parsed = document("", &[&first, &second], "");
    let notes = notes(&parsed.document);
    let numbers: Vec<_> = notes.iter().map(|n| (n.endnote, n.number)).collect();
    assert_eq!(
        numbers,
        [
            (false, 1),
            (true, 1),
            (false, 2),
            (false, 3),
            (false, 7),
            (false, 8),
            (true, 2)
        ]
    );
    assert_eq!(
        notes.iter().map(|n| n.seq).collect::<Vec<_>>(),
        [1, 2, 3, 4, 5, 6, 7]
    );
    assert_eq!((notes[4].format, notes[4].prefix.as_str()), (5, "["));
    assert_eq!(notes[4].suffix, "]");
    assert_eq!((notes[0].format, notes[0].suffix.as_str()), (0, ""));
}

#[test]
fn note_numbering_restarts_on_section_and_treats_on_page_as_continuous() {
    let section =
        |rules: &str| format!("<P><TEXT><SECDEF>{rules}</SECDEF><FOOTNOTE/><ENDNOTE/></TEXT></P>");
    let plain = section("");
    let restart = section(
        r#"<FOOTNOTESHAPE><AUTONUMFORMAT Type="CircledDigit"/><NOTENUMBERING Type="OnSection" NewNumber="10"/></FOOTNOTESHAPE><ENDNOTESHAPE><AUTONUMFORMAT Type="RomanSmall" SuffixChar="."/><NOTENUMBERING Type="OnSection"/></ENDNOTESHAPE>"#,
    );
    let paged = section(r#"<FOOTNOTESHAPE><NOTENUMBERING Type="OnPage"/></FOOTNOTESHAPE>"#);
    let parsed = document("", &[&plain, &restart, &paged], "");
    let notes = notes(&parsed.document);
    assert_eq!(
        notes.iter().map(|n| n.number).collect::<Vec<_>>(),
        [1, 1, 10, 1, 11, 2]
    );
    assert_eq!((notes[2].format, notes[2].suffix.as_str()), (1, ")"));
    assert_eq!((notes[3].format, notes[3].suffix.as_str()), (3, "."));
    assert!(warned(
        &parsed.warnings,
        "OnPage note numbering (treated as Continuous)"
    ));
}

#[test]
fn columns_and_note_line_lengths_use_spec_vocabulary() {
    let section = |length: &str| {
        let parsed = body(&format!(
            r#"<SECDEF><PAGEDEF Width="50000"><PAGEMARGIN Left="4000" Right="4000"/></PAGEDEF><FOOTNOTESHAPE><NOTELINE Length="{length}" Type="DashDot" Width="0.4mm"/></FOOTNOTESHAPE></SECDEF><COLDEF Count="2" SameSize="true" SameGap="1000"><COLUMNLINE Width="0.7mm" Color="255"/></COLDEF>"#
        ));
        parsed.document.sections[0].clone()
    };
    let mm = 7200.0 / 25.4;
    for (length, expected) in [
        ("5cm", 50.0 * mm),
        ("2cm", 20.0 * mm),
        ("Column", 20500.0),
        ("Column/3", 20500.0 / 3.0),
        ("1234", 1234.0),
    ] {
        let shape = section(length).footnote_shape;
        assert!((shape.line_length - expected).abs() < 1e-6, "{length}");
        assert_eq!((shape.line_type, shape.line_width), (4, 0.4));
    }
    let none = section("0").footnote_shape;
    assert_eq!((none.line_type, none.line_length), (0, 0.0));
    let columns = section("0").paragraphs[0].columns.clone().expect("columns");
    assert_eq!(
        (columns.line_type.as_str(), columns.line_width),
        ("SOLID", 0.7)
    );
    assert_eq!(columns.line_color, 0xff0000);
    let unequal = body(
        r#"<COLDEF Count="2" SameSize="false"><COLUMNTABLE><COLUMN Width="100" Gap="5"/><COLUMN Width="300"/></COLUMNTABLE></COLDEF>"#,
    );
    let columns = unequal.document.sections[0].paragraphs[0]
        .columns
        .as_ref()
        .expect("columns");
    assert_eq!(columns.widths, [100.0, 300.0]);
    assert_eq!(columns.gap, 5.0);
}

#[test]
fn invisible_marks_add_no_placeholder_and_hidden_comments_stay_hidden() {
    let parsed = body(concat!(
        r#"<CHAR>a<MARKPENBEGIN Color="65535"/>word<TAB/><MARKPENEND/></CHAR>"#,
        r#"<INDEXMARK><KEYFIRST>key</KEYFIRST></INDEXMARK>"#,
        r#"<HIDDENCOMMENT><PARALIST><P><TEXT><CHAR>private</CHAR></TEXT></P></PARALIST></HIDDENCOMMENT>"#,
        r#"<CHAR>b</CHAR>"#,
    ));
    let items = first_items(&parsed);
    assert_eq!(visible(&items), "awordb");
    assert!(items.contains(&&RunItem::Control("INDEXMARK".into())));
    assert!(items.contains(&&RunItem::Control("HIDDENCOMMENT".into())));
    let markpens = &parsed.document.sections[0].paragraphs[0].markpens;
    assert_eq!(markpens.len(), 1);
    assert_eq!(
        (markpens[0].start, markpens[0].end, markpens[0].color),
        (1, 13, 0xffff00)
    );
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    let visible_object = body("<OLE/>");
    assert_eq!(visible(&first_items(&visible_object)), "[개체 표시 생략]");
    assert!(warned(&visible_object.warnings, "OLE"));
    let unbalanced = body(r#"<CHAR><MARKPENBEGIN Color="1"/>x</CHAR>"#);
    assert!(warned(&unbalanced.warnings, "unbalanced MARKPEN"));
}

#[test]
fn dropped_shapes_warn_inside_containers_and_beyond_the_depth_limit() {
    let parsed = body("<CONTAINER><SHAPEOBJECT/><OLE/></CONTAINER>");
    assert!(warned(&parsed.warnings, "OLE"));
    assert!(!warned(&parsed.warnings, "SHAPEOBJECT"));
    for nested in ["<RECTANGLE/>", "<CONTAINER/>"] {
        let xml = format!(
            "<HWPML><BODY><SECTION><P><TEXT><CONTAINER>{nested}</CONTAINER></TEXT></P></SECTION></BODY></HWPML>"
        );
        let options = ParseOptions {
            max_depth: 1,
            ..ParseOptions::default()
        };
        let parsed = parse(xml.as_bytes(), &options).expect("HWPML");
        assert!(warned(&parsed.warnings, "shape depth limit"), "{nested}");
    }
}

#[test]
fn master_pages_are_kept_and_unapplied_section_settings_warn() {
    let parsed = body(concat!(
        r#"<SECDEF><STARTNUMBER PageStartsOn="Both" Page="0"/><HIDE Header="false"/>"#,
        r#"<MASTERPAGE Type="Odd"><PARALIST><P><TEXT><CHAR>master</CHAR></TEXT></P></PARALIST></MASTERPAGE>"#,
        r#"<MASTERPAGE><PARALIST><P/></PARALIST></MASTERPAGE></SECDEF>"#,
    ));
    let masters = &parsed.document.sections[0].master_pages;
    assert_eq!(
        masters
            .iter()
            .map(|m| m.applies.as_str())
            .collect::<Vec<_>>(),
        ["ODD", "BOTH"]
    );
    assert_eq!(
        masters[0].paragraphs[0].runs[0].items,
        [RunItem::Text("master".into())]
    );
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    let parsed = body(
        r#"<SECDEF><EXT_MASTERPAGE/><STARTNUMBER Figure="2"/><HIDE PageNumPos="true"/></SECDEF>"#,
    );
    for name in ["EXT_MASTERPAGE", "STARTNUMBER", "HIDE"] {
        assert!(warned(&parsed.warnings, name), "{name}");
    }
}

#[test]
fn omitted_header_attributes_take_spec_defaults() {
    let parsed = document(
        concat!(
            r#"<CHARSHAPELIST><CHARSHAPE Id="0"><OUTLINE/></CHARSHAPE></CHARSHAPELIST>"#,
            r#"<NUMBERINGLIST><NUMBERING Id="1"><PARAHEAD/></NUMBERING></NUMBERINGLIST>"#,
            r#"<BULLETLIST><BULLET Id="1"><PARAHEAD/></BULLET></BULLETLIST>"#,
            r#"<PARASHAPELIST><PARASHAPE Id="0"/></PARASHAPELIST>"#,
        ),
        &["<P/>"],
        r#"<BINDATASTORAGE><BINDATA Id="1">8/AEAA==</BINDATA></BINDATASTORAGE>"#,
    );
    let document = &parsed.document;
    assert!(document.char_prs[0].outline);
    for head in [
        &document.numberings[0].heads[0].para,
        &document.bullets[0].para,
    ] {
        assert!(head.auto_indent && head.use_inst_width);
    }
    assert_eq!(document.para_prs[0].break_non_latin_word, "KEEP_WORD");
    assert_eq!(*document.bins[0].data, b"HI");
}

#[test]
fn omitted_body_attributes_take_spec_defaults() {
    let parsed = body(concat!(
        r#"<COLDEF Count="2"/><PAGENUM/>"#,
        r#"<CURVE><SEGMENT X2="1"/></CURVE>"#,
        r#"<RECTANGLE><DRAWINGOBJECT><FILLBRUSH><IMAGEBRUSH><IMAGE BinItem="1"/></IMAGEBRUSH></FILLBRUSH></DRAWINGOBJECT></RECTANGLE>"#,
        r#"<TABLE RowCount="1" ColCount="1"><INSIDEMARGIN Left="200"/><ROW><CELL ColAddr="0" RowAddr="0"><CELLMARGIN Left="900"/></CELL></ROW></TABLE>"#,
    ));
    let columns = parsed.document.sections[0].paragraphs[0]
        .columns
        .as_ref()
        .expect("columns");
    assert!(!columns.same_width);
    assert_eq!(columns.gap, 0.0);
    let items = first_items(&parsed);
    assert!(matches!(items[0], RunItem::PageNum { pos, .. } if pos == "TOP_LEFT"));
    let RunItem::Shape(curve) = items[1] else {
        panic!("curve");
    };
    assert_eq!(curve.segment_types, ["CURVE"]);
    let RunItem::Shape(rect) = items[2] else {
        panic!("rectangle");
    };
    assert_eq!(rect.image_fill.as_ref().expect("image").mode, "TILE");
    let RunItem::Table(table) = items[3] else {
        panic!("table");
    };
    let cells = &table.cells;
    assert!(matches!(
        cells.as_slice(),
        [Cell { has_margin: false, margins, .. }] if margins.left == 200.0
    ));
}

#[test]
fn font_faces_finds_both_list_names_in_document_order() {
    let mapping = dom::parse_hml(
        concat!(
            r#"<MAPPINGTABLE><FACENAMELIST><FONTFACE Lang="Hangul"/></FACENAMELIST>"#,
            r#"<FONTFACELIST><FONTFACE Lang="Latin"/></FONTFACELIST></MAPPINGTABLE>"#,
        )
        .as_bytes(),
    )
    .expect("mapping");
    let faces = font_faces(&mapping);
    assert_eq!(faces.len(), 2);
    assert_eq!(faces[0].attr("Lang"), Some("Hangul"));
    assert_eq!(faces[1].attr("Lang"), Some("Latin"));
}

#[test]
fn definitions_keep_only_declared_records_in_the_supported_id_range() {
    let pair = |tag: &str| format!(r#"<{tag}LIST><{tag} Id="4"/><{tag} Id="0"/></{tag}LIST>"#);
    let tags = [
        "CHARSHAPE",
        "PARASHAPE",
        "TABDEF",
        "NUMBERING",
        "BULLET",
        "BORDERFILL",
        "STYLE",
    ];
    let mapping: String = tags.iter().map(|tag| pair(tag)).collect::<String>()
        + r#"<FACENAMELIST><FONTFACE Lang="Hangul"><FONT Id="4"/><FONT Id="0"/></FONTFACE></FACENAMELIST>"#;
    let parsed = document(&mapping, &["<P/>"], "");
    let d = &parsed.document;
    let ids = [
        d.char_prs.iter().map(|v| v.id).collect::<Vec<_>>(),
        d.para_prs.iter().map(|v| v.id).collect(),
        d.tab_prs.iter().map(|v| v.id).collect(),
        d.numberings.iter().map(|v| v.id).collect(),
        d.bullets.iter().map(|v| v.id).collect(),
        d.border_fills.iter().map(|v| v.id).collect(),
        d.styles.iter().map(|v| v.id).collect(),
        d.font_faces["hangul"].iter().map(|v| v.id).collect(),
    ];
    for declared in ids {
        assert_eq!(declared, [0, 4]);
    }
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    for hostile in [r#"Id="4294967295""#, r#"Id="-1""#, r#"Id="4096""#, ""] {
        let parsed = document(
            &format!(
                r#"<STYLELIST><STYLE Id="0" EngName="Normal"/><STYLE {hostile} EngName="hostile"/></STYLELIST>"#
            ),
            &["<P/>"],
            "",
        );
        assert_eq!(parsed.document.styles.len(), 1, "{hostile}");
        assert_eq!(parsed.document.styles[0].eng_name, "Normal");
        assert!(warned(&parsed.warnings, "definition without an ID"));
    }
}

#[test]
fn inflation_bombs_spend_one_budget_and_stop_the_storage_walk() {
    use flate2::{write::DeflateEncoder, Compression};
    use std::io::Write;
    let encode = |bytes: &[u8]| {
        const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        bytes
            .chunks(3)
            .map(|chunk| {
                let mut block = [0u8; 4];
                block[1..1 + chunk.len()].copy_from_slice(chunk);
                let value = u32::from_be_bytes(block);
                (0..4)
                    .map(|index| {
                        if index <= chunk.len() {
                            TABLE[(value >> (18 - 6 * index) & 63) as usize] as char
                        } else {
                            '='
                        }
                    })
                    .collect::<String>()
            })
            .collect::<String>()
    };
    let deflate = |size: usize| {
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(&vec![0; size]).expect("deflate");
        encode(&encoder.finish().expect("deflate"))
    };
    let small = format!(r#"<BINDATA Id="9">{}</BINDATA>"#, deflate(16));
    let bomb = format!(r#"<BINDATA Id="1">{}</BINDATA>"#, deflate(33 * 1024 * 1024));
    let load = |bombs: usize| {
        document(
            "",
            &["<P/>"],
            &format!(
                "<BINDATASTORAGE>{}{small}</BINDATASTORAGE>",
                bomb.repeat(bombs)
            ),
        )
    };
    let survived = load(1);
    assert_eq!(survived.document.bins.len(), 1);
    assert!(!warned(&survived.warnings, "total size limit"));
    let stopped = load(3);
    assert!(stopped.document.bins.is_empty());
    assert!(warned(&stopped.warnings, "total size limit"));
}

#[test]
fn uncompressed_png_bindata_without_compress_attribute_loads_without_warning() {
    let png_b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
    let parsed = document(
        r#"<BINDATALIST Count="1"><BINITEM BinData="1" Format="png" Type="Embedding"/></BINDATALIST>"#,
        &["<P/>"],
        &format!(
            r#"<BINDATASTORAGE><BINDATA Encoding="Base64" Id="1">{png_b64}</BINDATA></BINDATASTORAGE>"#
        ),
    );
    assert_eq!(parsed.document.bins.len(), 1);
    assert!(parsed.document.bins[0]
        .data
        .starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(parsed.warnings.is_empty());
}

#[test]
fn a_reparsed_section_continues_the_note_numbers_of_the_sections_before_it() {
    let note = |tag: &str, inner: &str| {
        format!("<{tag}><PARALIST><P><TEXT>{inner}</TEXT></P></PARALIST></{tag}>")
    };
    let foot = note("FOOTNOTE", "");
    let end = note("ENDNOTE", "");
    let own = note("FOOTNOTE", r#"<AUTONUM Number="7" NumberType="Footnote"/>"#);
    let cell = format!(
        r#"<TABLE RowCount="1" ColCount="1"><ROW><CELL><PARALIST><P><TEXT>{own}</TEXT></P></PARALIST></CELL></ROW></TABLE>"#
    );
    let first = format!(
        r#"<P><TEXT><SECDEF><MASTERPAGE><PARALIST><P><TEXT>{end}</TEXT></P></PARALIST></MASTERPAGE></SECDEF><HEADER><PARALIST><P><TEXT>{foot}</TEXT></P></PARALIST></HEADER><RECTANGLE><DRAWINGOBJECT><DRAWTEXT><PARALIST><P><TEXT>{}</TEXT></P></PARALIST></DRAWTEXT></DRAWINGOBJECT></RECTANGLE>{cell}</TEXT></P>"#,
        note("ENDNOTE", &foot)
    );
    let second = format!("<P><TEXT>{foot}{end}</TEXT></P>");
    let full = document("", &[&first, &second], "")
        .with_resolved_heads()
        .document;
    let root = dom::parse_hml(format!("<SECTION>{second}</SECTION>").as_bytes()).expect("section");
    let mut warnings = Vec::new();
    let alone = parse_section(
        &root,
        1,
        NoteCounters::after(&full.sections[..1]),
        ParseOptions::default().max_depth,
        &mut warnings,
    );
    let numbers = |section: &Section| {
        items(section)
            .into_iter()
            .filter_map(|item| match item {
                RunItem::Note(note) => Some((note.endnote, note.number, note.seq)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(numbers(&full.sections[1]), [(false, 8, 6), (true, 3, 7)]);
    assert_eq!(numbers(&alone), numbers(&full.sections[1]));
    assert_eq!(NoteCounters::after(&[]), NoteCounters::default());
}

#[test]
fn equation_preserves_caption_text() {
    let parsed = body(concat!(
        "<EQUATION><SHAPEOBJECT><CAPTION><PARALIST><P><TEXT><CHAR>설명</CHAR></TEXT></P>",
        "</PARALIST></CAPTION></SHAPEOBJECT><SCRIPT>x</SCRIPT></EQUATION>",
    ));
    let RunItem::Shape(shape) = first_items(&parsed)[0] else {
        panic!("equation");
    };
    assert_eq!(shape.equation.as_ref().expect("equation").script, "x");
    let caption = shape.caption.as_ref().expect("caption");
    assert_eq!(
        caption.paragraphs[0].runs[0].items,
        [RunItem::Text("설명".into())]
    );
}

#[test]
fn a_picture_reads_only_its_own_image() {
    let parsed = body(concat!(
        r#"<PICTURE><SHAPEOBJECT><CAPTION><PARALIST><P><TEXT>"#,
        r#"<PICTURE><IMAGE BinItem="2"/></PICTURE>"#,
        r#"</TEXT></P></PARALIST></CAPTION></SHAPEOBJECT><IMAGE BinItem="1"/></PICTURE>"#,
    ));
    let RunItem::Picture(outer) = first_items(&parsed)[0] else {
        panic!("picture");
    };
    assert_eq!(outer.binary_id, "1");
}

#[test]
fn numbering_keeps_the_first_head_of_each_supported_level() {
    let parsed = document(
        concat!(
            r#"<NUMBERINGLIST><NUMBERING Id="1">"#,
            r#"<PARAHEAD Level="1">first</PARAHEAD><PARAHEAD Level="1">second</PARAHEAD>"#,
            r#"<PARAHEAD Level="11">deep</PARAHEAD><PARAHEAD Level="0">zero</PARAHEAD>"#,
            r#"<PARAHEAD Level="10">ten</PARAHEAD>"#,
            r#"</NUMBERING></NUMBERINGLIST>"#,
        ),
        &["<P/>"],
        "",
    );
    let heads: Vec<_> = parsed.document.numberings[0]
        .heads
        .iter()
        .map(|head| (head.level, head.text.as_str()))
        .collect();
    assert_eq!(heads, [(1, "first"), (10, "ten")]);
}

#[test]
fn default_header_and_footer_come_from_head_resolution() {
    let area = |tag: &str, text: &str| {
        format!("<{tag}><PARALIST><P><TEXT><CHAR>{text}</CHAR></TEXT></P></PARALIST></{tag}>")
    };
    let parsed = body(&format!(
        "{}{}{}",
        area("HEADER", "top"),
        area("HEADER", "later"),
        area("FOOTER", "bottom")
    ));
    assert!(parsed.document.sections[0].header.is_empty());
    assert!(parsed.document.sections[0].footer.is_empty());
    let section = parsed.with_resolved_heads().document.sections.remove(0);
    let text = |paragraphs: &[hwp_model::Paragraph]| paragraphs[0].runs[0].items.clone();
    assert_eq!(text(&section.header), [RunItem::Text("top".into())]);
    assert_eq!(text(&section.footer), [RunItem::Text("bottom".into())]);
}

#[test]
fn uneven_column_gaps_and_paragraph_border_offsets_are_kept() {
    let parsed = document(
        r#"<PARASHAPELIST><PARASHAPE Id="0"><PARABORDER BorderFill="1" OffsetLeft="11" OffsetRight="22" OffsetTop="33" OffsetBottom="44"/></PARASHAPE></PARASHAPELIST>"#,
        &[
            r#"<P><TEXT><COLDEF Count="3" SameSize="false"><COLUMNTABLE><COLUMN Width="6552" Gap="873"/><COLUMN Width="12234" Gap="500"/><COLUMN Width="12236" Gap="0"/></COLUMNTABLE></COLDEF></TEXT></P>"#,
        ],
        "",
    );
    let columns = parsed.document.sections[0].paragraphs[0]
        .columns
        .as_ref()
        .expect("columns");
    assert_eq!(columns.widths, [6552.0, 12234.0, 12236.0]);
    assert_eq!(columns.gaps, [873.0, 500.0]);
    assert_eq!(columns.gap, 873.0);
    let offsets = &parsed.document.para_prs[0].border_offsets;
    assert_eq!(
        [offsets.left, offsets.right, offsets.top, offsets.bottom],
        [11.0, 22.0, 33.0, 44.0]
    );
}

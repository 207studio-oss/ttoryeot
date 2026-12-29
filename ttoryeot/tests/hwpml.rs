use std::path::PathBuf;
use ttoryeot::fonts::FontBook;
use ttoryeot::scene::Item;

#[test]
fn hwpml_renders_two_pdf_pages_with_text_table_and_style_colors() {
    let source = include_bytes!("../../hwp-core/tests/fixtures/synthetic.hml");
    let document = hwp_core::parse(source, &hwp_core::ParseOptions::default())
        .unwrap()
        .document;
    let mut fonts = FontBook::scan(&[]);
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../assets/fonts/LiberationSans-Regular.ttf");
    fonts.add_bytes(
        path,
        include_bytes!("../../assets/fonts/LiberationSans-Regular.ttf").to_vec(),
    );
    let (pages, components) = ttoryeot::render_with_components(&document, &mut fonts);
    assert_eq!(pages.len(), 2);
    assert!(
        components[0]
            .components
            .iter()
            .any(|component| component.content == "기본 문단")
    );
    assert!(
        components[0]
            .components
            .iter()
            .any(|component| component.content == "오른쪽 칸")
    );
    let runs = pages[0]
        .items
        .iter()
        .filter_map(|item| {
            if let Item::Glyphs(run) = item {
                Some(run)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    assert!(
        runs.iter()
            .any(|run| run.color == 0xff0000 && (run.size - 20.0).abs() < 0.01)
    );
    assert!(
        runs.iter()
            .any(|run| run.color == 0 && (run.size - 12.0).abs() < 0.01)
    );
    let pdf = ttoryeot::pdf::write(pages, &mut fonts).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(pdf.len() > 1000);
}

#[test]
fn hwpml_inspect_reports_hwpml_format_and_resolved_fonts() {
    let source = include_bytes!("../../hwp-core/tests/fixtures/synthetic.hml");
    let mut fonts = FontBook::scan(&[]);
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../assets/fonts/LiberationSans-Regular.ttf");
    fonts.add_bytes(
        path,
        include_bytes!("../../assets/fonts/LiberationSans-Regular.ttf").to_vec(),
    );
    let report = ttoryeot::view::inspect(source, None, &mut fonts).unwrap();
    assert_eq!(report.format, "hwpml");
    assert!(!report.fonts.is_empty());
}

#[test]
fn hwpml_centered_cell_with_floating_nested_table_does_not_shift_down() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<HWPML Version="2.91" SubVersion="10.0.0.0">
  <HEAD><MAPPINGTABLE>
    <FACENAMELIST><FONTFACE Lang="Hangul"><FONT Id="0" Name="Liberation Sans"/></FONTFACE></FACENAMELIST>
    <CHARSHAPELIST><CHARSHAPE Id="0" Height="1000" TextColor="0"><FONTID Hangul="0"/></CHARSHAPE></CHARSHAPELIST>
    <PARASHAPELIST><PARASHAPE Id="0" Align="Left"><PARAMARGIN LineSpacing="160" LineSpacingType="Percent"/></PARASHAPE></PARASHAPELIST>
    <BORDERFILLLIST><BORDERFILL Id="1"><LEFTBORDER Type="Solid" Width="0.12mm"/><RIGHTBORDER Type="Solid" Width="0.12mm"/><TOPBORDER Type="Solid" Width="0.12mm"/><BOTTOMBORDER Type="Solid" Width="0.12mm"/></BORDERFILL></BORDERFILLLIST>
  </MAPPINGTABLE></HEAD>
  <BODY><SECTION Id="0">
    <P ParaShape="0"><TEXT CharShape="0">
      <SECDEF><PAGEDEF Width="59528" Height="84188" Landscape="0"><PAGEMARGIN Left="4000" Right="4000" Top="4000" Bottom="4000" Header="0" Footer="0"/></PAGEDEF></SECDEF>
      <TABLE RowCount="1" ColCount="1" BorderFill="1"><SHAPEOBJECT><SIZE Width="40000" Height="30000"/><POSITION TreatAsChar="true"/></SHAPEOBJECT><INSIDEMARGIN Left="0" Right="0" Top="0" Bottom="0"/><ROW><CELL ColAddr="0" RowAddr="0" Width="40000" Height="30000" BorderFill="1"><PARALIST VertAlign="Center"><P ParaShape="0"><TEXT CharShape="0"><TABLE RowCount="1" ColCount="1" BorderFill="1"><SHAPEOBJECT TextWrap="TopAndBottom"><SIZE Width="40000" Height="30000"/><POSITION TreatAsChar="false" VertRelTo="Para" HorzRelTo="Column" FlowWithText="true"/></SHAPEOBJECT><INSIDEMARGIN Left="100" Right="100" Top="100" Bottom="100"/><ROW><CELL ColAddr="0" RowAddr="0" Width="40000" Height="30000" BorderFill="1"><PARALIST VertAlign="Top"><P ParaShape="0"><TEXT CharShape="0"><CHAR>TOP_TEXT</CHAR></TEXT></P></PARALIST></CELL></ROW></TABLE></TEXT></P></PARALIST></CELL></ROW></TABLE>
    </TEXT></P>
  </SECTION></BODY>
</HWPML>"#;
    let document = hwp_core::parse(xml.as_bytes(), &hwp_core::ParseOptions::default())
        .unwrap()
        .document;
    let mut fonts = FontBook::scan(&[]);
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../assets/fonts/LiberationSans-Regular.ttf");
    fonts.add_bytes(
        path,
        include_bytes!("../../assets/fonts/LiberationSans-Regular.ttf").to_vec(),
    );
    let (_pages, components) = ttoryeot::render_with_components(&document, &mut fonts);
    let top_para = components[0]
        .components
        .iter()
        .find(|c| c.content == "TOP_TEXT")
        .expect("TOP_TEXT present");
    assert!(
        top_para.bounds.y < 80.0,
        "floating nested table in centered cell shifted down to y={}",
        top_para.bounds.y
    );
}

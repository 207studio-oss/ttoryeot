#[path = "support/mod.rs"]
mod support;

use std::ops::Range;

use hwp_core::hwpx::edit::{Check, EditError};
use hwp_core::hwpx::font_edit::{apply, font_names, Change, Selection};
use hwp_core::hwpx::zip::MiniZip;
use hwp_core::{ParagraphOrigin, NO_BREAK_SPACE};
use support::zipw::{self, Entry};

const HEADER: &str = r##"<hh:head xmlns:hh="urn:hh" xmlns:alt="urn:hh"><hh:refList>
<hh:fontfaces itemCnt="2"><hh:fontface lang="HANGUL" fontCnt="3"><hh:font id="0" face="Old"/><hh:font id="1" face="New"/><hh:font id="2" face="Other"/></hh:fontface><hh:fontface lang="LATIN" fontCnt="3"><hh:font id="0" face="Old"/><hh:font id="1" face="New"/><hh:font id="2" face="Other"/></hh:fontface></hh:fontfaces>
<hh:charProperties itemCnt="3">
<hh:charPr id="0" height="1000"><hh:fontRef hangul="0" latin="0"/><hh:bold/></hh:charPr>
<hh:charPr height="1000" id="1"><alt:fontRef latin="1" hangul="1"/><alt:bold/></hh:charPr>
<hh:charPr id="2" height="1400" textColor="#336699"><hh:fontRef hangul="0" latin="2"/><hh:italic/></hh:charPr>
</hh:charProperties>
<hh:paraProperties><hh:paraPr id="1"><hh:heading type="BULLET" idRef="1"/></hh:paraPr></hh:paraProperties>
<hh:bullets><hh:bullet id="1" char="•"><hh:paraHead charPrIDRef="0"/></hh:bullet></hh:bullets>
</hh:refList></hh:head>"##;
const LINE: &str = r#"<hp:linesegarray><hp:lineseg textpos="0"/></hp:linesegarray>"#;
const HEADER_PATH: &str = "Contents/header.xml";
const SECTION: &str = "Contents/section0.xml";
const MASTER: &str = "Contents/masterpage0.xml";
const PREVIEW: &str = "Preview/PrvText.txt";

fn package(header: &str, body: &str, master: &str) -> Vec<u8> {
    let section = format!(r#"<hs:sec xmlns:hs="urn:hs" xmlns:hp="urn:hp">{body}</hs:sec>"#);
    let master =
        format!(r#"<hm:masterPage xmlns:hm="urn:hm" xmlns:hp="urn:hp">{master}</hm:masterPage>"#);
    zipw::build(&[
        Entry {
            name: "mimetype",
            data: b"application/hwp+zip",
            deflate: false,
        },
        Entry {
            name: HEADER_PATH,
            data: header.as_bytes(),
            deflate: true,
        },
        Entry {
            name: SECTION,
            data: section.as_bytes(),
            deflate: true,
        },
        Entry {
            name: MASTER,
            data: master.as_bytes(),
            deflate: true,
        },
        Entry {
            name: PREVIEW,
            data: "원본 미리보기".as_bytes(),
            deflate: true,
        },
    ])
}

fn read(bytes: &[u8], path: &str) -> String {
    String::from_utf8(MiniZip::new(bytes).unwrap().read(path).unwrap()).unwrap()
}

fn key(name: &str) -> String {
    name.to_lowercase()
}

fn select(
    bytes: &[u8],
    paragraph: u32,
    text: &str,
    chars: Range<usize>,
    face: &str,
) -> Result<Vec<u8>, EditError> {
    apply(
        bytes,
        &Change::Selection(Selection {
            origin: ParagraphOrigin {
                section: 0,
                ordinal: paragraph,
            },
            expected: text.to_owned(),
            chars,
            face: face.to_owned(),
        }),
        key,
        Check::Full,
    )
}

fn replace(bytes: &[u8], from: &str, to: &str) -> Result<Vec<u8>, EditError> {
    apply(
        bytes,
        &Change::Replace {
            from: from.to_owned(),
            to: to.to_owned(),
        },
        key,
        Check::Full,
    )
}

#[test]
fn replace_uses_existing_faces_and_invalidates_affected_body_master_and_bullet_layout() {
    let changed =
        format!(r#"<hp:p><hp:run charPrIDRef="2"><hp:t>본문</hp:t></hp:run>{LINE}</hp:p>"#);
    let unchanged =
        format!(r#"<hp:p><hp:run charPrIDRef="1"><hp:t>다른 서식</hp:t></hp:run>{LINE}</hp:p>"#);
    let bullet = format!(
        r#"<hp:p paraPrIDRef="1"><hp:run charPrIDRef="1"><hp:t>목록</hp:t></hp:run>{LINE}</hp:p>"#
    );
    let input = package(HEADER, &format!("{changed}{unchanged}{bullet}"), &changed);
    assert_eq!(font_names(&input, key).unwrap(), ["Old", "New", "Other"]);
    let output = replace(&input, "old", "New").unwrap();
    let header = read(&output, HEADER_PATH);
    assert!(header.contains(r#"<hh:charProperties itemCnt="3">"#));
    assert_eq!(header.matches(r#"fontCnt="3""#).count(), 2);
    assert!(header.contains(r##"<hh:charPr id="2" height="1400" textColor="#336699"><hh:fontRef hangul="1" latin="2"/><hh:italic/></hh:charPr>"##));
    let section = read(&output, SECTION);
    assert!(section.contains(&unchanged));
    assert!(section.contains(&changed.replace(LINE, "")));
    assert!(section.contains(&bullet.replace(LINE, "")));
    assert!(!read(&output, MASTER).contains(LINE));
    assert_eq!(read(&output, PREVIEW), read(&input, PREVIEW));
    assert_eq!(replace(&output, "Old", "New").unwrap(), output);
}

#[test]
fn replacement_appends_escaped_faces_once_per_affected_table() {
    let input = package(
        HEADER,
        &format!("<hp:p><hp:run><hp:t>A</hp:t></hp:run>{LINE}</hp:p>"),
        "",
    );
    let output = replace(&input, "Old", "A & B").unwrap();
    let header = read(&output, HEADER_PATH);
    assert_eq!(
        header
            .matches(r#"<hh:font id="3" face="A &amp; B" type="TTF" isEmbedded="0"/>"#)
            .count(),
        2
    );
    assert_eq!(header.matches(r#"fontCnt="4""#).count(), 2);
    assert!(header.contains(r#"hangul="3" latin="3""#));
    assert!(header.contains(r#"hangul="3" latin="2""#));
}

#[test]
fn selection_spans_styles_and_reuses_canonical_properties_and_full_runs() {
    let header = HEADER.replace(r#"<alt:fontRef latin="1" hangul="1"/>"#, r#"<alt:fontRef latin="1" hangul="1" hanja="1" japanese="1" other="1" symbol="1" user="1"/>"#);
    let body = format!(
        r#"<hp:p styleIDRef="7"><hp:run charPrIDRef="0"><hp:t>가나다</hp:t></hp:run><hp:run charPrIDRef='2'><hp:t>라마바</hp:t></hp:run>{LINE}</hp:p>"#
    );
    let input = package(&header, &body, "");
    let output = select(&input, 0, "가나다라마바", 1..5, "New").unwrap();
    let updated = read(&output, SECTION);
    assert!(updated.contains(r#"<hp:run charPrIDRef="0"><hp:t>가</hp:t></hp:run><hp:run charPrIDRef="1"><hp:t>나다</hp:t></hp:run><hp:run charPrIDRef='3'><hp:t>라마</hp:t></hp:run><hp:run charPrIDRef='2'><hp:t>바</hp:t></hp:run>"#));
    let properties = read(&output, HEADER_PATH);
    assert!(properties.contains(r#"<hh:charProperties itemCnt="4">"#));
    assert!(properties.contains(
        r##"<hh:charPr id="3" height="1400" textColor="#336699"><hh:fontRef hangul="1" latin="1""##
    ));
    assert!(!updated.contains(LINE));
    let output2 = select(&output, 0, "가나다라마바", 5..6, "New").unwrap();
    assert_eq!(read(&output2, HEADER_PATH), properties);
    assert_eq!(read(&output2, SECTION).matches("<hp:run ").count(), 4);
    assert_eq!(
        select(&output2, 0, "가나다라마바", 5..6, "New").unwrap(),
        output2
    );
}

#[test]
fn selection_preserves_styled_markers_and_nested_paragraphs_at_boundaries() {
    let body = format!(
        r##"<hp:p><hp:run charPrIDRef="0"><hp:t>가<hp:tab/><hp:markpenBegin color="#fff"/></hp:t><hp:tbl><hp:p><hp:run charPrIDRef="2"><hp:t>표</hp:t></hp:run>{LINE}</hp:p></hp:tbl><hp:t>나<hp:lineBreak/><hp:nbSpace/><hp:tab/><hp:markpenEnd/>다<hp:tab/>라</hp:t></hp:run>{LINE}</hp:p>"##
    );
    let input = package(HEADER, &body, "");
    let output = select(
        &input,
        0,
        &format!("가나\n{NO_BREAK_SPACE}다라"),
        1..5,
        "New",
    )
    .unwrap();
    let body = read(&output, SECTION);
    assert!(body.contains(&format!(r##"<hp:run charPrIDRef="0"><hp:t>가<hp:tab/><hp:markpenBegin color="#fff"/></hp:t><hp:tbl><hp:p><hp:run charPrIDRef="2"><hp:t>표</hp:t></hp:run>{LINE}</hp:p></hp:tbl></hp:run>"##)));
    assert!(body.contains(r#"<hp:run charPrIDRef="3"><hp:t>나<hp:lineBreak/><hp:nbSpace/><hp:tab/><hp:markpenEnd/>다</hp:t></hp:run><hp:run charPrIDRef="0"><hp:t><hp:tab/>라</hp:t></hp:run>"#));
    let nested = select(&output, 1, "표", 0..1, "New").unwrap();
    assert!(!read(&nested, SECTION).contains(LINE));
}

#[test]
fn selection_matches_xml_normalization_and_refuses_stale_or_indivisible_ranges() {
    let body = "<hp:p><hp:run><hp:t>A&amp;B\r\n<hp:foreign>한국</hp:foreign><![CDATA[&<]]>&#13;</hp:t></hp:run></hp:p>";
    let input = package(HEADER, body, "");
    let expected = "A&B\n한국&<\r";
    assert_eq!(
        select(&input, 0, expected, 4..5, "New"),
        Err(EditError::SpansRuns)
    );
    assert!(select(&input, 0, "changed", 0..1, "New").is_err());
    let output = select(&input, 0, expected, 2..8, "New").unwrap();
    let section = read(&output, SECTION);
    assert!(section.contains("A&amp;"));
    assert!(section.contains("B\r\n<hp:foreign>한국</hp:foreign><![CDATA[&<]]>"));
    assert!(section.contains("&#13;"));
}

#[test]
fn protected_or_noncontiguous_documents_are_refused() {
    let tracked = package(
        HEADER,
        r#"<hp:p><hp:run><hp:t><hp:insertBegin/>글</hp:t></hp:run></hp:p>"#,
        "",
    );
    assert_eq!(
        replace(&tracked, "Old", "New"),
        Err(EditError::TrackedChanges)
    );
    let sparse = package(
        &HEADER.replace(r#"<hh:charPr id="2""#, r#"<hh:charPr id="4""#),
        r#"<hp:p><hp:run><hp:t>글</hp:t></hp:run></hp:p>"#,
        "",
    );
    assert!(select(&sparse, 0, "글", 0..1, "New").is_err());
    assert_eq!(
        replace(b"not a package", "Old", "New"),
        Err(EditError::NotHwpx)
    );
}

#[test]
fn replacement_preserves_inherited_ids_that_resolve_to_other_faces() {
    let header = HEADER
        .replace(
            r#"<hh:fontface lang="LATIN" fontCnt="3"><hh:font id="0" face="Old"/>"#,
            r#"<hh:fontface lang="LATIN" fontCnt="3"><hh:font id="0" face="Latin"/>"#,
        )
        .replace(r#"hangul="0" latin="0""#, r#"hangul="0" japanese="0""#);
    let input = package(
        &header,
        "<hp:p><hp:run><hp:t>한A</hp:t></hp:run></hp:p>",
        "",
    );
    let output = replace(&input, "Old", "New").unwrap();
    let header = read(&output, HEADER_PATH);
    assert!(header.contains(r#"<hh:fontRef hangul="1" japanese="1" latin="0"/>"#));
}

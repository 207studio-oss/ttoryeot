use std::collections::BTreeMap;
use std::io::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

use aes::cipher::{BlockCipherEncrypt, KeyInit};
use aes::{Aes256, Block};
use hwp_model::model::{Document, Page, Paragraph, ParagraphOrigin, RunItem};
use hwp_model::report::{Fatal, WarningKind};
use hwp_model::{ParseOptions, Parsed};
use sha2::{Digest, Sha256};

use super::edit::{self, Check, EditError};
use super::font_edit::native::{CharacterStyle, ObjectChange, Revision, TextSelection};
use super::font_edit::{self, Change};
use super::markpen::Markpens;
use super::zip::{write_package, MiniZip, ZipError};
use super::{crypt, dom, parse, protection, Protection};

const PASSWORD: &str = "secret";

fn package(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut entries: Vec<(&str, &[u8])> = vec![("mimetype", b"application/hwp+zip")];
    entries.extend_from_slice(parts);
    write_package(&entries).expect("package")
}

fn section(body: &str) -> String {
    format!(r#"<hs:sec xmlns:hs="s" xmlns:hp="p">{body}</hs:sec>"#)
}

fn parsed(parts: &[(&str, &str)]) -> Parsed {
    let parts: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(name, data)| (*name, data.as_bytes()))
        .collect();
    parse(&package(&parts), &ParseOptions::default()).expect("parse")
}

fn origin(paragraph: &Paragraph) -> Option<u32> {
    paragraph.origin.map(|origin| origin.ordinal)
}

#[test]
fn self_referencing_master_page_yields_one_entry() {
    let reference = r#"<hp:secPr><hp:masterPage idRef="m"/><hp:masterPage idRef="m"/></hp:secPr>"#;
    let body = section(&format!(
        "<hp:p><hp:run>{reference}{reference}</hp:run></hp:p>"
    ));
    let master = format!(
        r#"<masterPage id="m"><subList><p><run>{reference}</run></p></subList></masterPage>"#
    );
    let document = parsed(&[
        ("Contents/section0.xml", &body),
        ("Contents/masterpage0.xml", &master),
    ])
    .document;
    let pages = &document.sections[0].master_pages;
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].paragraphs.len(), 1);
    assert_eq!(pages[0].paragraphs[0].runs[0].items, [RunItem::Skip(8)]);
}

#[test]
fn nested_sec_pr_leaves_page_settings_and_origins_intact() {
    let nested = r#"<hp:secPr tabStopVal="1"><hp:pagePr width="1000" height="1000"/></hp:secPr>"#;
    let body = section(&format!(
        r#"<hp:p><hp:run><hp:secPr tabStopVal="4000"><hp:pagePr width="50000" height="70000"/><hp:masterPage idRef="m"/></hp:secPr><hp:tbl rowCnt="1" colCnt="1"><hp:tr><hp:tc><hp:subList><hp:p><hp:run>{nested}</hp:run></hp:p></hp:subList></hp:tc></hp:tr></hp:tbl></hp:run></hp:p><hp:p/>"#
    ));
    let master = format!(
        r#"<masterPage id="m"><subList><p><run>{nested}</run></p><p/></subList></masterPage>"#
    );
    let document = parsed(&[
        ("Contents/section0.xml", &body),
        ("Contents/masterpage0.xml", &master),
    ])
    .document;
    let section = &document.sections[0];
    assert_eq!(section.page.width, 50000.0);
    assert_eq!(section.tab_stop, 4000.0);
    assert!(section.master_pages[0]
        .paragraphs
        .iter()
        .all(|paragraph| paragraph.origin.is_none()));
    assert_eq!(
        section.paragraphs.iter().map(origin).collect::<Vec<_>>(),
        [Some(0), Some(2)]
    );
    let RunItem::Table(table) = &section.paragraphs[0].runs[0].items[1] else {
        panic!("table");
    };
    assert_eq!(
        table.cells[0].paragraphs[0].runs[0].items,
        [RunItem::Skip(8)]
    );
}

fn budget_warnings(parsed: &Parsed) -> usize {
    parsed
        .warnings
        .iter()
        .filter(|warning| warning.detail.contains("model budget"))
        .count()
}

#[test]
fn a_shared_master_page_is_charged_for_every_copy() {
    let body =
        section(r#"<hp:p><hp:run><hp:secPr><hp:masterPage idRef="m"/></hp:secPr></hp:run></hp:p>"#);
    let master = format!(
        r#"<masterPage id="m"><subList><p><run><t>{}</t></run></p></subList></masterPage>"#,
        "a".repeat(1 << 20)
    );
    let names: Vec<String> = (0..1000)
        .map(|index| format!("Contents/section{index}.xml"))
        .collect();
    let mut parts: Vec<(&str, &str)> = names
        .iter()
        .map(|name| (name.as_str(), body.as_str()))
        .collect();
    parts.push(("Contents/masterpage0.xml", &master));
    let parsed = parsed(&parts);
    let copies: usize = parsed
        .document
        .sections
        .iter()
        .map(|section| section.master_pages.len())
        .sum();
    assert!((100..512).contains(&copies), "{copies}");
    assert_eq!(budget_warnings(&parsed), 1);
}

#[test]
fn millions_of_empty_paragraphs_stop_at_the_model_budget() {
    let body = section(&"<hp:p/>".repeat(4_000_000));
    let parsed = parsed(&[("Contents/section0.xml", &body)]);
    let kept = parsed.document.sections[0].paragraphs.len();
    assert!(kept > 1_000_000 && kept * size_of::<Paragraph>() <= 512 << 20);
    assert_eq!(budget_warnings(&parsed), 1);
}

#[test]
fn grid_budget_is_shared_by_all_sections() {
    let tables = r#"<hp:tbl rowCnt="200000" colCnt="10000"/>"#.repeat(16);
    let body = section(&format!("<hp:p><hp:run>{tables}</hp:run></hp:p>"));
    let parsed = parsed(&[
        ("Contents/section0.xml", &body),
        ("Contents/section1.xml", &body),
    ]);
    let kept = |index: usize| {
        parsed.document.sections[index].paragraphs[0].runs[0]
            .items
            .iter()
            .filter(|item| matches!(item, RunItem::Table(table) if table.rows > 0))
            .count()
    };
    assert_eq!((kept(0), kept(1)), (16, 14));
}

#[test]
fn untrusted_counts_and_lengths_are_bounded() {
    let head = r##"<hh:head xmlns:hh="h" secCnt="1"><hh:borderFill id="1"><hh:leftBorder type="SOLID" width="1e41mm"/><hh:rightBorder type="SOLID" width="0.4 mm"/><hh:fillBrush><hh:gradation step="100000"><hh:color value="#000000"/></hh:gradation></hh:fillBrush></hh:borderFill></hh:head>"##;
    let body = section(
        r#"<hp:p><hp:run><hp:secPr><hp:pagePr><hp:margin left="1e41" right="inf" top="NaN" bottom="-inf"/></hp:pagePr></hp:secPr><hp:ctrl><hp:colPr colCount="2147483647"><hp:colLine type="SOLID" width="NaN mm"/></hp:colPr></hp:ctrl></hp:run></hp:p>"#,
    );
    let document = parsed(&[
        ("Contents/header.xml", head),
        ("Contents/section0.xml", &body),
    ])
    .document;
    let fill = &document.border_fills[0];
    assert_eq!((fill.left.width, fill.right.width), (0.1, 0.4));
    assert_eq!(
        fill.gradation.as_ref().map(|gradient| gradient.step),
        Some(255)
    );
    let section = &document.sections[0];
    assert_eq!(section.columns, 255);
    let columns = section.paragraphs[0].columns.as_ref().expect("columns");
    assert_eq!(columns.line_width, 0.1);
    let default = Page::default();
    assert_eq!(
        [
            section.page.margin_left,
            section.page.margin_right,
            section.page.margin_top,
            section.page.margin_bottom,
        ],
        [
            default.margin_left,
            default.margin_right,
            default.margin_top,
            default.margin_bottom,
        ]
    );
}

#[test]
fn depth_limited_streamed_section_warns_once() {
    let body = section(&format!(
        "<hp:p><hp:run><hp:t>kept</hp:t>{}{}</hp:run></hp:p>",
        "<hp:x>".repeat(300),
        "</hp:x>".repeat(300)
    ));
    let parsed = parsed(&[("Contents/section0.xml", &body)]);
    let nesting: Vec<&str> = parsed
        .warnings
        .iter()
        .filter(|warning| warning.kind == WarningKind::NestingTooDeep)
        .map(|warning| warning.detail.as_str())
        .collect();
    assert_eq!(nesting, ["XML depth limit reached; nested content omitted"]);
    assert_eq!(
        parsed.document.sections[0].paragraphs[0].runs[0].items,
        [RunItem::Text("kept".to_string())]
    );
}

#[test]
fn oversized_metadata_part_is_not_parsed() {
    let mut head = br#"<head secCnt="1">"#.to_vec();
    head.resize(128 * 1024 * 1024, b' ');
    head.extend_from_slice(b"</head>");
    let body = section("<hp:p/>");
    let bytes = write_package(&[
        ("Contents/header.xml", &head),
        ("Contents/section0.xml", body.as_bytes()),
    ])
    .expect("package");
    let parsed = parse(&bytes, &ParseOptions::default()).expect("parse");
    assert!(parsed
        .warnings
        .iter()
        .any(|warning| warning.kind == WarningKind::DocInfoUnreadable));
}

fn base64(data: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let mut block = [0u8; 3];
        block[..chunk.len()].copy_from_slice(chunk);
        let value = u32::from_be_bytes([0, block[0], block[1], block[2]]);
        for index in 0..4 {
            if index <= chunk.len() {
                out.push(char::from(TABLE[(value >> (18 - 6 * index)) as usize & 63]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn seal(plain: &[u8]) -> (Vec<u8>, String) {
    let salt = [1u8; 16];
    let iv = [2u8; 16];
    let start = Sha256::digest(PASSWORD.as_bytes());
    let key = crypt::pbkdf2_sha1(&start, &salt, 1);
    let mut encoder =
        flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(plain).expect("deflate");
    let mut data = encoder.finish().expect("deflate");
    let checksum = Sha256::digest(&data[..data.len().min(1024)]);
    let pad = 16 - data.len() % 16;
    data.resize(data.len() + pad, pad as u8);
    let cipher = Aes256::new(&key.into());
    let mut previous = iv;
    for chunk in data.as_chunks_mut::<16>().0 {
        let mut block = Block::default();
        for (slot, (byte, prev)) in block.iter_mut().zip(chunk.iter().zip(previous)) {
            *slot = byte ^ prev;
        }
        cipher.encrypt_block(&mut block);
        chunk.copy_from_slice(&block);
        previous.copy_from_slice(&block);
    }
    let manifest = format!(
        r##"<manifest><file-entry full-path="BinData/a.png" size="{}"><encryption-data checksum-type="urn#sha256-1k" checksum="{}"><algorithm algorithm-name="http://www.w3.org/2001/04/xmlenc#aes256-cbc" initialisation-vector="{}"/><key-derivation key-derivation-name="urn#pbkdf2" salt="{}" iteration-count="1" key-size="32"/><start-key-generation start-key-generation-name="http://www.w3.org/2000/09/xmldsig#sha256"/></encryption-data></file-entry></manifest>"##,
        plain.len(),
        base64(&checksum),
        base64(&iv),
        base64(&salt),
    );
    (data, manifest)
}

#[test]
fn manifest_ids_for_one_encrypted_href_share_one_allocation() {
    let (sealed, manifest) = seal(&[7; 4096]);
    let items: String = [("a", "image/png"), ("b", "image/png"), ("f", "font/ttf")]
        .iter()
        .map(|(id, media)| {
            format!(r#"<item id="{id}" href="BinData/a.png" media-type="{media}"/>"#)
        })
        .collect();
    let content = format!("<package><manifest>{items}</manifest></package>");
    let body = section("<hp:p/>");
    let bytes = package(&[
        ("META-INF/manifest.xml", manifest.as_bytes()),
        ("Contents/section0.xml", body.as_bytes()),
        ("Contents/content.hpf", content.as_bytes()),
        ("BinData/a.png", &sealed),
    ]);
    let options = ParseOptions {
        password: Some(PASSWORD.to_string()),
        ..ParseOptions::default()
    };
    let bins = parse(&bytes, &options).expect("parse").document.bins;
    assert_eq!(bins.len(), 3);
    assert_eq!(*bins[0].data, [7; 4096]);
    assert!(bins.iter().all(|bin| Arc::ptr_eq(&bin.data, &bins[0].data)));
}

#[test]
fn decrypted_parts_are_charged_to_the_archive_budget() {
    let (sealed, manifest) = seal(&[7; 100_000]);
    let bytes = package(&[
        ("META-INF/manifest.xml", manifest.as_bytes()),
        ("BinData/a.png", &sealed),
    ]);
    let open = |budget| {
        let zip = MiniZip::with_budget(&bytes, budget).expect("zip");
        crypt::unlock(&zip, Some(PASSWORD), &mut Vec::new()).map(|_| zip.remaining())
    };
    let spent = 1_000_000 - open(1_000_000).expect("unlock");
    assert!(spent > 100_000);
    assert!(matches!(open(100_000), Err(Fatal::CorruptDocument(_))));
}

#[test]
fn mismatched_track_markers_stay_linear() {
    let marker = |name: &str, id: &str| {
        let mut node = dom::Node::new(name);
        node.attrs = vec![("Id".to_string(), id.to_string())];
        node
    };
    let (begin, end) = (marker("insertBegin", "a"), marker("insertEnd", "b"));
    let count = 200_000;
    let started = Instant::now();
    let mut markpens = Markpens::default();
    for _ in 0..count {
        markpens.marker(&begin);
    }
    markpens.advance(&[RunItem::Text("x".to_string())]);
    for _ in 0..count {
        markpens.marker(&end);
    }
    let (_, tracks, _) = markpens.finish();
    assert!(started.elapsed() < Duration::from_secs(20));
    assert_eq!(tracks.len(), 2 * count);
    assert!(tracks
        .iter()
        .all(|track| (track.start, track.end) == (0, 1)));
}

#[test]
fn find_text_counts_every_match_and_describes_only_the_limit() {
    let body = section(&format!(
        "<hp:p><hp:run><hp:t>{}</hp:t></hp:run></hp:p>",
        "가".repeat(100_000)
    ));
    let bytes = package(&[("Contents/section0.xml", body.as_bytes())]);
    let found = edit::find_text(&bytes, "가", 20).expect("found");
    assert_eq!((found.total, found.matches.len()), (100_000, 20));
    assert_eq!(found.matches[1].before, "가");
    assert_eq!(found.matches[19].before, "가".repeat(12));
    assert_eq!(found.matches[19].occurrence, 20);
}

const BOM: &str = "\u{feff}";
const FIXTURE: &[u8] = include_bytes!("../../hwp-core/tests/fixtures/synthetic-native.hwpx");
const SECTION0: &str = "Contents/section0.xml";

fn part_text(bytes: &[u8], name: &str) -> String {
    String::from_utf8(MiniZip::new(bytes).unwrap().read(name).unwrap()).unwrap()
}

fn text_of(paragraph: &Paragraph) -> String {
    paragraph
        .runs
        .iter()
        .flat_map(|run| &run.items)
        .filter_map(|item| match item {
            RunItem::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn at(section: u32, ordinal: u32) -> ParagraphOrigin {
    ParagraphOrigin { section, ordinal }
}

fn reparsed(bytes: &[u8]) -> Document {
    parse(bytes, &ParseOptions::default())
        .expect("reparse")
        .with_resolved_heads()
        .document
}

#[test]
fn byte_order_marks_do_not_shift_text_or_style_edits() {
    let zip = MiniZip::new(FIXTURE).unwrap();
    let marked: BTreeMap<String, Vec<u8>> = [SECTION0, "Contents/header.xml"]
        .into_iter()
        .map(|name| {
            let data = format!("{BOM}{}", part_text(FIXTURE, name));
            (name.to_string(), data.into_bytes())
        })
        .collect();
    let bytes = zip.rewrite(&marked).unwrap();

    let edited = edit::replace_text(&bytes, "ALPHA", "OMEGA", None).expect("text edit");
    assert_eq!(
        part_text(&edited, SECTION0),
        part_text(&bytes, SECTION0).replace("ALPHA", "OMEGA")
    );

    let revision = Revision::open(Arc::new(bytes)).unwrap();
    let model = revision.model().unwrap();
    let selection = TextSelection {
        origin: at(0, 0),
        expected: "SECTION_0".into(),
        chars: 0..7,
    };
    let bold = CharacterStyle {
        bold: Some(true),
        ..CharacterStyle::default()
    };
    let (styled, _) = revision
        .style_character(&selection, bold, &model)
        .expect("style edit");
    let saved = styled.save().unwrap();
    for name in [SECTION0, "Contents/header.xml"] {
        let text = part_text(&saved, name);
        assert!(text.starts_with(BOM) && !text[BOM.len()..].contains(BOM));
    }
    let document = reparsed(&saved);
    let runs = &document.sections[0].paragraphs[0].runs;
    assert_eq!(
        runs.iter().map(|run| run.items.clone()).collect::<Vec<_>>(),
        [
            [RunItem::Text("SECTION".into())],
            [RunItem::Text("_0".into())]
        ]
    );
    assert_ne!(runs[0].char_pr_id, runs[1].char_pr_id);
    assert_eq!(styled.model().unwrap().sections, document.sections);
}

#[test]
fn duplicate_entry_names_are_rejected_by_their_raw_bytes() {
    let body = section("<hp:p/>");
    let duplicated = vec![(SECTION0, body.as_bytes()); 1000];
    let bytes = write_package(&duplicated).unwrap();
    assert!(MiniZip::new(&bytes).is_none());
    assert_eq!(
        parse(&bytes, &ParseOptions::default()).unwrap_err(),
        Fatal::NotHwp
    );

    let mut unnamed = write_package(&[("ab", b"one"), ("cd", b"two")]).unwrap();
    for (name, raw) in [(b"ab", [0xff, 0xfe]), (b"cd", [0xfd, 0xfc])] {
        for at in 0..unnamed.len() - 1 {
            if unnamed[at..at + 2] == name[..] {
                unnamed[at..at + 2].copy_from_slice(&raw);
            }
        }
    }
    assert_eq!(MiniZip::new(&unnamed).expect("distinct").entries().len(), 2);
}

#[test]
fn a_flipped_stored_byte_warns_on_parse_and_blocks_every_edit_path() {
    let body = section("<hp:p><hp:run><hp:t>SAFE</hp:t></hp:run></hp:p>");
    let mut bytes = write_package(&[(SECTION0, body.as_bytes())]).unwrap();
    let flipped = bytes.windows(4).position(|part| part == b"SAFE").unwrap();
    bytes[flipped] = b'C';

    let parsed = parse(&bytes, &ParseOptions::default()).expect("parse keeps the data");
    assert_eq!(text_of(&parsed.document.sections[0].paragraphs[0]), "CAFE");
    assert!(parsed
        .warnings
        .iter()
        .any(|warning| warning.kind == WarningKind::StreamChecksumMismatch));
    assert_eq!(
        edit::replace_text(&bytes, "CAFE", "DONE", None),
        Err(EditError::Corrupt)
    );
    assert_eq!(
        Revision::open(Arc::new(bytes.clone())).err(),
        Some(EditError::Corrupt)
    );
    let fonts = Change::Replace {
        from: "a".into(),
        to: "b".into(),
    };
    assert_eq!(
        font_edit::apply(&bytes, &fonts, str::to_string, Check::Full),
        Err(EditError::Corrupt)
    );
    assert_eq!(
        MiniZip::new(&bytes).unwrap().rewrite(&BTreeMap::new()),
        Err(ZipError::Checksum)
    );
}

#[test]
fn output_longer_than_declared_is_malformed() {
    let mut bytes = write_package(&[("mimetype", b"x"), ("a", &[7u8; 100])]).unwrap();
    let central = bytes
        .windows(4)
        .rposition(|part| part == 0x0201_4b50u32.to_le_bytes())
        .unwrap();
    bytes[central + 24..central + 28].copy_from_slice(&99u32.to_le_bytes());
    let zip = MiniZip::new(&bytes).unwrap();
    assert_eq!(zip.read_entry(&zip.entries()[1]), Err(ZipError::Malformed));
}

#[test]
fn stale_preview_cannot_overwrite_an_edit_in_another_paragraph() {
    let body = section("<hp:p><hp:run><hp:t>One</hp:t></hp:run></hp:p><hp:p><hp:run><hp:t>Two</hp:t></hp:run></hp:p>");
    let revision = Revision::open(package(&[(SECTION0, body.as_bytes())]).into()).unwrap();
    let mut model = revision.model().unwrap();
    let index = revision.text_index().unwrap();
    let first = index
        .preview_at(at(0, 0), "One", 0..3, "New")
        .unwrap()
        .unwrap();
    let stale = index
        .preview_at(at(0, 1), "Two", 0..3, "Old")
        .unwrap()
        .unwrap();
    let (edited, update) = revision.apply_text(first, &model).unwrap();
    update.apply(&mut model);
    assert!(edited.apply_text(stale, &model).is_err());
    assert_eq!(
        text_of(&reparsed(&edited.save().unwrap()).sections[0].paragraphs[0]),
        "New"
    );
}

#[test]
fn replacing_two_letters_with_an_emoji_clears_the_split_line_position() {
    let body = section(
        r#"<hp:p><hp:run><hp:t>AB</hp:t></hp:run><hp:linesegarray><hp:lineseg textpos="0"/><hp:lineseg textpos="1"/></hp:linesegarray></hp:p>"#,
    );
    let bytes = package(&[(SECTION0, body.as_bytes())]);
    let edited = edit::replace_text(&bytes, "AB", "😀", None).unwrap();
    let xml = part_text(&edited, SECTION0);
    assert!(xml.contains("<hp:t>😀</hp:t>"));
    assert!(!xml.contains("linesegarray"));
}

#[test]
fn outer_picture_uses_its_own_image_after_a_caption_picture() {
    let body = section(
        r#"<hp:p><hp:run><hp:pic><hp:caption><hp:subList><hp:p><hp:run><hp:pic><hp:img binaryItemIDRef="B"/></hp:pic></hp:run></hp:p></hp:subList></hp:caption><hp:img binaryItemIDRef="A"/></hp:pic></hp:run></hp:p>"#,
    );
    let doc = parsed(&[(SECTION0, &body)]).document;
    let RunItem::Picture(outer) = &doc.sections[0].paragraphs[0].runs[0].items[0] else {
        panic!("expected picture")
    };
    assert_eq!(outer.binary_id, "A");
    let caption = outer.caption.as_ref().unwrap();
    let RunItem::Picture(inner) = &caption.paragraphs[0].runs[0].items[0] else {
        panic!("expected caption picture")
    };
    assert_eq!(inner.binary_id, "B");
}

#[test]
fn hml_font_edits_accept_a_face_name_list() {
    let bytes = br#"<HWPML><HEAD><MAPPINGTABLE><FACENAMELIST><FONTFACE Lang="Hangul"><FONT Id="0" Name="Old"/></FONTFACE></FACENAMELIST><CHARSHAPELIST><CHARSHAPE Id="0"><FONTID Hangul="0"/></CHARSHAPE></CHARSHAPELIST></MAPPINGTABLE></HEAD><BODY><SECTION><P><TEXT CharShape="0"><CHAR>AB</CHAR></TEXT></P></SECTION></BODY></HWPML>"#;
    let replace = Change::Replace {
        from: "Old".into(),
        to: "New".into(),
    };
    let replaced = font_edit::apply(bytes, &replace, str::to_string, Check::Full).unwrap();
    assert_eq!(
        font_edit::font_names(&replaced, str::to_string).unwrap(),
        ["New"]
    );
    let select = Change::Selection(font_edit::Selection {
        origin: at(0, 0),
        expected: "AB".into(),
        chars: 0..2,
        face: "Third".into(),
    });
    let selected = font_edit::apply(&replaced, &select, str::to_string, Check::Full).unwrap();
    assert_eq!(
        font_edit::font_names(&selected, str::to_string).unwrap(),
        ["New", "Third"]
    );
    assert!(std::str::from_utf8(&selected)
        .unwrap()
        .contains(r#"CharShape="1""#));
}

#[test]
fn hml_preview_keeps_numbering_from_the_previous_section() {
    let bytes = br#"<HWPML><HEAD><MAPPINGTABLE><NUMBERINGLIST><NUMBERING Id="1"><PARAHEAD Level="1">^1.</PARAHEAD></NUMBERING></NUMBERINGLIST><PARASHAPELIST><PARASHAPE Id="1" HeadingType="Number" Heading="1" Level="0"/></PARASHAPELIST></MAPPINGTABLE></HEAD><BODY><SECTION><P ParaShape="1"><TEXT><CHAR>One</CHAR></TEXT></P></SECTION><SECTION><P ParaShape="1"><TEXT><CHAR>Two</CHAR></TEXT></P></SECTION></BODY></HWPML>"#;
    let revision = Revision::open(bytes.to_vec().into()).unwrap();
    let index = revision.text_index().unwrap();
    let change = index
        .preview_at(at(1, 0), "Two", 0..3, "Deux")
        .unwrap()
        .unwrap();
    let preview = change.section(bytes).unwrap();
    assert_eq!(preview.paragraphs[0].head_text.as_deref(), Some("2."));
    assert_eq!(text_of(&preview.paragraphs[0]), "Deux");
}

#[test]
fn head_text_after_a_text_edit_equals_a_reparse() {
    let header = br#"<head secCnt="2"><paraPr id="1"><heading type="NUMBER" idRef="1" level="0"/></paraPr><numbering id="1"><paraHead level="1" numFormat="DIGIT" start="1">^1.</paraHead></numbering></head>"#;
    let first = section("<hp:p paraPrIDRef=\"1\"><hp:run><hp:t>One</hp:t></hp:run></hp:p>");
    let second = section(
        "<hp:p paraPrIDRef=\"1\"><hp:run><hp:ctrl><hp:header><hp:subList><hp:p><hp:run><hp:t>Top</hp:t></hp:run></hp:p></hp:subList></hp:header></hp:ctrl><hp:t>Two</hp:t></hp:run></hp:p>",
    );
    let bytes = package(&[
        ("Contents/header.xml", header),
        (SECTION0, first.as_bytes()),
        ("Contents/section1.xml", second.as_bytes()),
    ]);
    let revision = Revision::open(Arc::new(bytes)).unwrap();
    let mut model = revision.model().unwrap();
    let index = revision.text_index().unwrap();
    let change = || {
        index
            .preview_at(at(1, 0), "Two", 0..3, "Deux")
            .unwrap()
            .expect("change")
    };
    let preview = change().section(revision.sources()).unwrap();
    assert_eq!(preview.paragraphs[0].head_text.as_deref(), Some("2."));
    let (edited, updated) = revision.apply_text(change(), &model).unwrap();
    updated.apply(&mut model);
    let expected = reparsed(&edited.save().unwrap());
    assert_eq!(model.sections, expected.sections);
    assert_eq!(edited.model().unwrap().sections, expected.sections);
    assert_eq!(
        model.sections[1].paragraphs[0].head_text.as_deref(),
        Some("2.")
    );
    assert_eq!(text_of(&model.sections[1].header[0]), "Top");
}

#[test]
fn split_cell_preserves_width_across_overlapping_column_spans() {
    let row = |row: u16, spans: &[(u16, u16, u32)]| {
        let cells: String = spans.iter().map(|(col, span, width)| format!(
            r#"<hp:tc><hp:subList><hp:p/></hp:subList><hp:cellAddr colAddr="{col}" rowAddr="{row}"/><hp:cellSpan colSpan="{span}" rowSpan="1"/><hp:cellSz width="{width}" height="1000"/></hp:tc>"#
        )).collect();
        format!("<hp:tr>{cells}</hp:tr>")
    };
    let second = row(1, &[(0, 5, 6000), (5, 5, 4000)]);
    for gap in [0, 100] {
        let first = row(0, &[(0, 3, 3000), (3, 4, 4000 - gap), (7, 3, 3000)]);
        let body = section(&format!(
            r#"<hp:p><hp:run><hp:tbl rowCnt="2" colCnt="10" cellSpacing="{gap}">{first}{second}</hp:tbl></hp:run></hp:p>"#
        ));
        let revision = Revision::open(package(&[(SECTION0, body.as_bytes())]).into()).unwrap();
        let id = revision.objects().unwrap()[0].id;
        let (edited, _) = revision
            .change_object(
                id,
                ObjectChange::SplitCell { row: 1, column: 0 },
                &revision.model().unwrap(),
            )
            .unwrap();
        let doc = reparsed(&edited.save().unwrap());
        let RunItem::Table(table) = &doc.sections[0].paragraphs[0].runs[0].items[0] else {
            panic!("expected table")
        };
        let widths: Vec<_> = table
            .cells
            .iter()
            .filter(|c| c.row == 1 && c.col < 5)
            .map(|c| c.width)
            .collect();
        assert_eq!(widths.len(), 5);
        assert_eq!(
            widths.iter().sum::<f64>() + 4.0 * table.cell_spacing,
            6000.0
        );
        assert_eq!(
            widths[..3].iter().sum::<f64>() + 2.0 * table.cell_spacing,
            3000.0
        );
    }
}

#[test]
fn split_cell_rejects_a_width_consumed_by_spacing() {
    let bytes = br#"<HWPML><HEAD/><BODY><SECTION><P><TEXT><TABLE RowCount="1" ColCount="2" CellSpacing="100"><ROW><CELL RowAddr="0" ColAddr="0" ColSpan="2" Width="101" Height="1000"><PARALIST><P/></PARALIST></CELL></ROW></TABLE></TEXT></P></SECTION></BODY></HWPML>"#;
    let revision = Revision::open(bytes.to_vec().into()).unwrap();
    let id = revision.objects().unwrap()[0].id;
    let split = ObjectChange::SplitCell { row: 0, column: 0 };
    assert!(matches!(
        revision.change_object(id, split, &revision.model().unwrap()),
        Err(EditError::InvalidReplacement)
    ));
}

fn resize_group_picture(bytes: Vec<u8>) -> Vec<u8> {
    let revision = Revision::open(bytes.into()).unwrap();
    let id = revision.objects().unwrap()[1].id;
    let resize = ObjectChange::Resize {
        width: 200,
        height: 200,
    };
    let (edited, _) = revision
        .change_object(id, resize, &revision.model().unwrap())
        .unwrap();
    let saved = edited.save().unwrap();
    let doc = Revision::open(saved.clone().into())
        .unwrap()
        .model()
        .unwrap();
    let RunItem::Shape(group) = &doc.sections[0].paragraphs[0].runs[0].items[0] else {
        panic!("expected group")
    };
    let RunItem::Picture(pic) = group.children[0].item.as_ref() else {
        panic!("expected grouped picture")
    };
    assert_eq!((pic.width, pic.height), (200.0, 200.0));
    saved
}

#[test]
fn hwpx_group_picture_resize_survives_reload() {
    let body = section(
        r#"<hp:p><hp:run><hp:container><hp:pic><hp:sz width="100" height="100"/><hp:curSz width="100" height="100"/></hp:pic></hp:container></hp:run></hp:p>"#,
    );
    let saved = resize_group_picture(package(&[(SECTION0, body.as_bytes())]));
    assert!(part_text(&saved, SECTION0).contains(r#"<hp:sz width="200" height="200""#));
}

#[test]
fn hml_group_picture_resize_survives_reload() {
    let bytes = br#"<HWPML><HEAD/><BODY><SECTION><P><TEXT><CONTAINER><PICTURE><SHAPEOBJECT><SIZE Width="100" Height="100"/></SHAPEOBJECT><SHAPECOMPONENT CurWidth="100" CurHeight="100"/></PICTURE></CONTAINER></TEXT></P></SECTION></BODY></HWPML>"#;
    let saved = resize_group_picture(bytes.to_vec());
    assert!(std::str::from_utf8(&saved)
        .unwrap()
        .contains(r#"<SIZE Width="200" Height="200""#));
}

#[test]
fn a_column_width_change_clears_every_line_layout_in_the_resized_cells() {
    let cell = |column: u32, content: &str| {
        format!(
            r#"<hp:tc><hp:subList><hp:p><hp:run>{content}</hp:run><hp:linesegarray><hp:lineseg textpos="0"/></hp:linesegarray></hp:p></hp:subList><hp:cellAddr colAddr="{column}" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="2000" height="1000"/></hp:tc>"#
        )
    };
    let nested = format!(
        r#"<hp:tbl rowCnt="1" colCnt="1"><hp:tr>{}</hp:tr></hp:tbl>"#,
        cell(0, "<hp:t>inner</hp:t>")
    );
    let body = section(&format!(
        r#"<hp:p><hp:run><hp:tbl rowCnt="1" colCnt="2"><hp:sz width="4000" height="1000"/><hp:tr>{}{}</hp:tr></hp:tbl></hp:run></hp:p>"#,
        cell(0, &nested),
        cell(1, "<hp:t>kept</hp:t>")
    ));
    let bytes = package(&[
        ("Contents/header.xml", br#"<head secCnt="1"/>"#),
        (SECTION0, body.as_bytes()),
    ]);
    let revision = Revision::open(Arc::new(bytes)).unwrap();
    let model = revision.model().unwrap();
    let id = revision.objects().unwrap()[0].id;
    let width = ObjectChange::ColumnWidth {
        column: 0,
        width: 3000,
    };
    let (changed, _) = revision.change_object(id, width, &model).unwrap();
    let saved = part_text(&changed.save().unwrap(), SECTION0);
    let lines = saved.matches("<hp:linesegarray>").count();
    assert_eq!(lines, 1, "{saved}");
    assert!(saved.contains("<hp:t>kept</hp:t></hp:run><hp:linesegarray>"));
}

#[test]
fn replacing_beside_special_characters_keeps_and_writes_their_elements() {
    let body = section(
        "<hp:p><hp:run><hp:t>가<hp:fwSpace></hp:fwSpace>나<hp:hyphen/>다</hp:t></hp:run></hp:p>",
    );
    let bytes = package(&[(SECTION0, body.as_bytes())]);
    let old = "가\u{2005}나-다";
    assert_eq!(text_of(&reparsed(&bytes).sections[0].paragraphs[0]), old);
    let editor = edit::Editor::open(&bytes).unwrap();
    let replace = |range: std::ops::Range<usize>, new: &str| {
        let edited = editor
            .replace_at(at(0, 0), old, range, new, Check::Full)
            .unwrap()
            .expect("inside one unit");
        part_text(&edited, SECTION0)
    };
    let last = old.find('다').unwrap();
    assert!(replace(last..old.len(), "라").contains("가<hp:fwSpace></hp:fwSpace>나<hp:hyphen/>라"));
    assert!(replace(0..old.len(), "가\u{2005}마-다")
        .contains("가<hp:fwSpace></hp:fwSpace>마<hp:hyphen/>다"));
    assert!(replace(0..old.len(), "x\u{2007}y\u{2005}z\nw-")
        .contains("<hp:t>x<hp:nbSpace/>y<hp:fwSpace/>z<hp:lineBreak/>w-</hp:t>"));
}

#[test]
fn insertable_text_and_the_encryption_probe_are_typed() {
    assert!(edit::insertable("a\nb"));
    assert!(!edit::insertable("a\tb"));
    let body = section("<hp:p/>");
    let manifest = |inner: &str| {
        let xml = format!("<m><file-entry full-path=\"{SECTION0}\">{inner}</file-entry></m>");
        protection(&package(&[
            ("META-INF/manifest.xml", xml.as_bytes()),
            (SECTION0, body.as_bytes()),
        ]))
        .unwrap()
    };
    assert_eq!(manifest("<note>encryption-data</note>"), Protection::None);
    assert_eq!(manifest("<encryption-data/>"), Protection::Unsupported);
    assert_eq!(
        protection(&package(&[
            ("META-INF/manifest.xml", seal(b"x").1.as_bytes()),
            (SECTION0, body.as_bytes()),
        ]))
        .unwrap(),
        Protection::Password
    );
}

#[test]
fn note_line_length_words_match_the_hwpml_vocabulary() {
    let shape = |length: &str| {
        let xml = format!(
            r#"<sec><p><run><secPr><pagePr width="1000" height="2000"><margin left="100" right="100"/></pagePr><footNotePr><noteLine length="{length}" type="DASH"/></footNotePr></secPr></run></p></sec>"#
        );
        let mut state = super::section::DocumentState::default();
        let (section, _) =
            super::section::read_section(xml.as_bytes(), Some(0), 8, &mut state, &mut Vec::new())
                .expect("section");
        section.footnote_shape
    };
    let dashed = shape("1234");
    assert_eq!(dashed.line_length, 1234.0);
    assert_eq!((shape("0").line_type, shape("0").line_length), (0, 0.0));
    for (word, expected) in [
        ("5cm", 50.0 * 7200.0 / 25.4),
        ("2cm", 20.0 * 7200.0 / 25.4),
        ("Column", 800.0),
        ("Column/3", 800.0 / 3.0),
    ] {
        let found = shape(word);
        assert!((found.line_length - expected).abs() < 1e-6, "{word}");
        assert_eq!(found.line_type, dashed.line_type, "{word}");
    }
}

#[test]
fn uneven_column_gaps_and_paragraph_border_offsets_are_kept() {
    let head = r#"<hh:head xmlns:hh="h"><hh:paraPr id="0"><hh:border borderFillIDRef="1" offsetLeft="11" offsetRight="22" offsetTop="33" offsetBottom="44"/></hh:paraPr></hh:head>"#;
    let body = section(
        r#"<hp:p><hp:run><hp:ctrl><hp:colPr colCount="3" sameSz="0" sameGap="0"><hp:colSz width="6552" gap="873"/><hp:colSz width="12234" gap="500"/><hp:colSz width="12236" gap="0"/></hp:colPr></hp:ctrl></hp:run></hp:p>"#,
    );
    let document = parsed(&[
        ("Contents/header.xml", head),
        ("Contents/section0.xml", &body),
    ])
    .document;
    let columns = document.sections[0].paragraphs[0]
        .columns
        .as_ref()
        .expect("columns");
    assert_eq!(columns.widths, [6552.0, 12234.0, 12236.0]);
    assert_eq!(columns.gaps, [873.0, 500.0]);
    let offsets = &document.para_prs[0].border_offsets;
    assert_eq!(
        [offsets.left, offsets.right, offsets.top, offsets.bottom],
        [11.0, 22.0, 33.0, 44.0]
    );
}

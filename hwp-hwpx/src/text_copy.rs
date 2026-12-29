use hwp_model::{Caption, Document, Paragraph, RunItem};
use std::fmt::Write as _;

const HEADER: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head" version="1.5" secCnt="1">
<hh:beginNum page="1" footnote="1" endnote="1" pic="1" tbl="1" equation="1"/>
<hh:refList>
<hh:charProperties itemCnt="1"><hh:charPr id="0" height="1000" textColor="#000000"/></hh:charProperties>
<hh:paraProperties itemCnt="1"><hh:paraPr id="0"><hh:align horizontal="LEFT" vertical="BASELINE"/></hh:paraPr></hh:paraProperties>
<hh:styles itemCnt="1"><hh:style id="0" type="PARA" name="바탕글" engName="Normal" paraPrIDRef="0" charPrIDRef="0" nextStyleIDRef="0" langID="1042" lockForm="0"/></hh:styles>
</hh:refList>
</hh:head>"##;

const CONTENT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<opf:package xmlns:opf="http://www.idpf.org/2007/opf/" version="" unique-identifier="" id="">
<opf:metadata><opf:title/><opf:language>ko</opf:language></opf:metadata>
<opf:manifest><opf:item id="header" href="Contents/header.xml" media-type="application/xml"/>
<opf:item id="section0" href="Contents/section0.xml" media-type="application/xml"/></opf:manifest>
<opf:spine><opf:itemref idref="header" linear="yes"/><opf:itemref idref="section0" linear="yes"/></opf:spine>
</opf:package>"#;

const CONTAINER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<ocf:container xmlns:ocf="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0">
<ocf:rootfiles><ocf:rootfile full-path="Contents/content.hpf" media-type="application/hwpml-package+xml"/></ocf:rootfiles>
</ocf:container>"#;

const VERSION: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<hv:HCFVersion xmlns:hv="http://www.hancom.co.kr/hwpml/2011/version" major="5" minor="1" micro="0" buildNumber="0" os="1" xmlVersion="1.5" application="Ttoryeot" appVersion="1"/>"#;

#[derive(Debug, PartialEq, Eq)]
pub enum TextCopyError {
    Empty,
    InvalidText,
    Package(super::zip::ZipError),
}

pub fn text_copy(document: &Document) -> Result<Vec<u8>, TextCopyError> {
    let mut paragraphs = Vec::new();
    for section in &document.sections {
        for paragraph in &section.paragraphs {
            collect(paragraph, &mut paragraphs);
        }
    }
    if !paragraphs.iter().any(|text| !text.trim().is_empty()) {
        return Err(TextCopyError::Empty);
    }
    let mut section = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">"#,
    );
    for (id, text) in paragraphs.iter().enumerate() {
        write!(section, r#"<hp:p id="{id}" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="0">"#)
            .expect("write to String");
        if id == 0 {
            section.push_str(r#"<hp:secPr id="" textDirection="HORIZONTAL" spaceColumns="1134" tabStop="8000"><hp:pagePr landscape="WIDELY" width="59528" height="84188" gutterType="LEFT_ONLY"><hp:margin header="0" footer="0" gutter="0" left="7200" right="7200" top="7200" bottom="7200"/></hp:pagePr></hp:secPr>"#);
        }
        section.push_str("<hp:t>");
        for ch in text.chars() {
            match ch {
                '\n' => section.push_str("<hp:lineBreak/>"),
                '\t' => section.push_str("<hp:tab/>"),
                '\r' => section.push_str("&#13;"),
                '&' => section.push_str("&amp;"),
                '<' => section.push_str("&lt;"),
                '>' => section.push_str("&gt;"),
                '\u{0000}'..='\u{001F}' | '\u{FFFE}' | '\u{FFFF}' => {
                    return Err(TextCopyError::InvalidText);
                }
                ch => section.push(ch),
            }
        }
        section.push_str("</hp:t></hp:run></hp:p>");
    }
    section.push_str("</hs:sec>");
    super::zip::write_package(&[
        ("mimetype", b"application/hwp+zip"),
        ("version.xml", VERSION.as_bytes()),
        ("Contents/header.xml", HEADER.as_bytes()),
        ("Contents/section0.xml", section.as_bytes()),
        ("Contents/content.hpf", CONTENT.as_bytes()),
        ("META-INF/container.xml", CONTAINER.as_bytes()),
    ])
    .map_err(TextCopyError::Package)
}

fn collect(paragraph: &Paragraph, output: &mut Vec<String>) {
    let start = output.len();
    let mut text = paragraph.head_text.clone().unwrap_or_default();
    if !text.is_empty() {
        text.push(' ');
    }
    for item in paragraph.runs.iter().flat_map(|run| &run.items) {
        collect_item(item, &mut text, output);
    }
    if output.len() == start || !text.is_empty() {
        output.push(text);
    }
}

fn collect_item(item: &RunItem, text: &mut String, output: &mut Vec<String>) {
    let flush = |text: &mut String, output: &mut Vec<String>| {
        if !text.is_empty() {
            output.push(std::mem::take(text));
        }
    };
    let caption = |caption: &Option<Caption>, output: &mut Vec<String>| {
        if let Some(caption) = caption {
            for paragraph in &caption.paragraphs {
                collect(paragraph, output);
            }
        }
    };
    match item {
        RunItem::Text(part) => text.push_str(part),
        RunItem::Compose(part) => text.push_str(&part.text),
        RunItem::LineBreak => text.push('\n'),
        RunItem::Tab | RunItem::SizedTab(_) | RunItem::FormattedTab(_) => text.push('\t'),
        RunItem::Table(table) => {
            flush(text, output);
            let mut cells: Vec<_> = table.cells.iter().collect();
            cells.sort_by_key(|cell| (cell.row, cell.col));
            for cell in cells {
                for paragraph in &cell.paragraphs {
                    collect(paragraph, output);
                }
            }
            caption(&table.caption, output);
        }
        RunItem::Shape(shape) => {
            if !shape.paragraphs.is_empty() || shape.caption.is_some() {
                flush(text, output);
            }
            for paragraph in &shape.paragraphs {
                collect(paragraph, output);
            }
            for child in &shape.children {
                collect_item(&child.item, text, output);
            }
            caption(&shape.caption, output);
        }
        RunItem::Picture(picture) if picture.caption.is_some() => {
            flush(text, output);
            caption(&picture.caption, output);
        }
        RunItem::Note(note) => {
            flush(text, output);
            for paragraph in &note.paragraphs {
                collect(paragraph, output);
            }
        }
        _ => {}
    }
}

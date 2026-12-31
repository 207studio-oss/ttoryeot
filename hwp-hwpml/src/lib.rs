#![forbid(unsafe_code)]

mod body;
mod header;
mod notes;
mod shape;
#[cfg(test)]
mod spec_tests;

pub mod dom;
use dom::Node;
use hwp_model::{
    Document, DocumentInfo, Fatal, Metadata, ParseOptions, Parsed, Warning, WarningKind,
};
use std::borrow::Cow;

const MAX_XML_BYTES: usize = 64 * 1024 * 1024;
const MAX_GEOMETRY: f64 = 10_000_000.0;
pub const MAX_ID: usize = 4096;

pub fn has_signature(bytes: &[u8]) -> bool {
    use quick_xml::{events::Event, Reader};
    let prefix;
    let bytes = if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        let little = bytes[0] == 0xff;
        prefix = bytes[2..bytes.len().min(65536)]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|unit| {
                let value = if little {
                    u16::from_le_bytes(*unit)
                } else {
                    u16::from_be_bytes(*unit)
                };
                if value < 128 {
                    value as u8
                } else {
                    b'?'
                }
            })
            .collect::<Vec<_>>();
        prefix.as_slice()
    } else {
        bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes)
    };
    let mut reader = Reader::from_reader(bytes);
    loop {
        match reader.read_event() {
            Ok(Event::Start(node) | Event::Empty(node)) => {
                return node.local_name().as_ref() == "HWPML"
            }
            Ok(Event::Decl(_) | Event::Comment(_) | Event::PI(_) | Event::DocType(_)) => {}
            Ok(Event::Text(text)) if text.xml10_content().chars().all(char::is_whitespace) => {}
            _ => return false,
        }
    }
}

pub fn decode(bytes: &[u8]) -> Result<Cow<'_, [u8]>, Fatal> {
    if bytes.len() > MAX_XML_BYTES {
        return Err(Fatal::CorruptDocument(
            "HWPML XML size limit exceeded".into(),
        ));
    }
    let endian = if bytes.starts_with(&[0xff, 0xfe]) {
        Some(true)
    } else if bytes.starts_with(&[0xfe, 0xff]) {
        Some(false)
    } else {
        None
    };
    let Some(little) = endian else {
        return Ok(Cow::Borrowed(
            bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes),
        ));
    };
    let (units, rest) = bytes[2..].as_chunks::<2>();
    if !rest.is_empty() {
        return Err(Fatal::CorruptDocument("Truncated UTF-16 HWPML".into()));
    }
    let mut text = String::with_capacity((units.len() + units.len() / 2).min(MAX_XML_BYTES));
    for character in char::decode_utf16(units.iter().map(|unit| {
        if little {
            u16::from_le_bytes(*unit)
        } else {
            u16::from_be_bytes(*unit)
        }
    })) {
        text.push(character.map_err(|_| Fatal::CorruptDocument("Invalid UTF-16 HWPML".into()))?);
        if text.len() > MAX_XML_BYTES {
            return Err(Fatal::CorruptDocument(
                "Decoded HWPML size limit exceeded".into(),
            ));
        }
    }
    let start = text.len() - text.trim_start().len();
    if text[start..].starts_with("<?xml") {
        use quick_xml::{events::Event, Reader};
        let mut reader = Reader::from_str(&text[start..]);
        let event = reader
            .read_event()
            .map_err(|_| Fatal::CorruptDocument("Invalid HWPML XML declaration".into()))?;
        let Event::Decl(declaration) = event else {
            return Err(Fatal::CorruptDocument(
                "Invalid HWPML XML declaration".into(),
            ));
        };
        if declaration
            .version()
            .map_err(|_| Fatal::CorruptDocument("Invalid HWPML XML version".into()))?
            .as_ref()
            != "1.0"
        {
            return Err(Fatal::HwpmlUnsupported);
        }
        if declaration.encoding().transpose().is_err() {
            return Err(Fatal::CorruptDocument("Invalid HWPML XML encoding".into()));
        }
        let end = start + reader.buffer_position() as usize;
        text.replace_range(start..end, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    }
    Ok(Cow::Owned(text.into_bytes()))
}

pub fn encode_like(xml: &[u8], original: &[u8]) -> Result<Vec<u8>, Fatal> {
    let little = original.starts_with(&[0xff, 0xfe]);
    if !little && !original.starts_with(&[0xfe, 0xff]) {
        let mut output = Vec::new();
        if original.starts_with(&[0xef, 0xbb, 0xbf]) {
            output.extend_from_slice(&original[..3]);
        }
        output.extend_from_slice(xml);
        return Ok(output);
    }
    let mut text = std::str::from_utf8(xml).map_err(|_| Fatal::HwpmlUnsupported)?;
    let mut output = original[..2].to_vec();
    if text.trim_start().starts_with("<?xml") {
        let end = text.find("?>").ok_or(Fatal::HwpmlUnsupported)? + 2;
        let terminator = if little {
            [b'?', 0, b'>', 0]
        } else {
            [0, b'?', 0, b'>']
        };
        let original_end = (2..original.len().saturating_sub(3))
            .step_by(2)
            .find(|&start| original[start..].starts_with(&terminator))
            .ok_or(Fatal::HwpmlUnsupported)?
            + 4;
        output.extend_from_slice(&original[2..original_end]);
        text = &text[end..];
    }
    for unit in text.encode_utf16() {
        let bytes = if little {
            unit.to_le_bytes()
        } else {
            unit.to_be_bytes()
        };
        output.extend_from_slice(&bytes);
    }
    Ok(output)
}

pub fn parse(bytes: &[u8], options: &ParseOptions) -> Result<Parsed, Fatal> {
    let bytes = decode(bytes)?;
    let root = read_root(&bytes)?;
    let mut document = Document::default();
    let mut warnings = Vec::new();
    header::parse(&root, &mut document, &mut warnings);
    let body = root.first("BODY").ok_or(Fatal::NoReadableSection)?;
    let mut state = body::DocumentState::default();
    for (index, node) in body.all("SECTION").enumerate() {
        let section = body::read_section(
            node,
            index as u32,
            options.max_depth,
            &mut state,
            &mut warnings,
        );
        document.sections.push(section);
    }
    if document.sections.is_empty() {
        return Err(Fatal::NoReadableSection);
    }
    document.sanitize_non_finite();
    let summary = root.first("HEAD").and_then(|head| head.first("DOCSUMMARY"));
    let text = |key| {
        summary
            .and_then(|head| head.first(key))
            .and_then(|node| hwp_model::info::non_empty(&node.all_text()))
    };
    let info = DocumentInfo {
        version: root.attr("Version").map(str::to_owned),
        metadata: Metadata {
            title: text("TITLE"),
            author: text("AUTHOR"),
            subject: text("SUBJECT"),
            keywords: text("KEYWORDS"),
            comments: text("COMMENTS"),
            ..Metadata::default()
        },
        ..DocumentInfo::default()
    };
    Ok(Parsed {
        document,
        warnings,
        info,
    })
}

pub fn read_root(bytes: &[u8]) -> Result<Node, Fatal> {
    if bytes.len() > MAX_XML_BYTES {
        return Err(invalid_tree());
    }
    let mut preflight = Preflight::default();
    let mut failure = None;
    let root = dom::parse_hml_checked(bytes, &mut |event| {
        preflight
            .check(event)
            .map_err(|error| failure = Some(error))
            .ok()
    });
    if let Some(error) = failure {
        return Err(error);
    }
    let Some(root) = root else {
        check_tree(bytes)?;
        return Err(Fatal::CorruptDocument("Invalid HWPML XML".into()));
    };
    if root.name != "HWPML" {
        return Err(Fatal::NotHwp);
    }
    if root.depth_limited {
        return Err(Fatal::CorruptDocument(
            "HWPML XML depth limit exceeded".into(),
        ));
    }
    Ok(root)
}

pub use body::{parse_section, read_text_paragraph};
pub use header::font_faces;
pub use notes::NoteCounters;

pub fn read_style_header(head: Node) -> Document {
    let mut root = Node::new("HWPML");
    root.children.push(head);
    let mut document = Document::default();
    header::parse(&root, &mut document, &mut Vec::new());
    document.sanitize_non_finite();
    document
}

fn invalid_tree() -> Fatal {
    Fatal::CorruptDocument("Invalid or oversized HWPML XML tree".into())
}

#[derive(Default)]
struct Preflight {
    count: usize,
    attributes: usize,
    depth: usize,
}

impl Preflight {
    fn check(&mut self, event: &quick_xml::events::Event<'_>) -> Result<(), Fatal> {
        use quick_xml::events::Event;
        match event {
            Event::Start(node) => {
                self.count += 1;
                self.depth += 1;
                self.attributes += validate_attributes(node)?;
                if self.count > 100_000 || self.depth > 256 || self.attributes > 200_000 {
                    return Err(invalid_tree());
                }
            }
            Event::Empty(node) => {
                self.count += 1;
                self.attributes += validate_attributes(node)?;
                if self.count > 100_000 || self.depth >= 256 || self.attributes > 200_000 {
                    return Err(invalid_tree());
                }
            }
            Event::End(_) => {
                self.depth = self.depth.checked_sub(1).ok_or_else(invalid_tree)?;
            }
            Event::Text(text) if self.depth == 0 && !text.xml10_content().trim().is_empty() => {
                return Err(invalid_tree());
            }
            _ => {}
        }
        Ok(())
    }
}

fn check_tree(bytes: &[u8]) -> Result<(), Fatal> {
    use quick_xml::{events::Event, Reader};
    let mut reader = Reader::from_reader(bytes);
    let mut preflight = Preflight::default();
    loop {
        match reader.read_event().map_err(|_| invalid_tree())? {
            Event::Eof => return Ok(()),
            event => preflight.check(&event)?,
        }
    }
}

fn validate_attributes(node: &quick_xml::events::BytesStart<'_>) -> Result<usize, Fatal> {
    let invalid = || Fatal::CorruptDocument("Invalid or oversized HWPML attributes".into());
    let mut count = 0;
    for attribute in node.attributes() {
        count += 1;
        if count > 64 {
            return Err(invalid());
        }
        let attribute = attribute.map_err(|_| invalid())?;
        let name = attribute.key.local_name();
        let language_geometry = matches!(
            node.local_name().as_ref(),
            "RATIO" | "CHARSPACING" | "RELSIZE" | "CHAROFFSET"
        );
        if language_geometry
            || matches!(
                name.as_ref(),
                "Width"
                    | "Height"
                    | "Left"
                    | "Right"
                    | "Top"
                    | "Bottom"
                    | "Prev"
                    | "Next"
                    | "Indent"
                    | "LineSpacing"
                    | "HorzOffset"
                    | "VertOffset"
                    | "Header"
                    | "Footer"
                    | "Gutter"
                    | "CellSpacing"
                    | "CurWidth"
                    | "CurHeight"
                    | "OriWidth"
                    | "OriHeight"
                    | "XPos"
                    | "YPos"
                    | "StartX"
                    | "StartY"
                    | "EndX"
                    | "EndY"
                    | "X"
                    | "Y"
                    | "E1"
                    | "E2"
                    | "E3"
                    | "E4"
                    | "E5"
                    | "E6"
                    | "BaseUnit"
                    | "BaseLine"
                    | "Pos"
            )
        {
            let value = attribute
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .map_err(|_| invalid())?;
            let value = value
                .trim()
                .trim_end_matches("mm")
                .trim_end_matches("ch")
                .trim();
            if value.parse::<f64>().is_ok()
                && !dom::decode_number(value).is_some_and(|number| number.abs() <= MAX_GEOMETRY)
            {
                return Err(invalid());
            }
        }
    }
    Ok(count)
}

pub(crate) fn id(node: &Node, name: &str) -> i32 {
    node.int(name)
        .and_then(|n| i32::try_from(n).ok())
        .unwrap_or_default()
}

pub(crate) fn num(node: &Node, name: &str, default: f64) -> f64 {
    node.num(name)
        .filter(|value| value.abs() <= MAX_GEOMETRY)
        .unwrap_or(default)
}

pub(crate) fn flag(node: &Node, name: &str, default: bool) -> bool {
    node.attr(name).map_or(default, |_| node.bool(name))
}

pub(crate) fn upper(node: &Node, name: &str, default: &str) -> String {
    node.attr(name).unwrap_or(default).to_ascii_uppercase()
}

pub(crate) fn enum_name(node: &Node, name: &str, default: &str) -> String {
    pascal_to_screaming(node.attr(name).unwrap_or(default))
}

pub(crate) fn pascal_to_screaming(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed
        .bytes()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    {
        return trimmed.to_string();
    }
    let mut out = String::with_capacity(trimmed.len() + 4);
    let mut prev_lower_or_digit = false;
    for ch in trimmed.chars() {
        if ch == '_' || ch == '-' || ch == ' ' {
            if !out.ends_with('_') && !out.is_empty() {
                out.push('_');
            }
            prev_lower_or_digit = false;
            continue;
        }
        if ch.is_ascii_uppercase() && prev_lower_or_digit && !out.ends_with('_') {
            out.push('_');
        }
        out.push(ch.to_ascii_uppercase());
        prev_lower_or_digit = ch.is_ascii_lowercase() || ch.is_ascii_digit();
    }
    out
}

pub(crate) fn color(value: Option<&str>) -> Option<u32> {
    let text = value?.trim();
    if text.is_empty() || text.eq_ignore_ascii_case("none") {
        return None;
    }
    if let Some(hex) = text.strip_prefix('#') {
        let value = u32::from_str_radix(hex, 16).ok()?;
        return (value <= 0xffffff).then_some(value);
    }
    let value: u32 = text.parse().ok()?;
    (value <= 0xffffff)
        .then_some(((value & 0xff) << 16) | (value & 0xff00) | ((value >> 16) & 0xff))
}

pub(crate) fn unsupported(warnings: &mut Vec<Warning>, section: Option<u32>, name: &str) {
    if warnings.len() >= 128 {
        if warnings.len() == 128 {
            warnings.push(Warning::new(
                WarningKind::UnsupportedObject,
                None,
                "HWPML basic view: additional unsupported content warnings omitted",
            ));
        }
        return;
    }
    let detail = format!("HWPML basic view: {name} is not fully supported");
    if !warnings
        .iter()
        .any(|warning| warning.section == section && warning.detail == detail)
    {
        warnings.push(Warning::new(
            WarningKind::UnsupportedObject,
            section,
            detail,
        ));
    }
}

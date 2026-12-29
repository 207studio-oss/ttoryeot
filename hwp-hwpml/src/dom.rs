use std::collections::BTreeMap;

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

const MAX_XML_DEPTH: usize = 256;
const MAX_NUMBER: f64 = 2_147_483_648.0;
const LIVE_LIMIT: Size = Size {
    nodes: 2_000_000,
    attributes: 4_000_000,
};

#[derive(Clone, Copy, Default)]
struct Size {
    nodes: usize,
    attributes: usize,
}

#[derive(Clone, Copy)]
struct Live {
    held: Size,
    limit: Size,
}

impl Live {
    fn retain(&mut self, attributes: usize) -> Option<()> {
        self.held.nodes += 1;
        self.held.attributes += attributes;
        (self.held.nodes <= self.limit.nodes && self.held.attributes <= self.limit.attributes)
            .then_some(())
    }
}

pub(crate) fn decode_number(value: &str) -> Option<f64> {
    let value = value.trim();
    let number = match value.parse::<u32>() {
        Ok(unsigned) => f64::from(unsigned as i32),
        Err(_) => value.parse::<f64>().ok()?,
    };
    (number.is_finite() && number.abs() <= MAX_NUMBER).then_some(number)
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Node {
    pub name: String,
    pub attrs: BTreeMap<String, String>,
    pub children: Vec<Node>,
    pub text: String,
    pub depth_limited: bool,
    pub ordinal: Option<u32>,
    pub source_range: std::ops::Range<usize>,
}

impl Node {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            attrs: BTreeMap::new(),
            children: Vec::new(),
            text: String::new(),
            depth_limited: false,
            ordinal: None,
            source_range: 0..0,
        }
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.get(name).map(String::as_str)
    }

    pub fn int(&self, name: &str) -> Option<i64> {
        self.attr(name)?.trim().parse::<i64>().ok()
    }

    pub fn num(&self, name: &str) -> Option<f64> {
        decode_number(self.attr(name)?)
    }

    pub fn bool(&self, name: &str) -> bool {
        matches!(
            self.attr(name).map(str::to_ascii_lowercase).as_deref(),
            Some("1") | Some("true")
        )
    }

    pub fn first(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|child| child.name == name)
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.children.iter().filter(move |child| child.name == name)
    }

    pub fn find(&self, name: &str) -> Option<&Node> {
        for child in &self.children {
            if child.name == name {
                return Some(child);
            }
            if let Some(found) = child.find(name) {
                return Some(found);
            }
        }
        None
    }

    pub fn find_all<'a>(&'a self, name: &str, out: &mut Vec<&'a Node>) {
        for child in &self.children {
            if child.name == name {
                out.push(child);
            }
            child.find_all(name, out);
        }
    }

    pub fn all_text(&self) -> String {
        if self.name == "#text" {
            return self.text.clone();
        }
        let mut text = String::new();
        for child in &self.children {
            text.push_str(&child.all_text());
        }
        text
    }

    fn append_text(&mut self, value: &str, live: &mut Live) -> Option<()> {
        if value.is_empty() {
            return Some(());
        }
        if let Some(last) = self.children.last_mut() {
            if last.name == "#text" {
                last.text.push_str(value);
                return Some(());
            }
        }
        live.retain(0)?;
        let mut node = Node::new("#text");
        node.text.push_str(value);
        self.children.push(node);
        Some(())
    }
}

pub fn parse(data: &[u8]) -> Option<Node> {
    read(data, None, "p", LIVE_LIMIT)
}

pub fn parse_hml(data: &[u8]) -> Option<Node> {
    read(data, None, "P", LIVE_LIMIT)
}

pub fn for_each_root_child(data: &[u8], on_child: &mut dyn FnMut(&Node)) -> Option<bool> {
    read(data, Some(on_child), "p", LIVE_LIMIT).map(|root| root.depth_limited)
}

fn read(
    data: &[u8],
    mut on_child: Option<&mut dyn FnMut(&Node)>,
    paragraph_tag: &str,
    limit: Size,
) -> Option<Node> {
    let mut reader = Reader::from_reader(data);
    reader.config_mut().trim_text(false);
    let mut stack: Vec<Node> = Vec::new();
    let mut root: Option<Node> = None;
    let mut buffer = Vec::new();
    let mut skipped = Vec::new();
    let mut depth_limited = false;
    let mut paragraphs: u32 = 0;
    let streaming = on_child.is_some();
    let mut live = Live {
        held: Size::default(),
        limit,
    };
    let mut before_root_child = live;
    let mut number = |node: &mut Node, depth_limited: bool| {
        if node.name == paragraph_tag {
            node.ordinal = (!depth_limited).then_some(paragraphs);
            paragraphs = paragraphs.saturating_add(1);
        }
    };

    loop {
        let start = reader.buffer_position() as usize;
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Start(element)) => {
                if stack.len() >= MAX_XML_DEPTH {
                    reader.read_to_end_into(element.name(), &mut skipped).ok()?;
                    depth_limited = true;
                } else {
                    if stack.len() == 1 {
                        before_root_child = live;
                    }
                    let mut node = element_node(&element, &mut live)?;
                    number(&mut node, depth_limited);
                    node.source_range = start..reader.buffer_position() as usize;
                    stack.push(node);
                }
            }
            Ok(Event::Empty(element)) => {
                if stack.len() >= MAX_XML_DEPTH {
                    depth_limited = true;
                } else {
                    if stack.len() == 1 {
                        before_root_child = live;
                    }
                    let mut node = element_node(&element, &mut live)?;
                    number(&mut node, depth_limited);
                    node.source_range = start..reader.buffer_position() as usize;
                    attach(node, &mut stack, &mut root, &mut on_child)?;
                    if streaming && stack.len() == 1 {
                        live = before_root_child;
                    }
                }
            }
            Ok(Event::End(_)) => {
                let mut node = stack.pop()?;
                node.source_range.end = reader.buffer_position() as usize;
                attach(node, &mut stack, &mut root, &mut on_child)?;
                if streaming && stack.len() == 1 {
                    live = before_root_child;
                }
            }
            Ok(Event::Text(text)) => {
                let content = text.xml10_content();
                let decoded = quick_xml::escape::unescape(&content).ok()?;
                if let Some(parent) = stack.last_mut() {
                    parent.append_text(&decoded, &mut live)?;
                }
            }
            Ok(Event::CData(text)) => {
                if let Some(parent) = stack.last_mut() {
                    parent.append_text(&text.xml10_content(), &mut live)?;
                }
            }
            Ok(Event::GeneralRef(reference)) => {
                let name = reference.into_inner();
                let value = resolve_reference(&name)?;
                if let Some(parent) = stack.last_mut() {
                    parent.append_text(&value, &mut live)?;
                }
            }
            Ok(Event::Eof) => break,
            Ok(Event::Decl(_))
            | Ok(Event::Comment(_))
            | Ok(Event::PI(_))
            | Ok(Event::DocType(_)) => {}
            Err(_) => return None,
        }
        buffer.clear();
    }
    if stack.is_empty() {
        let mut root = root?;
        root.depth_limited = depth_limited;
        Some(root)
    } else {
        None
    }
}

fn element_node(element: &BytesStart<'_>, live: &mut Live) -> Option<Node> {
    let attribute_room = live.limit.attributes - live.held.attributes;
    let name = std::str::from_utf8(element.name().local_name().into_inner().as_bytes())
        .ok()?
        .to_string();
    let mut node = Node::new(name);
    for attribute in element.attributes() {
        let attribute = attribute.ok()?;
        let key = std::str::from_utf8(attribute.key.local_name().into_inner().as_bytes())
            .ok()?
            .to_string();
        let value = attribute
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .ok()?
            .into_owned();
        node.attrs.insert(key, value);
        if node.attrs.len() > attribute_room {
            return None;
        }
    }
    live.retain(node.attrs.len())?;
    Some(node)
}

fn attach(
    node: Node,
    stack: &mut [Node],
    root: &mut Option<Node>,
    on_child: &mut Option<&mut dyn FnMut(&Node)>,
) -> Option<()> {
    if let ([_], Some(on_child)) = (&*stack, on_child) {
        on_child(&node);
    } else if let Some(parent) = stack.last_mut() {
        parent.children.push(node);
    } else {
        if root.is_some() {
            return None;
        }
        *root = Some(node);
    }
    Some(())
}

pub fn resolve_reference(name: &str) -> Option<String> {
    if let Some(digits) = name.strip_prefix("#x") {
        let value = u32::from_str_radix(digits, 16).ok()?;
        return char::from_u32(value).map(|character| character.to_string());
    }
    if let Some(digits) = name.strip_prefix('#') {
        let value = digits.parse::<u32>().ok()?;
        return char::from_u32(value).map(|character| character.to_string());
    }
    let value = match name {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "apos" => "'",
        "quot" => "\"",
        _ => return None,
    };
    Some(value.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_children_arrive_one_by_one_like_the_full_tree() {
        let data = b"<r><a x=\"1\"><b/></a> <c/></r>";
        let mut seen = Vec::new();
        let depth_limited = for_each_root_child(data, &mut |node| seen.push(node.clone()));
        assert_eq!(depth_limited, Some(false));
        let full = parse(data).expect("xml");
        let elements = full.children.iter().filter(|node| node.name != "#text");
        assert_eq!(seen, elements.cloned().collect::<Vec<_>>());
    }

    #[test]
    fn wrapped_negatives_decode_and_unbounded_numbers_are_rejected() {
        assert_eq!(decode_number(" 4294967093 "), Some(-203.0));
        assert_eq!(decode_number("-2147483648"), Some(-2_147_483_648.0));
        for value in ["NaN", "inf", "-infinity", "1e300", "4294967296", "Column"] {
            assert_eq!(decode_number(value), None, "{value}");
        }
    }

    #[test]
    fn live_limits_count_only_retained_nodes_and_attributes() {
        let limit = Size {
            nodes: 8,
            attributes: 4,
        };
        let child = "<s x=\"1\"><a y=\"2\"/>t<b z=\"3\"></b></s>";
        let many = format!("<r>{}</r>", child.repeat(20));
        assert!(read(many.as_bytes(), None, "p", limit).is_none());
        let mut seen = 0;
        let mut count = |_: &Node| seen += 1;
        assert!(read(many.as_bytes(), Some(&mut count), "p", limit).is_some());
        assert_eq!(seen, 20);
        for oversized in [
            format!("<r><s>{}</s></r>", "<a/>".repeat(7)),
            format!("<r><s>{}</s></r>", "<a></a>".repeat(7)),
            "<r><s a=\"\" b=\"\" c=\"\" d=\"\" e=\"\"/></r>".to_string(),
        ] {
            assert!(read(oversized.as_bytes(), Some(&mut |_| {}), "p", limit).is_none());
        }
    }

    #[test]
    fn public_reader_refuses_more_than_two_million_live_nodes() {
        let data = format!("<r>{}</r>", "<a/>".repeat(LIVE_LIMIT.nodes));
        assert!(parse(data.as_bytes()).is_none());
    }

    #[test]
    fn local_names_and_mixed_text() {
        let node = parse(b"<a:root><b:t>x<c:tab/> y</b:t></a:root>").expect("xml");
        assert_eq!(node.name, "root");
        let text = node.find("t").expect("t");
        assert_eq!(text.children.len(), 3);
        assert_eq!(text.children[0].text, "x");
        assert_eq!(text.children[1].name, "tab");
        assert_eq!(text.children[2].text, " y");
    }

    #[test]
    fn first_descendant_wins() {
        let node = parse(b"<r><switch><case><margin>x</margin></case><default><margin>y</margin></default></switch></r>")
            .expect("xml");
        assert_eq!(node.find("margin").expect("margin").all_text(), "x");
    }

    #[test]
    fn depth_limit_preserves_parent_text_and_following_siblings() {
        let mut xml = "<root>".to_string();
        xml.push_str(&"<n>".repeat(MAX_XML_DEPTH - 1));
        xml.push_str("before<skip><n>omitted</n></skip><empty/>after");
        xml.push_str(&"</n>".repeat(MAX_XML_DEPTH - 1));
        xml.push_str("<sibling>last</sibling></root>");
        let root = parse(xml.as_bytes()).expect("partial XML tree");
        assert_eq!(root.all_text(), "beforeafterlast");
        assert!(root.depth_limited);
        assert!(root.find("skip").is_none());
        assert!(root.find("empty").is_none());
        assert_eq!(root.first("sibling").expect("sibling").all_text(), "last");
    }

    #[test]
    fn content_at_depth_limit_is_preserved() {
        let xml = format!(
            "{}text{}",
            "<n>".repeat(MAX_XML_DEPTH),
            "</n>".repeat(MAX_XML_DEPTH)
        );
        let root = parse(xml.as_bytes()).expect("complete XML tree");
        assert_eq!(root.all_text(), "text");
        assert!(!root.depth_limited);
    }

    #[test]
    fn unterminated_skipped_subtree_is_invalid_xml() {
        let xml = format!("{}<skip>", "<n>".repeat(MAX_XML_DEPTH));
        assert!(parse(xml.as_bytes()).is_none());
    }
}

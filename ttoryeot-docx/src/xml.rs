use quick_xml::Reader;
use quick_xml::events::Event;

const MAX_XML_BYTES: usize = 64 * 1024 * 1024;
const MAX_DEPTH: usize = 256;
const MAX_NODES: usize = 500_000;

#[derive(Debug, Clone, Default)]
pub struct Node {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub text: String,
    pub children: Vec<Node>,
}

impl Node {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn first(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> {
        self.children.iter().filter(move |c| c.name == name)
    }

    pub fn all_text(&self) -> String {
        let mut out = String::new();
        self.collect_text(&mut out);
        out
    }

    fn collect_text(&self, out: &mut String) {
        if self.name == "#text" {
            out.push_str(&self.text);
        }
        for child in &self.children {
            child.collect_text(out);
        }
    }

    pub fn find(&self, name: &str) -> Option<&Node> {
        if self.name == name {
            return Some(self);
        }
        for child in &self.children {
            if let Some(found) = child.find(name) {
                return Some(found);
            }
        }
        None
    }

    pub fn find_all<'a>(&'a self, name: &str, out: &mut Vec<&'a Node>) {
        if self.name == name {
            out.push(self);
        }
        for child in &self.children {
            child.find_all(name, out);
        }
    }
}

pub fn parse_xml(bytes: &[u8]) -> Option<Node> {
    if bytes.len() > MAX_XML_BYTES {
        return None;
    }
    let slice = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let mut reader = Reader::from_reader(slice);
    reader.config_mut().trim_text(false);
    let mut stack: Vec<Node> = Vec::new();
    let mut root: Option<Node> = None;
    let mut count = 0usize;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                count += 1;
                if count > MAX_NODES || stack.len() >= MAX_DEPTH {
                    return None;
                }
                stack.push(build_node(&e));
            }
            Ok(Event::Empty(e)) => {
                count += 1;
                if count > MAX_NODES || stack.len() >= MAX_DEPTH {
                    return None;
                }
                let node = build_node(&e);
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(node);
                } else {
                    root = Some(node);
                }
            }
            Ok(Event::Text(t)) => {
                if let Some(parent) = stack.last_mut() {
                    let content = t.xml10_content();
                    let unescaped = quick_xml::escape::unescape(&content);
                    let text: &str = unescaped.as_deref().unwrap_or(content.as_ref());
                    if !text.is_empty() {
                        push_text(parent, text);
                    }
                }
            }
            Ok(Event::GeneralRef(r)) => {
                if let Some(parent) = stack.last_mut() {
                    let raw = r.into_inner();
                    if let Some(s) = resolve_ref(&raw) {
                        push_text(parent, &s);
                    }
                }
            }
            Ok(Event::CData(c)) => {
                if let Some(parent) = stack.last_mut() {
                    let decoded = c.xml10_content();
                    if !decoded.is_empty() {
                        push_text(parent, &decoded);
                    }
                }
            }
            Ok(Event::End(_)) => {
                if let Some(node) = stack.pop() {
                    if let Some(parent) = stack.last_mut() {
                        parent.children.push(node);
                    } else {
                        root = Some(node);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => return None,
            _ => {}
        }
    }
    root
}

fn push_text(parent: &mut Node, text: &str) {
    if let Some(last) = parent.children.last_mut().filter(|c| c.name == "#text") {
        last.text.push_str(text);
    } else {
        parent.children.push(Node {
            name: "#text".to_string(),
            attrs: Vec::new(),
            text: text.to_string(),
            children: Vec::new(),
        });
    }
}

fn resolve_ref(name: &str) -> Option<String> {
    if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
        return u32::from_str_radix(hex, 16)
            .ok()
            .and_then(char::from_u32)
            .map(|c| c.to_string());
    }
    if let Some(dec) = name.strip_prefix('#') {
        return dec
            .parse::<u32>()
            .ok()
            .and_then(char::from_u32)
            .map(|c| c.to_string());
    }
    quick_xml::escape::resolve_xml_entity(name).map(str::to_string)
}

fn build_node(e: &quick_xml::events::BytesStart<'_>) -> Node {
    let name = e.local_name().as_ref().to_string();
    let mut attrs = Vec::new();
    for attr in e.attributes().flatten() {
        let key = attr.key.local_name().as_ref().to_string();
        let val = attr
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map_or_else(|_| attr.value.as_ref().to_string(), |v| v.into_owned());
        attrs.push((key, val));
    }
    Node {
        name,
        attrs,
        text: String::new(),
        children: Vec::new(),
    }
}

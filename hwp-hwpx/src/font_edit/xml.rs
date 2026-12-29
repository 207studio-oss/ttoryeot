use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Range;

use quick_xml::events::Event;
use quick_xml::name::ResolveResult;
use quick_xml::NsReader;

use super::{invalid_xml, EditError, Edits};

pub(super) struct Attribute {
    name: String,
    namespace: Option<String>,
    value: String,
    range: Range<usize>,
}

pub(super) enum Child {
    Element(Element),
    Text {
        value: String,
        range: Range<usize>,
        splittable: bool,
    },
    Markup(Range<usize>),
}

impl Child {
    pub(super) fn range(&self) -> Range<usize> {
        match self {
            Self::Element(node) => node.range(),
            Self::Text { range, .. } | Self::Markup(range) => range.clone(),
        }
    }
}

pub(super) struct Element {
    pub(super) name: String,
    namespace: Option<String>,
    pub(super) opening: Range<usize>,
    pub(super) closing: Range<usize>,
    attrs: Vec<Attribute>,
    pub(super) children: Vec<Child>,
}

impl Element {
    pub(super) fn local(&self) -> &str {
        local(&self.name)
    }

    pub(super) fn qualified(&self, local: &str) -> String {
        self.name.rsplit_once(':').map_or_else(
            || local.to_owned(),
            |(prefix, _)| format!("{prefix}:{local}"),
        )
    }

    pub(super) fn range(&self) -> Range<usize> {
        self.opening.start..self.closing.end
    }

    pub(super) fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|attr| attr.name == name)
            .map(|attr| attr.value.as_str())
    }

    pub(super) fn number(&self, name: &str) -> Option<i32> {
        self.attr(name)?.trim().parse().ok()
    }

    pub(super) fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|child| match child {
            Child::Element(node) => Some(node),
            _ => None,
        })
    }

    pub(super) fn named<'b>(&'b self, name: &'b str) -> impl Iterator<Item = &'b Element> {
        self.elements().filter(move |node| node.local() == name)
    }

    pub(super) fn walk(&self) -> impl Iterator<Item = &Element> {
        let mut pending = vec![self];
        std::iter::from_fn(move || {
            let next = pending.pop()?;
            let children = next.children.iter().rev().filter_map(|child| match child {
                Child::Element(node) => Some(node),
                _ => None,
            });
            pending.extend(children);
            Some(next)
        })
    }

    pub(super) fn text(&self) -> String {
        let mut text = String::new();
        for child in &self.children {
            match child {
                Child::Text { value, .. } => text.push_str(value),
                Child::Element(node) => text.push_str(&node.text()),
                Child::Markup(_) => {}
            }
        }
        text
    }

    pub(super) fn set(&self, edits: &mut Edits<'_>, name: &str, value: &str) {
        if let Some(attr) = self.attrs.iter().find(|attr| attr.name == name) {
            if value != attr.value {
                edits.replace(attr.range.clone(), escape(value));
            }
        } else {
            let at = self.opening.end - if self.closing.is_empty() { 2 } else { 1 };
            edits.replace(at..at, format!(" {name}=\"{}\"", escape(value)));
        }
    }

    pub(super) fn append(&self, edits: &mut Edits<'_>, children: String) {
        let at = self.closing.start;
        if self.closing.is_empty() {
            edits.replace(at - 2..at, format!(">{children}</{}>", self.name));
        } else {
            edits.replace(at..at, children);
        }
    }

    pub(super) fn signature(
        &self,
        ignore_id: bool,
        fonts: &BTreeMap<usize, BTreeMap<&str, i32>>,
    ) -> Signature {
        let mut attrs: Attributes = self
            .attrs
            .iter()
            .filter(|attr| {
                !(attr.name == "xmlns"
                    || attr.name.starts_with("xmlns:")
                    || ignore_id && attr.name == "id")
            })
            .map(|attr| {
                (
                    (attr.namespace.clone(), local(&attr.name).to_owned()),
                    attr.value.clone(),
                )
            })
            .collect();
        if let Some(fonts) = fonts.get(&self.opening.start) {
            for (language, id) in fonts {
                attrs.insert((None, (*language).to_owned()), id.to_string());
            }
        }
        Signature::Element(
            self.namespace.clone(),
            self.local().to_owned(),
            attrs,
            self.children
                .iter()
                .filter_map(|child| match child {
                    Child::Element(node) => Some(node.signature(false, fonts)),
                    Child::Text { value, .. } if !value.trim().is_empty() => {
                        Some(Signature::Text(value.clone()))
                    }
                    _ => None,
                })
                .collect(),
        )
    }
}

type Attributes = BTreeMap<(Option<String>, String), String>;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Signature {
    Element(Option<String>, String, Attributes, Vec<Signature>),
    Text(String),
}

fn local(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, local)| local)
}

pub(super) fn escape(text: &str) -> String {
    quick_xml::escape::escape(text).replace('\r', "&#13;")
}

fn namespace(resolved: ResolveResult<'_>) -> Option<String> {
    match resolved {
        ResolveResult::Bound(uri) => Some(uri.into_inner().to_owned()),
        ResolveResult::Unknown(prefix) => Some(format!(":{prefix}")),
        ResolveResult::Unbound => None,
    }
}

pub(super) fn parse(data: &[u8]) -> Result<Element, EditError> {
    let mut reader = NsReader::from_reader(data);
    let mut stack: Vec<Element> = Vec::new();
    let mut root = None;
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event().map_err(|_| invalid_xml())?;
        let end = reader.buffer_position() as usize;
        let range = start..end;
        let child = match event {
            Event::Start(ref tag) | Event::Empty(ref tag) => {
                if stack.len() >= 256 {
                    return Err(invalid_xml());
                }
                let name = tag.name().into_inner().to_owned();
                let mut attrs = Vec::new();
                for attr in tag.attributes() {
                    let attr = attr.map_err(|_| invalid_xml())?;
                    let name = attr.key.into_inner().to_owned();
                    let Cow::Borrowed(raw) = &attr.value else {
                        return Err(invalid_xml());
                    };
                    let start = raw.as_ptr() as usize - data.as_ptr() as usize;
                    let value = attr
                        .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                        .map_err(|_| invalid_xml())?
                        .into_owned();
                    attrs.push(Attribute {
                        name,
                        namespace: namespace(reader.resolver().resolve_attribute(attr.key).0),
                        value,
                        range: start..start + raw.len(),
                    });
                }
                let node = Element {
                    name,
                    namespace: namespace(reader.resolver().resolve_element(tag.name()).0),
                    opening: range,
                    closing: end..end,
                    attrs,
                    children: Vec::new(),
                };
                if matches!(event, Event::Start(_)) {
                    stack.push(node);
                    continue;
                }
                Child::Element(node)
            }
            Event::End(_) => {
                let mut node = stack.pop().ok_or_else(invalid_xml)?;
                node.closing = range;
                Child::Element(node)
            }
            Event::Text(text) => Child::Text {
                value: quick_xml::escape::unescape(&text.xml10_content())
                    .map_err(|_| invalid_xml())?
                    .into_owned(),
                range,
                splittable: true,
            },
            Event::CData(text) => Child::Text {
                value: text.xml10_content().into_owned(),
                range,
                splittable: true,
            },
            Event::GeneralRef(reference) => Child::Text {
                value: super::super::dom::resolve_reference(&reference.into_inner())
                    .ok_or_else(invalid_xml)?,
                range,
                splittable: false,
            },
            Event::Eof => break,
            _ => Child::Markup(range),
        };
        if let Some(parent) = stack.last_mut() {
            parent.children.push(child);
        } else if let Child::Element(node) = child {
            if root.replace(node).is_some() {
                return Err(invalid_xml());
            }
        }
    }
    if !stack.is_empty() {
        return Err(invalid_xml());
    }
    root.ok_or_else(invalid_xml)
}

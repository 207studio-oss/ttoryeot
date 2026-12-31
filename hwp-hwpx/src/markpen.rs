use std::collections::BTreeMap;

use hwp_model::model::{Markpen, RunItem, TrackMark};

use super::dom::Node;
use super::header::color;

fn is_marker(name: &str) -> bool {
    matches!(
        name,
        "markpenBegin" | "markpenEnd" | "deleteBegin" | "insertBegin" | "deleteEnd" | "insertEnd"
    )
}

#[derive(Default)]
pub(super) struct Markpens {
    position: u32,
    open: Vec<Option<(u32, u32)>>,
    ranges: Vec<Markpen>,
    malformed: bool,
    unmarked: bool,
    open_tracks: BTreeMap<(String, bool), Vec<u32>>,
    tracks: Vec<TrackMark>,
}

impl Markpens {
    pub fn for_paragraph(paragraph: &Node) -> Self {
        let marked = paragraph
            .all("run")
            .flat_map(|run| &run.children)
            .any(|child| {
                is_marker(&child.name)
                    || (child.name == "t" && child.children.iter().any(|c| is_marker(&c.name)))
            });
        Self {
            unmarked: !marked,
            ..Self::default()
        }
    }

    pub fn marker(&mut self, node: &Node) -> bool {
        match node.name.as_str() {
            "markpenBegin" => {
                let color = color(node.attr("color"));
                self.malformed |= color.is_none();
                self.open.push(color.map(|color| (self.position, color)));
            }
            "markpenEnd" => match self.open.pop() {
                Some(Some((start, color))) => self.ranges.push(Markpen {
                    start,
                    end: self.position,
                    color,
                }),
                Some(None) => {}
                None => self.malformed = true,
            },
            "deleteBegin" | "insertBegin" => {
                let id = node.attr("Id").unwrap_or_default().to_string();
                let insert = node.name == "insertBegin";
                self.open_tracks
                    .entry((id, insert))
                    .or_default()
                    .push(self.position);
            }
            "deleteEnd" | "insertEnd" => {
                let id = node.attr("Id").unwrap_or_default().to_string();
                let insert = node.name == "insertEnd";
                let start = self
                    .open_tracks
                    .get_mut(&(id, insert))
                    .and_then(Vec::pop)
                    .unwrap_or(0);
                self.push_track(start, self.position, insert);
            }
            _ => return false,
        }
        true
    }

    pub fn advance(&mut self, items: &[RunItem]) {
        if self.unmarked {
            return;
        }
        for item in items {
            let width = match item {
                RunItem::Text(text) => text.encode_utf16().count(),
                RunItem::LineBreak => 1,
                RunItem::Skip(width) => usize::try_from(*width).unwrap_or(0),
                RunItem::Tab
                | RunItem::SizedTab(_)
                | RunItem::FormattedTab(_)
                | RunItem::Table(_)
                | RunItem::Picture(_)
                | RunItem::Shape(_)
                | RunItem::AutoNum(_)
                | RunItem::Control(_)
                | RunItem::Compose(_)
                | RunItem::Note(_)
                | RunItem::Header { .. }
                | RunItem::Footer { .. }
                | RunItem::PageHiding { .. }
                | RunItem::NewNum(_)
                | RunItem::PageNum { .. } => 8,
            };
            self.position = self
                .position
                .saturating_add(u32::try_from(width).unwrap_or(u32::MAX));
        }
    }

    fn push_track(&mut self, start: u32, end: u32, insert: bool) {
        if end > start {
            self.tracks.push(TrackMark { start, end, insert });
        }
    }

    pub fn finish(mut self) -> (Vec<Markpen>, Vec<TrackMark>, bool) {
        let mut unclosed: Vec<(u32, bool)> = std::mem::take(&mut self.open_tracks)
            .into_iter()
            .flat_map(|((_, insert), starts)| starts.into_iter().map(move |start| (start, insert)))
            .collect();
        unclosed.sort_unstable();
        for (start, insert) in unclosed {
            self.push_track(start, self.position, insert);
        }
        (
            self.ranges,
            self.tracks,
            self.malformed || !self.open.is_empty(),
        )
    }
}

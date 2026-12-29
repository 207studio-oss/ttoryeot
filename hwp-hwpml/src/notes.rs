use hwp_model::{Note, Paragraph, RunItem, Section};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NoteCounters {
    pub(crate) note_seq: i32,
    pub(crate) footnote_number: i32,
    pub(crate) endnote_number: i32,
}

impl NoteCounters {
    pub fn after(preceding: &[Section]) -> Self {
        let mut notes = Vec::new();
        for paragraphs in preceding.iter().flat_map(Section::paragraph_lists) {
            collect(paragraphs, &mut notes);
        }
        notes.sort_by_key(|note| note.seq);
        let last_number = |endnote| {
            notes
                .iter()
                .rfind(|note| note.endnote == endnote)
                .map_or(0, |note| note.number)
        };
        Self {
            note_seq: notes.last().map_or(0, |note| note.seq),
            footnote_number: last_number(false),
            endnote_number: last_number(true),
        }
    }
}

fn collect<'a>(paragraphs: &'a [Paragraph], notes: &mut Vec<&'a Note>) {
    for item in paragraphs
        .iter()
        .flat_map(|paragraph| &paragraph.runs)
        .flat_map(|run| &run.items)
    {
        collect_item(item, notes);
    }
}

fn collect_item<'a>(item: &'a RunItem, notes: &mut Vec<&'a Note>) {
    let caption = match item {
        RunItem::Note(note) => {
            notes.push(note);
            collect(&note.paragraphs, notes);
            None
        }
        RunItem::Header { paragraphs, .. } | RunItem::Footer { paragraphs, .. } => {
            collect(paragraphs, notes);
            None
        }
        RunItem::Table(table) => {
            for cell in &table.cells {
                collect(&cell.paragraphs, notes);
            }
            table.caption.as_ref()
        }
        RunItem::Picture(picture) => picture.caption.as_ref(),
        RunItem::Shape(shape) => {
            collect(&shape.paragraphs, notes);
            for child in &shape.children {
                collect_item(&child.item, notes);
            }
            shape.caption.as_ref()
        }
        RunItem::Text(_)
        | RunItem::Tab
        | RunItem::SizedTab(_)
        | RunItem::FormattedTab(_)
        | RunItem::LineBreak
        | RunItem::AutoNum(_)
        | RunItem::Control(_)
        | RunItem::Compose(_)
        | RunItem::Skip(_)
        | RunItem::PageHiding { .. }
        | RunItem::NewNum(_)
        | RunItem::PageNum { .. } => None,
    };
    if let Some(caption) = caption {
        collect(&caption.paragraphs, notes);
    }
}

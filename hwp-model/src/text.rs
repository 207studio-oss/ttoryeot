use crate::model::{Caption, Document, RunItem};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TextSummary {
    pub tables: usize,
    pub pictures: usize,
    pub paragraphs: Vec<String>,
    pub char_prs: std::collections::BTreeMap<i32, std::collections::BTreeSet<char>>,
}

pub fn text_summary(document: &Document) -> TextSummary {
    let mut summary = TextSummary::default();
    let mut master_pages = TextSummary::default();
    for section in &document.sections {
        paragraphs(&section.paragraphs, &mut summary);
        for master in &section.master_pages {
            paragraphs(&master.paragraphs, &mut master_pages);
        }
    }
    for (char_pr_id, chars) in master_pages.char_prs {
        summary
            .char_prs
            .entry(char_pr_id)
            .or_default()
            .extend(chars);
    }
    summary.char_prs.retain(|_, chars| !chars.is_empty());
    summary
}

fn paragraphs(values: &[crate::model::Paragraph], summary: &mut TextSummary) {
    for paragraph in values {
        let mut line = String::new();
        for run in &paragraph.runs {
            for item in &run.items {
                let text = match item {
                    RunItem::Text(text) => Some(text.as_str()),
                    RunItem::Compose(compose) => Some(compose.text.as_str()),
                    _ => None,
                };
                if let Some(text) = text {
                    let chars = text.chars().filter(|ch| !ch.is_whitespace());
                    let used = summary.char_prs.entry(run.char_pr_id).or_default();
                    used.extend(chars);
                }
            }
            for item in &run.items {
                item_text(item, &mut line, summary);
            }
        }
        summary.paragraphs.push(line);
        for memo in &paragraph.memos {
            paragraphs(&memo.paragraphs, summary);
        }
    }
}

fn item_text(item: &RunItem, line: &mut String, summary: &mut TextSummary) {
    match item {
        RunItem::Text(value) => line.push_str(value),
        RunItem::Compose(compose) => line.push_str(&compose.text),
        RunItem::Tab | RunItem::SizedTab(_) | RunItem::FormattedTab(_) => line.push('\t'),
        RunItem::LineBreak => line.push('\n'),
        RunItem::Table(table) => {
            summary.tables += 1;
            caption(&table.caption, summary);
            for cell in &table.cells {
                paragraphs(&cell.paragraphs, summary);
            }
        }
        RunItem::Picture(picture) => {
            summary.pictures += 1;
            caption(&picture.caption, summary);
        }
        RunItem::Shape(shape) => {
            caption(&shape.caption, summary);
            paragraphs(&shape.paragraphs, summary);
            for child in &shape.children {
                item_text(&child.item, line, summary);
            }
        }
        RunItem::Note(note) => paragraphs(&note.paragraphs, summary),
        RunItem::Header {
            paragraphs: value, ..
        }
        | RunItem::Footer {
            paragraphs: value, ..
        } => {
            paragraphs(value, summary);
        }
        RunItem::AutoNum(_)
        | RunItem::Control(_)
        | RunItem::Skip(_)
        | RunItem::PageHiding { .. }
        | RunItem::NewNum(_)
        | RunItem::PageNum { .. } => {}
    }
}

fn caption(caption: &Option<Caption>, summary: &mut TextSummary) {
    if let Some(caption) = caption {
        paragraphs(&caption.paragraphs, summary);
    }
}

#[cfg(test)]
mod tests {
    use super::text_summary;
    use crate::model::{Compose, Document, MasterPage, Paragraph, Run, RunItem, Section};

    fn paragraph(char_pr_id: i32, items: Vec<RunItem>) -> Paragraph {
        Paragraph {
            runs: vec![Run {
                char_pr_id,
                items,
                ..Run::default()
            }],
            ..Paragraph::default()
        }
    }

    #[test]
    fn line_break_preserves_newline_within_paragraph() {
        let items = vec![
            RunItem::Text("one".into()),
            RunItem::LineBreak,
            RunItem::Text("two".into()),
        ];
        let document = Document {
            sections: vec![Section {
                paragraphs: vec![paragraph(1, items)],
                ..Section::default()
            }],
            ..Document::default()
        };
        assert_eq!(text_summary(&document).paragraphs, ["one\ntwo"]);
    }

    #[test]
    fn master_pages_and_composed_text_count_only_toward_character_usage() {
        let compose = RunItem::Compose(Box::new(Compose {
            text: "나".into(),
            ..Compose::default()
        }));
        let document = Document {
            sections: vec![Section {
                paragraphs: vec![paragraph(1, vec![RunItem::Text("가".into()), compose])],
                master_pages: vec![MasterPage {
                    applies: "BOTH".into(),
                    paragraphs: vec![paragraph(
                        2,
                        vec![
                            RunItem::Text("다".into()),
                            RunItem::Table(Box::default()),
                            RunItem::Picture(Box::default()),
                        ],
                    )],
                }],
                ..Section::default()
            }],
            ..Document::default()
        };
        let summary = text_summary(&document);
        assert_eq!(summary.char_prs[&1], ['가', '나'].into());
        assert_eq!(summary.char_prs[&2], ['다'].into());
        assert_eq!(summary.paragraphs, ["가나"]);
        assert_eq!((summary.tables, summary.pictures), (0, 0));
    }
}

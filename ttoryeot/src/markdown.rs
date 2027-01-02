use std::collections::{BTreeMap, BTreeSet, HashMap};

use hwp_core::{Document, ParaPr, Paragraph, RunItem, Table};

const MAX_GRID_CELLS: usize = 1 << 20;
const MAX_HEADING_LEVEL: i32 = 6;

pub fn code_span(text: &str) -> String {
    let longest = text.split(|ch| ch != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest + 1);
    let pad = if text.starts_with('`') || text.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{text}{pad}{fence}")
}

pub fn write_all(document: &Document) -> String {
    let mut writer = Writer::new(document);
    for section in &document.sections {
        for paragraph in &section.paragraphs {
            writer.paragraph(paragraph);
        }
    }
    finish(writer)
}

pub(crate) fn write(document: &Document, wanted: &HashMap<usize, BTreeSet<usize>>) -> String {
    let mut writer = Writer::new(document);
    for (index, section) in document.sections.iter().enumerate() {
        let Some(paragraphs) = wanted.get(&index) else {
            continue;
        };
        for paragraph in paragraphs {
            if let Some(paragraph) = section.paragraphs.get(*paragraph) {
                writer.paragraph(paragraph);
            }
        }
    }
    finish(writer)
}

fn finish(writer: Writer<'_>) -> String {
    let mut out = writer.blocks.join("\n\n");
    for (index, note) in writer.notes.iter().enumerate() {
        out.push_str(&format!("\n\n[^{}]: {note}", index + 1));
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

struct Writer<'a> {
    para_prs: HashMap<i32, &'a ParaPr>,
    blocks: Vec<String>,
    notes: Vec<String>,
    grid_cells_left: usize,
}

impl<'a> Writer<'a> {
    fn new(document: &'a Document) -> Self {
        Self {
            para_prs: document.para_prs.iter().map(|pr| (pr.id, pr)).collect(),
            blocks: Vec::new(),
            notes: Vec::new(),
            grid_cells_left: MAX_GRID_CELLS,
        }
    }

    fn paragraph(&mut self, paragraph: &Paragraph) {
        let mut line = String::new();
        if let Some(head) = paragraph
            .head_text
            .as_deref()
            .filter(|head| !head.is_empty())
        {
            line.push_str(&escape(head));
            line.push(' ');
        }
        let mut heading = self.heading(paragraph);
        for item in paragraph.runs.iter().flat_map(|run| &run.items) {
            let block = match item {
                RunItem::Table(table) => {
                    let mut block = self.table(table);
                    self.append_caption(table, &mut block, "\n\n");
                    block
                }
                RunItem::Shape(shape) if shape.equation.is_some() => {
                    self.inline(item, &mut line);
                    continue;
                }
                RunItem::Picture(_) | RunItem::Shape(_) => {
                    let mut block = String::new();
                    self.inline(item, &mut block);
                    block
                }
                _ => {
                    self.inline(item, &mut line);
                    continue;
                }
            };
            if !block.trim().is_empty() {
                self.flush_line(&mut line, &mut heading);
                self.blocks.push(block);
            }
        }
        self.flush_line(&mut line, &mut heading);
    }

    fn flush_line(&mut self, line: &mut String, heading: &mut String) {
        if !line.trim().is_empty() {
            self.blocks.push(std::mem::take(heading) + line.trim());
        }
        line.clear();
    }

    fn append_caption(&mut self, table: &Table, block: &mut String, separator: &str) {
        if let Some(caption) = &table.caption {
            let text = self.flat(&caption.paragraphs);
            if !text.is_empty() {
                if !block.is_empty() {
                    block.push_str(separator);
                }
                block.push_str(&text);
            }
        }
    }

    fn heading(&self, paragraph: &Paragraph) -> String {
        match self.para_prs.get(&paragraph.para_pr_id) {
            Some(pr) if pr.heading_type == "OUTLINE" => {
                let level = pr
                    .heading_level
                    .saturating_add(1)
                    .clamp(1, MAX_HEADING_LEVEL);
                format!("{} ", "#".repeat(level as usize))
            }
            _ => String::new(),
        }
    }

    fn inline(&mut self, item: &RunItem, out: &mut String) {
        match item {
            RunItem::Text(text) => out.push_str(&escape(text)),
            RunItem::Compose(compose) => out.push_str(&escape(&compose.text)),
            RunItem::Tab | RunItem::SizedTab(_) | RunItem::FormattedTab(_) => out.push(' '),
            RunItem::LineBreak => out.push_str("  \n"),
            RunItem::Table(table) => {
                let cells: Vec<String> = table
                    .cells
                    .iter()
                    .map(|cell| self.flat(&cell.paragraphs))
                    .collect();
                let mut block = cells.join(" / ");
                self.append_caption(table, &mut block, "<br>");
                out.push_str(&block);
            }
            RunItem::Picture(picture) => {
                let caption = picture
                    .caption
                    .as_ref()
                    .map(|caption| self.flat(&caption.paragraphs))
                    .filter(|caption| !caption.is_empty());
                match caption {
                    Some(caption) => out.push_str(&format!("[그림: {caption}]")),
                    None => out.push_str("[그림]"),
                }
            }
            RunItem::Shape(shape) => {
                let mut parts = Vec::new();
                if let Some(equation) = &shape.equation {
                    parts.push(code_span(&equation.script));
                }
                if let Some(caption) = &shape.caption {
                    parts.push(self.flat(&caption.paragraphs));
                }
                parts.push(self.flat(&shape.paragraphs));
                for child in &shape.children {
                    let mut text = String::new();
                    self.inline(&child.item, &mut text);
                    parts.push(text);
                }
                parts.retain(|part| !part.trim().is_empty());
                out.push_str(&parts.join(" "));
            }
            RunItem::Note(note) => {
                let text = self.flat(&note.paragraphs);
                self.notes.push(text);
                out.push_str(&format!("[^{}]", self.notes.len()));
            }
            RunItem::AutoNum(_)
            | RunItem::Control(_)
            | RunItem::Skip(_)
            | RunItem::Header { .. }
            | RunItem::Footer { .. }
            | RunItem::PageHiding { .. }
            | RunItem::NewNum(_)
            | RunItem::PageNum { .. } => {}
        }
    }

    fn flat(&mut self, paragraphs: &[Paragraph]) -> String {
        let mut lines = Vec::new();
        for paragraph in paragraphs {
            let mut line = String::new();
            for run in &paragraph.runs {
                for item in &run.items {
                    self.inline(item, &mut line);
                }
            }
            let line = line.trim().to_string();
            if !line.is_empty() {
                lines.push(line);
            }
        }
        lines.join("<br>").replace("  \n", "<br>")
    }

    fn table(&mut self, table: &Table) -> String {
        let mut grid: BTreeMap<(i32, i32), String> = BTreeMap::new();
        for cell in &table.cells {
            let text = self.flat(&cell.paragraphs).replace('|', "\\|");
            grid.insert((cell.row, cell.col), text);
        }
        let rows: BTreeSet<i32> = grid.keys().map(|key| key.0).collect();
        let cols: BTreeSet<i32> = grid.keys().map(|key| key.1).collect();
        let Some(left) = self
            .grid_cells_left
            .checked_sub(rows.len().saturating_mul(cols.len()))
        else {
            return grid.into_values().collect::<Vec<_>>().join("\n\n");
        };
        self.grid_cells_left = left;
        let mut lines = Vec::new();
        for (index, row) in rows.iter().enumerate() {
            let cells: Vec<&str> = cols
                .iter()
                .map(|col| grid.get(&(*row, *col)).map_or("", String::as_str))
                .collect();
            lines.push(format!("| {} |", cells.join(" | ")));
            if index == 0 {
                lines.push(format!("|{}", " --- |".repeat(cols.len())));
            }
        }
        lines.join("\n")
    }
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if matches!(ch, '\\' | '*' | '_' | '`' | '[' | ']' | '<' | '&') {
            out.push('\\');
        }
        out.push(ch);
    }
    if out.starts_with(['#', '>', '-', '+', '|', '~', '=']) {
        out.insert(0, '\\');
    }
    out
}

#[cfg(test)]
mod tests {
    use hwp_core::{Caption, Cell, Equation, Note, Run, Section, Shape};

    use super::*;

    fn text(value: &str) -> Paragraph {
        Paragraph {
            runs: vec![Run {
                items: vec![RunItem::Text(value.to_string())],
                ..Run::default()
            }],
            ..Paragraph::default()
        }
    }

    fn with(item: RunItem) -> Paragraph {
        Paragraph {
            runs: vec![Run {
                items: vec![item],
                ..Run::default()
            }],
            ..Paragraph::default()
        }
    }

    fn document(paragraphs: Vec<Paragraph>) -> Document {
        Document {
            sections: vec![Section {
                paragraphs,
                ..Section::default()
            }],
            ..Document::default()
        }
    }

    fn all(document: &Document) -> String {
        let count = document.sections[0].paragraphs.len();
        write(document, &HashMap::from([(0, (0..count).collect())]))
    }

    #[test]
    fn code_spans_preserve_backticks_and_pad_both_edges() {
        assert_eq!(code_span("a+b"), "`a+b`");
        assert_eq!(code_span("`a```b"), "```` `a```b ````");
        assert_eq!(code_span("a`"), "`` a` ``");
    }

    #[test]
    fn equations_stay_inline_and_blocks_split_text_in_order() {
        let mut paragraph = text("a");
        paragraph.runs[0].items.extend([
            RunItem::Shape(Box::new(Shape {
                equation: Some(Equation {
                    script: "x``y".into(),
                    ..Equation::default()
                }),
                ..Shape::default()
            })),
            RunItem::Text("b".into()),
            RunItem::Picture(Box::default()),
            RunItem::Text("c".into()),
            RunItem::Shape(Box::new(Shape {
                paragraphs: vec![text("box")],
                ..Shape::default()
            })),
            RunItem::Text("d".into()),
            RunItem::Table(Box::new(Table {
                cells: vec![Cell {
                    paragraphs: vec![text("cell")],
                    ..Cell::default()
                }],
                ..Table::default()
            })),
            RunItem::Text("e".into()),
        ]);
        assert_eq!(
            all(&document(vec![paragraph])),
            "a```x``y```b\n\n[그림]\n\nc\n\nbox\n\nd\n\n| cell |\n| --- |\n\ne\n"
        );
    }

    #[test]
    fn nested_tables_keep_their_captions() {
        let inner = with(RunItem::Table(Box::new(Table {
            cells: vec![Cell {
                paragraphs: vec![text("cell")],
                ..Cell::default()
            }],
            caption: Some(Caption {
                paragraphs: vec![text("caption")],
                ..Caption::default()
            }),
            ..Table::default()
        })));
        let outer = with(RunItem::Table(Box::new(Table {
            cells: vec![Cell {
                paragraphs: vec![inner],
                ..Cell::default()
            }],
            ..Table::default()
        })));
        assert_eq!(
            all(&document(vec![outer])),
            "| cell<br>caption |\n| --- |\n"
        );
    }

    #[test]
    fn outline_paragraphs_become_headings_and_text_is_escaped() {
        let mut title = text("제목*");
        title.para_pr_id = 1;
        let mut doc = document(vec![title, text("# 본문 [a]")]);
        doc.para_prs = vec![ParaPr {
            id: 1,
            heading_type: "OUTLINE".to_string(),
            heading_level: 1,
            ..ParaPr::default()
        }];
        assert_eq!(all(&doc), "## 제목\\*\n\n\\# 본문 \\[a\\]\n");
    }

    #[test]
    fn tables_become_grids_with_escaped_pipes() {
        let cell = |row: i32, col: i32, value: &str| Cell {
            row,
            col,
            paragraphs: vec![text(value)],
            ..Cell::default()
        };
        let table = Table {
            cells: vec![cell(0, 0, "가"), cell(0, 1, "나|다"), cell(1, 0, "라")],
            ..Table::default()
        };
        assert_eq!(
            all(&document(vec![with(RunItem::Table(Box::new(table)))])),
            "| 가 | 나\\|다 |\n| --- | --- |\n| 라 |  |\n"
        );
    }

    #[test]
    fn notes_move_to_the_end_and_unwanted_paragraphs_are_left_out() {
        let note = RunItem::Note(Box::new(Note {
            paragraphs: vec![text("각주")],
            ..Note::default()
        }));
        let doc = document(vec![text("앞"), with(note), text("뒤")]);
        let wanted = HashMap::from([(0, BTreeSet::from([1]))]);
        assert_eq!(write(&doc, &wanted), "[^1]\n\n[^1]: 각주\n");
    }

    #[test]
    fn oversized_grids_fall_back_to_paragraphs() {
        let cells = (0..1100)
            .map(|index| Cell {
                row: index,
                col: index,
                paragraphs: vec![text("칸")],
                ..Cell::default()
            })
            .collect();
        let table = Table {
            cells,
            ..Table::default()
        };
        let out = all(&document(vec![with(RunItem::Table(Box::new(table)))]));
        assert!(!out.contains('|'));
    }

    #[test]
    fn the_grid_budget_is_shared_by_every_table_in_the_document() {
        let cells = (0..1023)
            .map(|index| Cell {
                row: index,
                col: index,
                ..Cell::default()
            })
            .collect();
        let paragraph = with(RunItem::Table(Box::new(Table {
            cells,
            ..Table::default()
        })));
        let document = Document::default();
        let mut writer = Writer::new(&document);
        for _ in 0..2000 {
            writer.paragraph(&paragraph);
        }
        let written: usize = writer.blocks.iter().map(String::len).sum();
        assert!(written < 16 << 20, "{written}");
    }
}

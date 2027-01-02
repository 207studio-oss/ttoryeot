use super::shape::{
    parse_caption, parse_equation, parse_margins, parse_picture, parse_pos, parse_shape,
    ShapeContext,
};
use super::{color, enum_name, flag, id, num, pascal_to_screaming, unsupported, upper};
use crate::dom::Node;
use crate::notes::NoteCounters;
use hwp_model::normalize::{column_count, normalize_grid, note_line_type, note_width, GridBudget};
use hwp_model::num::{format_code, format_name, format_number, hwpx_format};
use hwp_model::{
    Cell, CellZone, ColumnDef, Margins, Markpen, MasterPage, Note, NoteShape, Page, PageBorderFill,
    Paragraph, ParagraphOrigin, Run, RunItem, Section, Table, Warning,
};

const HWPUNIT_PER_MM: f64 = 7200.0 / 25.4;

#[derive(Default)]
pub(crate) struct DocumentState {
    notes: NoteCounters,
    grid: GridBudget,
}

#[derive(Clone, Default)]
struct NumberStyle {
    code: u8,
    prefix: String,
    suffix: String,
}

#[derive(Clone, Copy, PartialEq)]
enum NumberKind {
    Page,
    TotalPage,
    Footnote,
    Endnote,
    Figure,
    Table,
    Equation,
}

impl NumberKind {
    fn of(node: &Node) -> Option<Self> {
        Some(match upper(node, "NumberType", "Page").as_str() {
            "PAGE" => Self::Page,
            "TOTALPAGE" => Self::TotalPage,
            "FOOTNOTE" => Self::Footnote,
            "ENDNOTE" => Self::Endnote,
            "FIGURE" => Self::Figure,
            "TABLE" => Self::Table,
            "EQUATION" => Self::Equation,
            _ => return None,
        })
    }
}

#[derive(Default)]
struct Markpens {
    position: u32,
    counted: usize,
    open: Vec<Option<(u32, u32)>>,
    ranges: Vec<Markpen>,
    unbalanced: bool,
}

impl Markpens {
    fn advance(&mut self, items: &[RunItem]) {
        for item in &items[self.counted..] {
            let width = match item {
                RunItem::Text(text) => {
                    u32::try_from(text.encode_utf16().count()).unwrap_or(u32::MAX)
                }
                RunItem::LineBreak => 1,
                _ => 8,
            };
            self.position = self.position.saturating_add(width);
        }
        self.counted = items.len();
    }

    fn begin(&mut self, items: &[RunItem], color: Option<u32>) {
        self.advance(items);
        self.unbalanced |= color.is_none();
        self.open.push(color.map(|color| (self.position, color)));
    }

    fn end(&mut self, items: &[RunItem]) {
        self.advance(items);
        match self.open.pop() {
            Some(Some((start, color))) => self.ranges.push(Markpen {
                start,
                end: self.position,
                color,
            }),
            Some(None) => {}
            None => self.unbalanced = true,
        }
    }
}

pub fn parse_section(
    root: &Node,
    index: u32,
    notes: NoteCounters,
    max_depth: u8,
    warnings: &mut Vec<Warning>,
) -> Section {
    read_section(
        root,
        index,
        max_depth,
        &mut DocumentState {
            notes,
            ..DocumentState::default()
        },
        warnings,
    )
}

pub(crate) fn read_section(
    root: &Node,
    index: u32,
    max_depth: u8,
    state: &mut DocumentState,
    warnings: &mut Vec<Warning>,
) -> Section {
    let mut parser = Parser {
        index,
        ordinal_base: first_ordinal(root),
        max_depth: usize::from(max_depth).min(64),
        section: Section::default(),
        columns_defined: false,
        footnote_style: NumberStyle::default(),
        endnote_style: NumberStyle::default(),
        note_line_columns: None,
        state,
        warnings,
    };
    if let Some(page) = root.first("PAGEDEF") {
        parser.section.page = read_page(page);
    }
    if let Some(settings) = root.first("SECDEF") {
        parser.parse_sec_def(settings);
    }
    let paragraphs = parser.paragraphs(root, 0);
    parser.section.paragraphs = paragraphs;
    if let Some(columns) = parser.note_line_columns {
        parser.section.footnote_shape.line_length = column_width(&parser.section) * columns;
    }
    parser.section
}

fn column_width(section: &Section) -> f64 {
    let page = &section.page;
    let body = page.width - page.margin_left - page.margin_right - page.gutter;
    let count = f64::from(section.columns.max(1));
    ((body - section.column_gap * (count - 1.0)) / count).max(0.0)
}

fn first_ordinal(node: &Node) -> u32 {
    fn first(node: &Node) -> Option<u32> {
        node.ordinal
            .or_else(|| node.children.iter().find_map(first))
    }
    first(node).unwrap_or(0)
}

pub fn read_text_paragraph(bytes: &[u8], origin: ParagraphOrigin) -> Option<Paragraph> {
    fn text_only(node: &Node) -> bool {
        match node.name.as_str() {
            "TEXT" | "CHAR" => node.children.iter().all(text_only),
            "#text" | "LINEBREAK" | "TAB" | "NBSPACE" | "FWSPACE" | "HYPEN" => true,
            "SECDEF" | "COLDEF" => true,
            _ => false,
        }
    }

    let node = crate::dom::parse(bytes)?;
    if node.name != "P" || node.depth_limited || !node.children.iter().all(text_only) {
        return None;
    }
    let mut parser = Parser {
        index: origin.section,
        ordinal_base: 0,
        max_depth: 1,
        section: Section::default(),
        columns_defined: false,
        footnote_style: NumberStyle::default(),
        endnote_style: NumberStyle::default(),
        note_line_columns: None,
        state: &mut DocumentState::default(),
        warnings: &mut Vec::new(),
    };
    let mut paragraph = parser.paragraph(&node, 0);
    paragraph.origin = Some(origin);
    Some(paragraph)
}

struct Parser<'a> {
    index: u32,
    ordinal_base: u32,
    max_depth: usize,
    section: Section,
    columns_defined: bool,
    footnote_style: NumberStyle,
    endnote_style: NumberStyle,
    note_line_columns: Option<f64>,
    state: &'a mut DocumentState,
    warnings: &'a mut Vec<Warning>,
}

impl ShapeContext for Parser<'_> {
    fn paragraphs(&mut self, list: &Node, depth: usize) -> Vec<Paragraph> {
        Parser::paragraphs(self, list, depth)
    }

    fn max_depth(&self) -> usize {
        self.max_depth
    }

    fn warn(&mut self, name: &str) {
        Parser::warn(self, name);
    }
}

impl Parser<'_> {
    fn warn(&mut self, name: &str) {
        unsupported(self.warnings, Some(self.index), name);
    }

    fn paragraphs(&mut self, node: &Node, depth: usize) -> Vec<Paragraph> {
        node.children
            .iter()
            .filter(|child| child.name == "P")
            .map(|child| self.paragraph(child, depth))
            .collect()
    }

    fn paragraph(&mut self, node: &Node, depth: usize) -> Paragraph {
        let mut value = Paragraph {
            para_pr_id: id(node, "ParaShape"),
            style_id: id(node, "Style"),
            page_break: node.bool("PageBreak"),
            column_break: node.bool("ColumnBreak"),
            origin: node.ordinal.and_then(|ordinal| {
                Some(ParagraphOrigin {
                    section: self.index,
                    ordinal: ordinal.checked_sub(self.ordinal_base)?,
                })
            }),
            ..Paragraph::default()
        };
        if depth > self.max_depth {
            self.warn("nested content beyond the configured limit");
            value.runs.push(Run {
                items: vec![RunItem::Text("[중첩 내용 표시 생략]".into())],
                ..Run::default()
            });
            return value;
        }
        let mut pens = Markpens::default();
        for text in &node.children {
            if text.name != "TEXT" {
                if text.name != "#text" {
                    self.warn(&text.name);
                }
                continue;
            }
            let mut run = Run {
                char_pr_id: id(text, "CharShape"),
                ..Run::default()
            };
            for child in &text.children {
                self.item(child, depth, &mut run.items, &mut value.columns, &mut pens);
            }
            pens.advance(&run.items);
            pens.counted = 0;
            value.runs.push(run);
        }
        if pens.unbalanced || !pens.open.is_empty() {
            self.warn("unbalanced MARKPEN");
        }
        value.markpens = pens.ranges;
        value
    }

    fn item(
        &mut self,
        node: &Node,
        depth: usize,
        items: &mut Vec<RunItem>,
        columns: &mut Option<ColumnDef>,
        pens: &mut Markpens,
    ) {
        match node.name.as_str() {
            "#text" => {
                if !node.text.trim().is_empty() {
                    items.push(RunItem::Text(node.text.clone()));
                }
            }
            "CHAR" => {
                for child in &node.children {
                    if child.name == "#text" {
                        items.push(RunItem::Text(child.text.clone()));
                    } else {
                        self.item(child, depth, items, columns, pens);
                    }
                }
            }
            "MARKPENBEGIN" => pens.begin(items, color(node.attr("Color"))),
            "MARKPENEND" => pens.end(items),
            "INDEXMARK" | "HIDDENCOMMENT" => items.push(RunItem::Control(node.name.clone())),
            "TAB" => items.push(RunItem::Tab),
            "LINEBREAK" => items.push(RunItem::LineBreak),
            "HYPEN" => items.push(RunItem::Text("\u{00ad}".into())),
            "NBSPACE" => items.push(RunItem::Text(hwp_model::NO_BREAK_SPACE.into())),
            "FWSPACE" => items.push(RunItem::Text(hwp_model::FIXED_SPACE.into())),
            "SECDEF" if depth == 0 => self.parse_sec_def(node),
            "SECDEF" => {}
            "COLDEF" => {
                if depth == 0 {
                    let definition = parse_columns(node);
                    if !self.columns_defined {
                        self.section.columns = definition.count;
                        self.section.column_gap = definition.gap;
                        self.columns_defined = true;
                    }
                    if columns.is_none() {
                        *columns = Some(definition);
                    }
                }
            }
            "TABLE" => match self.table(node, depth + 1) {
                Some(table) => items.push(RunItem::Table(Box::new(table))),
                None => items.push(RunItem::Text("[표 표시 생략]".into())),
            },
            "PICTURE" => {
                let picture = parse_picture(node, depth + 1, self);
                items.push(RunItem::Picture(Box::new(picture)));
            }
            "EQUATION" => {
                items.push(RunItem::Shape(Box::new(parse_equation(
                    node,
                    depth + 1,
                    self,
                ))));
            }
            "RECTANGLE" | "ELLIPSE" | "LINE" | "CONNECTLINE" | "POLYGON" | "CURVE" | "ARC"
            | "CONTAINER" => {
                let shape = parse_shape(node, depth + 1, self);
                items.push(RunItem::Shape(Box::new(shape)));
            }
            "HEADER" | "FOOTER" => {
                let paragraphs = node
                    .first("PARALIST")
                    .map(|list| self.paragraphs(list, depth + 1))
                    .unwrap_or_default();
                let applies = enum_name(node, "ApplyPageType", "Both");
                items.push(if node.name == "HEADER" {
                    RunItem::Header {
                        paragraphs,
                        applies,
                    }
                } else {
                    RunItem::Footer {
                        paragraphs,
                        applies,
                    }
                });
            }
            "FOOTNOTE" | "ENDNOTE" => {
                let note = self.note(node, depth);
                items.push(RunItem::Note(Box::new(note)));
            }
            "PAGEHIDING" => items.push(RunItem::PageHiding {
                header: node.bool("HideHeader"),
                footer: node.bool("HideFooter"),
                page_num: node.bool("HidePageNum"),
            }),
            "NEWNUM" => match NumberKind::of(node) {
                Some(NumberKind::Page) => items.push(RunItem::NewNum(stored_number(node))),
                Some(_) => {}
                None => self.warn("unknown NEWNUM NumberType"),
            },
            "AUTONUM" => match NumberKind::of(node) {
                Some(kind) => {
                    let item = self.auto_number(node, kind);
                    items.push(item);
                }
                None => self.warn("unknown AUTONUM NumberType"),
            },
            "PAGENUM" => items.push(RunItem::PageNum {
                pos: enum_name(node, "Pos", "TopLeft"),
                format: enum_name(node, "FormatType", "Digit"),
                side: node.attr("SideChar").unwrap_or("").to_string(),
            }),
            "BOOKMARK" | "FIELDBEGIN" | "FIELDEND" | "TITLEMARK" | "PAGENUMCTRL" => {}
            name => {
                self.warn(name);
                items.push(RunItem::Text("[개체 표시 생략]".into()));
                if depth < self.max_depth {
                    if let Some(list) = node.first("PARALIST") {
                        for paragraph in self.paragraphs(list, depth + 1) {
                            items.push(RunItem::LineBreak);
                            for run in paragraph.runs {
                                items.extend(run.items);
                            }
                        }
                    }
                }
            }
        }
    }

    fn auto_number(&mut self, node: &Node, kind: NumberKind) -> RunItem {
        let field = match kind {
            NumberKind::Page => "PAGE",
            NumberKind::TotalPage => "TOTAL_PAGE",
            NumberKind::Footnote => "FOOTNOTE",
            NumberKind::Endnote => "ENDNOTE",
            NumberKind::Figure | NumberKind::Table | NumberKind::Equation => {
                let style = node
                    .first("AUTONUMFORMAT")
                    .map(|format| read_number_style(format, self.warnings))
                    .unwrap_or_default();
                let number = format_number(
                    i64::from(stored_number(node)),
                    format_name(style.code).unwrap_or("DIGIT"),
                );
                return RunItem::Text(format!("{}{number}{}", style.prefix, style.suffix));
            }
        };
        RunItem::AutoNum(field.into())
    }

    fn note(&mut self, node: &Node, depth: usize) -> Note {
        let endnote = node.name == "ENDNOTE";
        let list = node.first("PARALIST");
        let kind = if endnote {
            NumberKind::Endnote
        } else {
            NumberKind::Footnote
        };
        let own = list.and_then(|list| {
            list.all("P")
                .flat_map(|paragraph| paragraph.all("TEXT"))
                .flat_map(|text| text.all("AUTONUM"))
                .find(|auto| NumberKind::of(auto) == Some(kind))
        });
        let style = match own.and_then(|auto| auto.first("AUTONUMFORMAT")) {
            Some(format) => read_number_style(format, self.warnings),
            None if endnote => self.endnote_style.clone(),
            None => self.footnote_style.clone(),
        };
        let counter = if endnote {
            &mut self.state.notes.endnote_number
        } else {
            &mut self.state.notes.footnote_number
        };
        *counter = own.map_or_else(|| counter.saturating_add(1), stored_number);
        let number = *counter;
        self.state.notes.note_seq = self.state.notes.note_seq.saturating_add(1);
        let seq = self.state.notes.note_seq;
        Note {
            endnote,
            number,
            seq,
            format: i32::from(style.code),
            prefix: style.prefix,
            suffix: style.suffix,
            paragraphs: list
                .map(|list| self.paragraphs(list, depth + 1))
                .unwrap_or_default(),
        }
    }

    fn parse_note_rules(&mut self, shape: &Node, endnote: bool) {
        if let Some(format) = shape.first("AUTONUMFORMAT") {
            let style = read_number_style(format, self.warnings);
            if endnote {
                self.endnote_style = style;
            } else {
                self.footnote_style = style;
            }
        }
        let Some(numbering) = shape.first("NOTENUMBERING") else {
            return;
        };
        match upper(numbering, "Type", "Continuous").as_str() {
            "ONSECTION" => {
                let start = numbering
                    .int("NewNumber")
                    .and_then(|value| i32::try_from(value).ok())
                    .filter(|value| *value >= 1)
                    .unwrap_or(1);
                if endnote {
                    self.state.notes.endnote_number = start - 1;
                } else {
                    self.state.notes.footnote_number = start - 1;
                }
            }
            "ONPAGE" => self.warn("OnPage note numbering (treated as Continuous)"),
            _ => {}
        }
    }

    fn parse_footnote_shape(&mut self, node: &Node) {
        self.parse_note_rules(node, false);
        let mut shape = NoteShape {
            format: i32::from(self.footnote_style.code),
            ..NoteShape::default()
        };
        self.note_line_columns = None;
        if let Some(line) = node.first("NOTELINE") {
            let line_type = line.attr("Type").map(pascal_to_screaming);
            shape.line_type = note_line_type(line_type.as_deref());
            shape.line_width = note_width(line.attr("Width"));
            shape.line_color = color(line.attr("Color")).unwrap_or(0);
            match line.attr("Length").map(str::trim) {
                Some("0") => {
                    shape.line_length = 0.0;
                    shape.line_type = 0;
                }
                Some("5cm") => shape.line_length = 50.0 * HWPUNIT_PER_MM,
                Some("2cm") => shape.line_length = 20.0 * HWPUNIT_PER_MM,
                Some("Column/3") => self.note_line_columns = Some(1.0 / 3.0),
                Some("Column") => self.note_line_columns = Some(1.0),
                _ => shape.line_length = num(line, "Length", shape.line_length),
            }
        }
        if let Some(spacing) = node.first("NOTESPACING") {
            shape.above_line = num(spacing, "AboveLine", shape.above_line);
            shape.below_line = num(spacing, "BelowLine", shape.below_line);
            shape.between_notes = num(spacing, "BetweenNotes", shape.between_notes);
        }
        self.section.footnote_shape = shape;
    }

    fn parse_master_pages(&mut self, node: &Node) {
        let master_pages: Vec<MasterPage> = node
            .all("MASTERPAGE")
            .map(|master| MasterPage {
                applies: upper(master, "Type", "Both"),
                paragraphs: master
                    .first("PARALIST")
                    .map(|list| self.paragraphs(list, 1))
                    .unwrap_or_default(),
            })
            .collect();
        if !master_pages.is_empty() {
            self.section.master_pages = master_pages;
        }
    }

    fn warn_unapplied_settings(&mut self, node: &Node) {
        if node.first("EXT_MASTERPAGE").is_some() {
            self.warn("EXT_MASTERPAGE");
        }
        if node.first("STARTNUMBER").is_some_and(|start| {
            upper(start, "PageStartsOn", "Both") != "BOTH"
                || ["Page", "Figure", "Table", "Equation"]
                    .iter()
                    .any(|name| start.int(name).is_some_and(|value| value != 0))
        }) {
            self.warn("STARTNUMBER");
        }
        if node.first("HIDE").is_some_and(|hide| {
            [
                "Header",
                "Footer",
                "MasterPage",
                "Border",
                "Fill",
                "PageNumPos",
                "EmptyLine",
            ]
            .iter()
            .any(|name| hide.bool(name))
        }) {
            self.warn("HIDE");
        }
    }

    fn parse_sec_def(&mut self, node: &Node) {
        if let Some(outline) = node.int("OutlineShape").and_then(|v| i32::try_from(v).ok()) {
            self.section.outline_numbering_id = Some(outline);
        }
        let tab_stop = num(node, "TabStop", 0.0);
        if tab_stop > 0.0 {
            self.section.tab_stop = tab_stop;
        }
        if let Some(page) = node.first("PAGEDEF") {
            self.section.page = read_page(page);
        }
        let border_fills: Vec<PageBorderFill> = node
            .children
            .iter()
            .filter(|child| child.name == "PAGEBORDERFILL")
            .map(parse_page_border_fill)
            .collect();
        if !border_fills.is_empty() {
            self.section.page_border_fills = border_fills;
        }
        if let Some(footnote) = node.first("FOOTNOTESHAPE") {
            self.parse_footnote_shape(footnote);
        }
        if let Some(endnote) = node.first("ENDNOTESHAPE") {
            self.parse_note_rules(endnote, true);
        }
        self.parse_master_pages(node);
        self.warn_unapplied_settings(node);
    }

    fn table(&mut self, node: &Node, depth: usize) -> Option<Table> {
        if depth > self.max_depth {
            self.warn("table depth limit");
            return None;
        }
        let rows = id(node, "RowCount");
        let cols = id(node, "ColCount");
        if !(1..=256).contains(&rows) || !(1..=256).contains(&cols) {
            self.warn("invalid or oversized table grid");
            return None;
        }
        let shape = node.first("SHAPEOBJECT");
        let size = shape.and_then(|shape| shape.first("SIZE"));
        let mut table = Table {
            rows,
            cols,
            border_fill_id: id(node, "BorderFill"),
            cell_spacing: num(node, "CellSpacing", 0.0),
            page_break_mode: enum_name(node, "PageBreak", "Cell"),
            repeat_header: flag(node, "RepeatHeader", true),
            ..Table::default()
        };
        if let Some(size) = size {
            table.width = num(size, "Width", 0.0);
            table.height = num(size, "Height", 0.0);
        }
        table.in_margins = parse_margins(node.first("INSIDEMARGIN"));
        if let Some(shape) = shape {
            table.out_margins = parse_margins(shape.first("OUTSIDEMARGIN"));
            table.z_order = id(shape, "ZOrder");
            table.pos = parse_pos(Some(shape));
            table.caption = parse_caption(shape.first("CAPTION"), depth, self);
        }
        if let Some(zones) = node.first("CELLZONELIST") {
            table.cell_zones = zones
                .all("CELLZONE")
                .filter_map(|z| {
                    Some(CellZone {
                        start_row: i32::try_from(z.int("StartRowAddr")?).ok()?,
                        start_col: i32::try_from(z.int("StartColAddr")?).ok()?,
                        end_row: i32::try_from(z.int("EndRowAddr")?).ok()?,
                        end_col: i32::try_from(z.int("EndColAddr")?).ok()?,
                        border_fill_id: i32::try_from(z.int("BorderFill")?).ok()?,
                    })
                })
                .collect();
        }
        for row in node.children.iter().filter(|child| child.name == "ROW") {
            for cell_node in row.children.iter().filter(|child| child.name == "CELL") {
                if table.cells.len() >= 10000 {
                    self.warn("table cell count limit");
                    return None;
                }
                let col = id(cell_node, "ColAddr");
                let row = id(cell_node, "RowAddr");
                let col_span = cell_node.int("ColSpan").unwrap_or(1);
                let row_span = cell_node.int("RowSpan").unwrap_or(1);
                if col < 0
                    || row < 0
                    || !(1..=256).contains(&col_span)
                    || !(1..=256).contains(&row_span)
                    || i64::from(col) + col_span > i64::from(cols)
                    || i64::from(row) + row_span > i64::from(rows)
                {
                    self.warn("invalid table cell address");
                    return None;
                }
                let has_margin = cell_node.bool("HasMargin");
                let cell_margins = if has_margin {
                    parse_margins(cell_node.first("CELLMARGIN"))
                } else {
                    table.in_margins.clone()
                };
                let list = cell_node.first("PARALIST");
                let paragraphs = list
                    .map(|list| self.paragraphs(list, depth))
                    .unwrap_or_default();
                table.cells.push(Cell {
                    col,
                    row,
                    col_span: col_span as i32,
                    row_span: row_span as i32,
                    width: num(cell_node, "Width", 0.0).max(0.0),
                    height: num(cell_node, "Height", 0.0).max(0.0),
                    border_fill_id: id(cell_node, "BorderFill"),
                    margins: cell_margins,
                    has_margin,
                    header: cell_node.bool("Header"),
                    vert_align: list
                        .map(|list| upper(list, "VertAlign", "Top"))
                        .unwrap_or_else(|| "TOP".into()),
                    line_wrap: list
                        .map(|list| enum_name(list, "LineWrap", "Break"))
                        .unwrap_or_else(|| "BREAK".into()),
                    paragraphs,
                });
            }
        }
        if table.cells.is_empty() {
            self.warn("empty table grid");
            return None;
        }
        normalize_grid(
            &mut table,
            &mut self.state.grid,
            Some(self.index),
            self.warnings,
        );
        Some(table)
    }
}

fn stored_number(node: &Node) -> i32 {
    node.int("Number")
        .and_then(|value| i32::try_from(value).ok())
        .unwrap_or(1)
}

fn read_number_style(node: &Node, warnings: &mut Vec<Warning>) -> NumberStyle {
    let name = hwpx_format(&enum_name(node, "Type", "Digit"), warnings);
    NumberStyle {
        code: format_code(&name).unwrap_or_default(),
        prefix: node.attr("PrefixChar").unwrap_or("").to_string(),
        suffix: node.attr("SuffixChar").unwrap_or(")").to_string(),
    }
}

fn parse_columns(node: &Node) -> ColumnDef {
    let mut columns = ColumnDef {
        count: column_count(node.int("Count").unwrap_or(1)),
        gap: num(node, "SameGap", 0.0),
        same_width: node.bool("SameSize"),
        direction: enum_name(node, "Layout", "Left"),
        ..ColumnDef::default()
    };
    if !columns.same_width {
        if let Some(table) = node.first("COLUMNTABLE") {
            columns.widths = table
                .all("COLUMN")
                .map(|column| num(column, "Width", 0.0))
                .collect();
            columns.gap = table
                .all("COLUMN")
                .map(|column| num(column, "Gap", 0.0))
                .find(|&gap| gap != 0.0)
                .unwrap_or(columns.gap);
            columns.gaps = table
                .all("COLUMN")
                .take(columns.widths.len().saturating_sub(1))
                .map(|column| num(column, "Gap", 0.0))
                .collect();
            if columns.gaps.iter().all(|&gap| gap == 0.0) {
                columns.gaps.clear();
            }
        }
    }
    if let Some(line) = node.first("COLUMNLINE") {
        columns.line_type = enum_name(line, "Type", "Solid");
        columns.line_width = note_width(line.attr("Width"));
        columns.line_color = color(line.attr("Color")).unwrap_or(0);
    }
    columns.fix_non_finite();
    columns
}

fn parse_page_border_fill(node: &Node) -> PageBorderFill {
    let mut offsets = node
        .first("PAGEOFFSET")
        .map(|offset| Margins {
            left: num(offset, "Left", 0.0),
            right: num(offset, "Right", 0.0),
            top: num(offset, "Top", 0.0),
            bottom: num(offset, "Bottom", 0.0),
        })
        .unwrap_or_default();
    offsets.fix_non_finite();
    let border_fill_id = node
        .int("BorderFill")
        .or_else(|| node.int("BorferFill"))
        .and_then(|v| i32::try_from(v).ok())
        .unwrap_or(0);
    PageBorderFill {
        kind: enum_name(node, "Type", "Both"),
        border_fill_id,
        text_border: if node.bool("TextBorder") {
            "CONTENT".to_string()
        } else {
            "PAPER".to_string()
        },
        header_inside: node.bool("HeaderInside"),
        footer_inside: node.bool("FooterInside"),
        fill_area: enum_name(node, "FillArea", "Paper"),
        offsets,
    }
}

fn read_page(node: &Node) -> Page {
    let default = Page::default();
    let mut page = Page {
        width: num(node, "Width", default.width).clamp(100.0, 720000.0),
        height: num(node, "Height", default.height).clamp(100.0, 720000.0),
        landscape: node.bool("Landscape"),
        ..default
    };
    if page.landscape && page.width < page.height {
        std::mem::swap(&mut page.width, &mut page.height);
    }
    if let Some(margin) = node.first("PAGEMARGIN") {
        page.margin_left = num(margin, "Left", page.margin_left);
        page.margin_right = num(margin, "Right", page.margin_right);
        page.margin_top = num(margin, "Top", page.margin_top);
        page.margin_bottom = num(margin, "Bottom", page.margin_bottom);
        page.header = num(margin, "Header", page.header);
        page.footer = num(margin, "Footer", page.footer);
        page.gutter = num(margin, "Gutter", page.gutter);
    }
    page
}

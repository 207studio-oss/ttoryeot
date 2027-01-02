use hwp_model::model::{
    Caption, Cell, CellZone, ColumnDef, Compose, Equation, LineSeg, Margins, MasterPage, Note,
    NoteShape, Page, Paragraph, ParagraphOrigin, Picture, Pos, Run, RunItem, Section, Shape, Tab,
    Table,
};
use hwp_model::normalize::{
    equation_size, normalize_grid, note_line_type, note_width, tab_kind, tab_leader, GridBudget,
};
use hwp_model::report::{Warning, WarningKind};
use std::collections::{BTreeMap, BTreeSet};

use super::columns::parse_columns;
use super::dom::{self, Node};
use super::edit::XmlFormat;
use super::header::color;
use super::markpen::Markpens;
use super::shape::blank_shape;
use super::{narrow, Package, MASTER_PAGE_PREFIX};

const MODEL_BUDGET: usize = 512 << 20;
const HWPUNIT_PER_MM: f64 = 7200.0 / 25.4;

fn column_width(section: &Section) -> f64 {
    let page = &section.page;
    let body = page.width - page.margin_left - page.margin_right - page.gutter;
    let count = f64::from(section.columns.max(1));
    ((body - section.column_gap * (count - 1.0)) / count).max(0.0)
}

struct ModelBudget {
    left: usize,
    exceeded: bool,
}

impl Default for ModelBudget {
    fn default() -> Self {
        Self {
            left: MODEL_BUDGET,
            exceeded: false,
        }
    }
}

impl ModelBudget {
    fn take(&mut self, weight: usize) -> bool {
        let left = self.left.checked_sub(weight);
        self.exceeded |= left.is_none();
        self.left = left.unwrap_or(self.left);
        left.is_some()
    }

    fn spend(&mut self, weight: usize) -> bool {
        let fits = self.take(weight);
        if !fits {
            self.left = 0;
        }
        fits
    }
}

fn item_weight(item: &RunItem) -> usize {
    let text = match item {
        RunItem::Text(text) => text.len(),
        _ => 0,
    };
    size_of::<RunItem>() + text
}

#[derive(Default)]
pub(super) struct DocumentState {
    grid: GridBudget,
    masters: BTreeMap<String, Master>,
    budget: ModelBudget,
}

struct Master {
    page: MasterPage,
    weight: usize,
}

impl DocumentState {
    pub(super) fn read(
        package: &Package<'_>,
        max_depth: usize,
        warnings: &mut Vec<Warning>,
    ) -> Self {
        let mut state = Self::default();
        let entries = package.entries().iter().rev().filter(|entry| {
            entry.name.starts_with(MASTER_PAGE_PREFIX) && entry.name.ends_with(".xml")
        });
        for entry in entries {
            let Some((root, length)) = package
                .read(&entry.name)
                .and_then(|data| Some((dom::parse(&data)?, data.len())))
            else {
                warnings.push(Warning::new(
                    WarningKind::InvalidXml,
                    None,
                    format!("{} is not readable XML", entry.name),
                ));
                continue;
            };
            let id = root.attr("id").map(str::to_string).unwrap_or_else(|| {
                entry.name["Contents/".len()..entry.name.len() - ".xml".len()].to_string()
            });
            if state.masters.contains_key(&id) {
                continue;
            }
            let before = state.budget.left;
            let mut parser = Parser::new(&mut state, None, max_depth, warnings);
            parser.depth = 1;
            parser.in_master_page = true;
            let page = MasterPage {
                applies: root.attr("type").unwrap_or("BOTH").to_string(),
                paragraphs: parser.sub_list_paragraphs(&root),
            };
            let weight = before - state.budget.left + length;
            state.masters.insert(id, Master { page, weight });
        }
        state
    }

    pub(super) fn budget_warning(&self) -> Option<Warning> {
        self.budget.exceeded.then(|| {
            Warning::new(
                WarningKind::UnsupportedObject,
                None,
                "document model budget reached; remaining content omitted",
            )
        })
    }

    fn copy_masters(&mut self, ids: &[String]) -> Vec<MasterPage> {
        let mut pages = Vec::new();
        for master in ids.iter().filter_map(|id| self.masters.get(id)) {
            if self.budget.take(master.weight) {
                pages.push(master.page.clone());
            }
        }
        pages
    }
}

struct Parser<'a> {
    section: Section,
    state: &'a mut DocumentState,
    master_refs: Vec<String>,
    taken_masters: BTreeSet<String>,
    warnings: &'a mut Vec<Warning>,
    section_index: Option<u32>,
    columns_defined: bool,
    note_count: i32,
    depth: usize,
    max_depth: usize,
    nesting_warned: bool,
    in_master_page: bool,
    note_line_columns: Option<f64>,
}

pub(super) fn read_section(
    data: &[u8],
    section_index: Option<u32>,
    max_depth: usize,
    state: &mut DocumentState,
    warnings: &mut Vec<Warning>,
) -> Option<(Section, bool)> {
    let warnings_before = warnings.len();
    let mut parser = Parser::new(state, section_index, max_depth, warnings);
    let mut paragraphs = Vec::new();
    let mut track_changes = false;
    let depth_limited = dom::for_each_root_child(data, &mut |node| {
        track_changes |= node.has_track_change;
        if node.name == "p" {
            paragraphs.extend(parser.parse_paragraph(node));
        }
    });
    let mut section = parser.section;
    if let Some(columns) = parser.note_line_columns {
        section.footnote_shape.line_length = column_width(&section) * columns;
    }
    let master_refs = parser.master_refs;
    let Some(depth_limited) = depth_limited else {
        warnings.truncate(warnings_before);
        return None;
    };
    if depth_limited {
        let mut parsed = warnings.split_off(warnings_before);
        parsed.retain(|warning| warning.kind != WarningKind::NestingTooDeep);
        warnings.push(Warning::new(
            WarningKind::NestingTooDeep,
            section_index,
            "XML depth limit reached; nested content omitted",
        ));
        warnings.append(&mut parsed);
    }
    section.paragraphs = paragraphs;
    section.master_pages = state.copy_masters(&master_refs);
    Some((section, track_changes))
}

pub(super) fn read_text_paragraph(data: &[u8], origin: ParagraphOrigin) -> Option<Paragraph> {
    fn whitespace(node: &Node) -> bool {
        node.name == "#text" && node.text.trim().is_empty()
    }

    let mut node = dom::parse(data)?;
    if node.name != "p"
        || node.depth_limited
        || !node.children.iter().all(|child| match child.name.as_str() {
            "run" => child.children.iter().all(|item| match item.name.as_str() {
                "t" => item.children.iter().all(|part| {
                    (part.name == "#text" || XmlFormat::Hwpx.element_char(&part.name).is_some())
                        && part.children.is_empty()
                }),
                "secPr" => true,
                _ => whitespace(item),
            }),
            "linesegarray" => child.children.iter().all(|line| {
                (line.name == "lineseg" && line.children.is_empty()) || whitespace(line)
            }),
            _ => whitespace(child),
        })
    {
        return None;
    }
    for item in node.children.iter_mut().flat_map(|run| &mut run.children) {
        if item.name == "secPr" {
            item.children.clear();
        }
    }
    node.ordinal = Some(origin.ordinal);
    let mut state = DocumentState::default();
    let mut warnings = Vec::new();
    let mut parser = Parser::new(&mut state, Some(origin.section), 1, &mut warnings);
    parser.parse_paragraph(&node)
}

impl<'a> Parser<'a> {
    fn new(
        state: &'a mut DocumentState,
        section_index: Option<u32>,
        max_depth: usize,
        warnings: &'a mut Vec<Warning>,
    ) -> Self {
        Self {
            section: Section::default(),
            state,
            master_refs: Vec::new(),
            taken_masters: BTreeSet::new(),
            warnings,
            section_index,
            columns_defined: false,
            note_count: 0,
            depth: 0,
            max_depth,
            nesting_warned: false,
            in_master_page: false,
            note_line_columns: None,
        }
    }

    fn enter(&mut self) -> bool {
        if self.depth >= self.max_depth {
            if !self.nesting_warned {
                self.warnings.push(Warning::new(
                    WarningKind::NestingTooDeep,
                    self.section_index,
                    format!(
                        "nesting depth limit {} reached; nested content omitted",
                        self.max_depth
                    ),
                ));
                self.nesting_warned = true;
            }
            return false;
        }
        self.depth += 1;
        true
    }

    fn parse_paragraph(&mut self, node: &Node) -> Option<Paragraph> {
        if !self.state.budget.spend(size_of::<Paragraph>()) {
            return None;
        }
        if !self.enter() {
            return Some(Paragraph::default());
        }
        let mut paragraph = Paragraph {
            para_pr_id: narrow(node.int("paraPrIDRef").unwrap_or(0)),
            style_id: narrow(node.int("styleIDRef").unwrap_or(0)),
            page_break: node.bool("pageBreak"),
            column_break: node.bool("columnBreak"),
            origin: match (self.in_master_page, self.section_index, node.ordinal) {
                (false, Some(section), Some(ordinal)) => Some(ParagraphOrigin { section, ordinal }),
                _ => None,
            },
            ..Paragraph::default()
        };
        let mut markpens = Markpens::for_paragraph(node);
        for run_node in node.all("run") {
            if !self.state.budget.spend(size_of::<Run>()) {
                break;
            }
            let mut run = Run {
                char_pr_id: narrow(run_node.int("charPrIDRef").unwrap_or(0)),
                ..Run::default()
            };
            for child in &run_node.children {
                let start = run.items.len();
                if markpens.marker(child) {
                    continue;
                }
                match child.name.as_str() {
                    "t" => read_text(child, &mut run.items, &mut markpens),
                    "tab" => run.items.push(tab_item(child)),
                    "tbl" => run
                        .items
                        .push(RunItem::Table(Box::new(self.parse_table(child)))),
                    "pic" => run.items.push(RunItem::Picture(Box::new(parse_picture(
                        child,
                        &mut |paragraph| self.parse_paragraph(paragraph),
                    )))),
                    "rect" | "ellipse" | "line" | "polygon" | "curve" | "arc" | "container"
                    | "textart" | "ole" | "chart" | "connectLine" => run
                        .items
                        .push(RunItem::Shape(Box::new(self.parse_shape(child)))),
                    "equation" => run
                        .items
                        .push(RunItem::Shape(Box::new(parse_equation(child)))),
                    "compose" => run.items.push(RunItem::Compose(Box::new(Compose {
                        text: child.attr("composeText").unwrap_or_default().to_string(),
                        shape: child.attr("circleType").unwrap_or_default().to_string(),
                        char_size: narrow(child.int("charSz").unwrap_or(0)),
                        overlap: child.attr("composeType") == Some("OVERLAP"),
                    }))),
                    "secPr" => {
                        if self.depth == 1 && !self.in_master_page {
                            self.parse_sec_pr(child);
                        }
                        run.items.push(RunItem::Skip(8));
                    }
                    "ctrl" => self.parse_ctrl(child, &mut run.items, &mut paragraph.columns),
                    _ => {}
                }
                if child.name != "t" {
                    markpens.advance(&run.items[start..]);
                }
                let weight = run.items[start..].iter().map(item_weight).sum();
                if !self.state.budget.spend(weight) {
                    break;
                }
            }
            paragraph.runs.push(run);
        }
        let (ranges, tracks, malformed) = markpens.finish();
        paragraph.markpens = ranges;
        paragraph.tracks = tracks;
        if malformed {
            self.warnings.push(Warning::new(
                WarningKind::InvalidXml,
                self.section_index,
                "markpen markers are unbalanced or have an invalid color",
            ));
        }
        if let Some(lines) = node.first("linesegarray") {
            for line in lines.all("lineseg") {
                if !self.state.budget.spend(size_of::<LineSeg>()) {
                    break;
                }
                let mut segment = LineSeg {
                    textpos: narrow(line.int("textpos").unwrap_or(0)),
                    vertpos: line.num("vertpos").unwrap_or(0.0),
                    vertsize: line.num("vertsize").unwrap_or(0.0),
                    textheight: line.num("textheight").unwrap_or(0.0),
                    baseline: line.num("baseline").unwrap_or(0.0),
                    spacing: line.num("spacing").unwrap_or(0.0),
                    horzpos: line.num("horzpos").unwrap_or(0.0),
                    horzsize: line.num("horzsize").unwrap_or(0.0),
                    flags: 0,
                };
                if let Some(flags) = line.int("flags") {
                    match u32::try_from(flags) {
                        Ok(value) => segment.flags = value,
                        Err(_) => self.warnings.push(Warning::new(
                            WarningKind::InvalidLineSegFlags,
                            self.section_index,
                            "hp:lineseg flags are out of range",
                        )),
                    }
                }
                paragraph.line_segs.push(segment);
            }
        }
        self.depth -= 1;
        Some(paragraph)
    }

    fn parse_sec_pr(&mut self, node: &Node) {
        self.section.outline_numbering_id = node.int("outlineShapeIDRef").map(narrow);
        self.section.page_border_fills = node
            .all("pageBorderFill")
            .map(super::page_border_fill::parse_fill)
            .collect();
        if let Some(tab_stop) = node.num("tabStopVal").or_else(|| node.num("tabStop")) {
            if tab_stop > 0.0 {
                self.section.tab_stop = tab_stop;
            }
        }
        if let Some(footnote_pr) = node.first("footNotePr") {
            self.parse_footnote_pr(footnote_pr);
        }
        for id in node
            .all("masterPage")
            .filter_map(|reference| reference.attr("idRef"))
        {
            if self.state.masters.contains_key(id) && self.taken_masters.insert(id.to_string()) {
                self.master_refs.push(id.to_string());
            }
        }
        let Some(page_pr) = node.first("pagePr") else {
            return;
        };
        let mut page = Page::default();
        if let Some(width) = page_pr.num("width") {
            page.width = width;
        }
        if let Some(height) = page_pr.num("height") {
            page.height = height;
        }
        page.landscape = page_pr.attr("landscape").unwrap_or("WIDELY") != "WIDELY";
        if let Some(margin) = page_pr.first("margin") {
            if let Some(value) = margin.num("left") {
                page.margin_left = value;
            }
            if let Some(value) = margin.num("right") {
                page.margin_right = value;
            }
            if let Some(value) = margin.num("top") {
                page.margin_top = value;
            }
            if let Some(value) = margin.num("bottom") {
                page.margin_bottom = value;
            }
            if let Some(value) = margin.num("header") {
                page.header = value;
            }
            if let Some(value) = margin.num("footer") {
                page.footer = value;
            }
            page.gutter = margin.num("gutter").unwrap_or(0.0);
        }
        if page.landscape && page.width < page.height {
            std::mem::swap(&mut page.width, &mut page.height);
        }
        self.section.page = page;
    }

    fn parse_ctrl(
        &mut self,
        node: &Node,
        items: &mut Vec<RunItem>,
        columns: &mut Option<ColumnDef>,
    ) {
        for child in &node.children {
            match child.name.as_str() {
                "header" => items.push(RunItem::Header {
                    paragraphs: self.sub_list_paragraphs(child),
                    applies: child.attr("applyPageType").unwrap_or("BOTH").to_string(),
                }),
                "footer" => items.push(RunItem::Footer {
                    paragraphs: self.sub_list_paragraphs(child),
                    applies: child.attr("applyPageType").unwrap_or("BOTH").to_string(),
                }),
                "colPr" => {
                    if self.depth == 1 {
                        let definition = parse_columns(child);
                        if !self.columns_defined {
                            self.section.columns = definition.count;
                            self.section.column_gap = definition.gap;
                            self.columns_defined = true;
                        }
                        if columns.is_none() {
                            *columns = Some(definition);
                        }
                    }
                    items.push(RunItem::Skip(8));
                }
                "pageHiding" => items.push(RunItem::PageHiding {
                    header: child.bool("hideHeader"),
                    footer: child.bool("hideFooter"),
                    page_num: child.bool("hidePageNum"),
                }),
                "newNum" => {
                    if child.attr("numType").unwrap_or("PAGE") == "PAGE" {
                        items.push(RunItem::NewNum(narrow(child.int("num").unwrap_or(1))));
                    }
                }
                "autoNum" => items.push(RunItem::AutoNum(
                    child.attr("numType").unwrap_or("PAGE").to_string(),
                )),
                "pageNum" => items.push(RunItem::PageNum {
                    pos: child.attr("pos").unwrap_or("BOTTOM_CENTER").to_string(),
                    format: child.attr("formatType").unwrap_or("DIGIT").to_string(),
                    side: child.attr("sideChar").unwrap_or("").to_string(),
                }),
                "footNote" => items.push(RunItem::Note(Box::new(self.parse_note(child, false)))),
                "endNote" => items.push(RunItem::Note(Box::new(self.parse_note(child, true)))),
                "pageNumCtrl" | "#text" => {}
                _ => items.push(RunItem::Control(format!("hp:{}", child.name))),
            }
        }
    }

    fn parse_note(&mut self, node: &Node, endnote: bool) -> Note {
        let mut note = Note {
            endnote,
            number: narrow(node.int("number").unwrap_or(1)),
            ..Note::default()
        };
        self.note_count += 1;
        note.seq = self.note_count;
        let mut format = None;
        if let Some(list) = node.first("subList") {
            let auto_num = list
                .all("p")
                .next()
                .and_then(|paragraph| paragraph.find("autoNum"));
            if let Some(auto_num) = auto_num {
                if let Some(auto_format) = auto_num.find("autoNumFormat") {
                    note.prefix = auto_format.attr("prefixChar").unwrap_or("").to_string();
                    note.suffix = auto_format.attr("suffixChar").unwrap_or("").to_string();
                    format = auto_format.attr("type").map(note_format_code);
                }
            }
            note.paragraphs = list
                .all("p")
                .filter_map(|paragraph| self.parse_paragraph(paragraph))
                .collect();
        }
        note.format = match format {
            Some(format) => format,
            None if endnote => 0,
            None => self.section.footnote_shape.format,
        };
        note
    }

    fn parse_footnote_pr(&mut self, node: &Node) {
        let mut shape = NoteShape::default();
        self.note_line_columns = None;
        if let Some(format) = node.find("autoNumFormat") {
            if let Some(kind) = format.attr("type") {
                shape.format = note_format_code(kind);
            }
        }
        if let Some(line) = node.find("noteLine") {
            shape.line_type = note_line_type(line.attr("type"));
            match line.attr("length").map(str::trim) {
                Some("0") => {
                    shape.line_length = 0.0;
                    shape.line_type = 0;
                }
                Some("5cm") => shape.line_length = 50.0 * HWPUNIT_PER_MM,
                Some("2cm") => shape.line_length = 20.0 * HWPUNIT_PER_MM,
                Some("Column/3") => self.note_line_columns = Some(1.0 / 3.0),
                Some("Column") => self.note_line_columns = Some(1.0),
                _ => {
                    if let Some(length) = line.num("length") {
                        shape.line_length = length;
                    }
                }
            }
            shape.line_width = note_width(line.attr("width"));
            shape.line_color = color(line.attr("color")).unwrap_or(0);
        }
        if let Some(spacing) = node.find("noteSpacing") {
            shape.above_line = spacing.num("aboveLine").unwrap_or(shape.above_line);
            shape.below_line = spacing.num("belowLine").unwrap_or(shape.below_line);
            shape.between_notes = spacing.num("betweenNotes").unwrap_or(shape.between_notes);
        }
        self.section.footnote_shape = shape;
    }

    fn sub_list_paragraphs(&mut self, node: &Node) -> Vec<Paragraph> {
        let Some(list) = node.first("subList") else {
            return Vec::new();
        };
        list.all("p")
            .filter_map(|paragraph| self.parse_paragraph(paragraph))
            .collect()
    }

    fn parse_table(&mut self, node: &Node) -> Table {
        let mut table = Table {
            rows: narrow(node.int("rowCnt").unwrap_or(0)),
            cols: narrow(node.int("colCnt").unwrap_or(0)),
            cell_spacing: node.num("cellSpacing").unwrap_or(0.0),
            border_fill_id: narrow(node.int("borderFillIDRef").unwrap_or(0)),
            z_order: narrow(node.int("zOrder").unwrap_or(0)),
            repeat_header: node.bool("repeatHeader"),
            page_break_mode: node.attr("pageBreak").unwrap_or("CELL").to_string(),
            width: 0.0,
            height: 0.0,
            pos: Pos::default(),
            out_margins: Margins::default(),
            in_margins: Margins::default(),
            cell_zones: Vec::new(),
            cells: Vec::new(),
            caption: None,
        };
        let [size, pos, out_margin, in_margin, caption, zones, zones_camel] = node.first_each([
            "sz",
            "pos",
            "outMargin",
            "inMargin",
            "caption",
            "cellzoneList",
            "cellZoneList",
        ]);
        if let Some(size) = size {
            table.width = size.num("width").unwrap_or(0.0);
            table.height = size.num("height").unwrap_or(0.0);
        }
        table.pos = parse_pos(size, pos);
        table.out_margins = parse_margins(out_margin);
        table.in_margins = parse_margins(in_margin);
        table.caption = parse_caption(caption, &mut |paragraph| self.parse_paragraph(paragraph));
        if let Some(text_wrap) = node.attr("textWrap") {
            table.pos.text_wrap = text_wrap.to_string();
        }
        if let Some(zones) = zones.or(zones_camel) {
            table.cell_zones = zones
                .children
                .iter()
                .filter(|z| z.name.eq_ignore_ascii_case("cellzone"))
                .filter_map(|z| {
                    Some(CellZone {
                        start_row: narrow(z.int("startRowAddr")?),
                        start_col: narrow(z.int("startColAddr")?),
                        end_row: narrow(z.int("endRowAddr")?),
                        end_col: narrow(z.int("endColAddr")?),
                        border_fill_id: narrow(z.int("borderFillIDRef")?),
                    })
                })
                .collect();
        }
        for row in node.all("tr") {
            for cell_node in row.all("tc") {
                if !self.state.budget.spend(size_of::<Cell>()) {
                    break;
                }
                let [address, span, size, margin, list] = cell_node.first_each([
                    "cellAddr",
                    "cellSpan",
                    "cellSz",
                    "cellMargin",
                    "subList",
                ]);
                let has_margin = cell_node
                    .attr("hasMargin")
                    .map_or(margin.is_some(), |value| matches!(value, "1" | "true"));
                let (col, row) = address.map_or((0, 0), |address| {
                    (
                        narrow(address.int("colAddr").unwrap_or(0)),
                        narrow(address.int("rowAddr").unwrap_or(0)),
                    )
                });
                let (col_span, row_span) = span.map_or((1, 1), |span| {
                    (
                        narrow(span.int("colSpan").unwrap_or(1)),
                        narrow(span.int("rowSpan").unwrap_or(1)),
                    )
                });
                let (width, height) = size.map_or((0.0, 0.0), |size| {
                    (
                        size.num("width").unwrap_or(0.0),
                        size.num("height").unwrap_or(0.0),
                    )
                });
                let margins = if has_margin {
                    parse_margins(margin)
                } else {
                    table.in_margins.clone()
                };
                let attr = |name: &str, default: &str| {
                    list.and_then(|list| list.attr(name))
                        .unwrap_or(default)
                        .to_string()
                };
                let cell = Cell {
                    col,
                    row,
                    col_span,
                    row_span,
                    width,
                    height,
                    border_fill_id: narrow(cell_node.int("borderFillIDRef").unwrap_or(0)),
                    margins,
                    vert_align: attr("vertAlign", "TOP"),
                    line_wrap: attr("lineWrap", "BREAK"),
                    paragraphs: list
                        .into_iter()
                        .flat_map(|list| list.all("p"))
                        .filter_map(|paragraph| self.parse_paragraph(paragraph))
                        .collect(),
                    has_margin,
                    header: cell_node.bool("header"),
                };
                table.cells.push(cell);
            }
        }
        normalize_grid(
            &mut table,
            &mut self.state.grid,
            self.section_index,
            self.warnings,
        );
        table
    }

    fn parse_shape(&mut self, node: &Node) -> Shape {
        super::shape::parse_shape(node, self)
    }
}

impl super::shape::ShapeContext for Parser<'_> {
    fn paragraph(&mut self, node: &Node) -> Option<Paragraph> {
        self.parse_paragraph(node)
    }

    fn charge(&mut self, weight: usize) -> bool {
        self.state.budget.spend(weight)
    }

    fn enter(&mut self) -> bool {
        Parser::enter(self)
    }

    fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }
}

fn read_text(node: &Node, items: &mut Vec<RunItem>, markpens: &mut Markpens) {
    for child in &node.children {
        if markpens.marker(child) {
            continue;
        }
        let start = items.len();
        match child.name.as_str() {
            "#text" => push_text(items, &child.text),
            "tab" => items.push(tab_item(child)),
            "lineBreak" => items.push(RunItem::LineBreak),
            name => match XmlFormat::Hwpx.element_char(name) {
                Some(ch) => push_text(items, ch.encode_utf8(&mut [0; 4])),
                None => push_text(items, &child.all_text()),
            },
        }
        markpens.advance(&items[start..]);
    }
}

fn push_text(items: &mut Vec<RunItem>, text: &str) {
    if !text.is_empty() {
        items.push(RunItem::Text(text.to_string()));
    }
}

fn tab_item(node: &Node) -> RunItem {
    let width = node
        .num("width")
        .filter(|value| value.is_finite() && *value > 0.0);
    let leader = tab_leader(node.attr("leader"));
    let kind = tab_kind(node.attr("type"));
    if leader != "NONE" || kind != "LEFT" {
        return RunItem::FormattedTab(Tab {
            width,
            kind,
            leader,
        });
    }
    match width {
        Some(width) => RunItem::SizedTab(width),
        None => RunItem::Tab,
    }
}

pub(super) fn parse_picture<F>(node: &Node, paragraph: &mut F) -> Picture
where
    F: FnMut(&Node) -> Option<Paragraph>,
{
    let mut picture = Picture::default();
    let [size, pos, out_margin, image, flip, rotation, clip, dimension, caption, line] = node
        .first_each([
            "sz",
            "pos",
            "outMargin",
            "img",
            "flip",
            "rotationInfo",
            "imgClip",
            "imgDim",
            "caption",
            "lineShape",
        ]);
    if let Some(size) = size {
        picture.width = size.num("width").unwrap_or(0.0);
        picture.height = size.num("height").unwrap_or(0.0);
    }
    picture.pos = parse_pos(size, pos);
    picture.out_margins = parse_margins(out_margin);
    if let Some(text_wrap) = node.attr("textWrap") {
        picture.pos.text_wrap = text_wrap.to_string();
    }
    picture.z_order = narrow(node.int("zOrder").unwrap_or(0));
    if let Some(image) = image.or_else(|| node.find("img")) {
        picture.binary_id = image.attr("binaryItemIDRef").unwrap_or("").to_string();
        if let Some(effect) = image
            .attr("effect")
            .filter(|effect| !effect.is_empty() && *effect != "REAL_PIC")
        {
            picture.effect = effect.to_string();
        }
    }
    if let Some(flip) = flip {
        picture.flip_h = flip.bool("horizontal");
        picture.flip_v = flip.bool("vertical");
    }
    if let Some(rotation) = rotation {
        picture.rotation = rotation.num("angle").unwrap_or(0.0);
    }
    if let Some(clip) = clip {
        let left = clip.num("left").unwrap_or(0.0);
        let top = clip.num("top").unwrap_or(0.0);
        let right = clip.num("right").unwrap_or(0.0);
        let bottom = clip.num("bottom").unwrap_or(0.0);
        if right > left && bottom > top {
            picture.clip = Some([[left, top], [right - left, bottom - top]]);
        }
    }
    if let Some(dimension) = dimension {
        picture.orig_width = dimension.num("dimwidth").unwrap_or(0.0);
        picture.orig_height = dimension.num("dimheight").unwrap_or(0.0);
    }
    picture.caption = parse_caption(caption, paragraph);
    if let Some(line) = line {
        let style = line.attr("style").unwrap_or("SOLID");
        if style != "NONE" {
            let width = line.num("width").unwrap_or(0.0) / 7200.0 * 25.4;
            picture.outline = Some(hwp_model::model::Border {
                border_type: style.to_string(),
                width: width.max(0.1),
                color: color(line.attr("color")).unwrap_or(0),
            });
        }
    }
    picture
}

pub(super) fn parse_caption<F>(node: Option<&Node>, paragraph: &mut F) -> Option<Caption>
where
    F: FnMut(&Node) -> Option<Paragraph>,
{
    let node = node?;
    let mut caption = Caption {
        side: node.attr("side").unwrap_or("LEFT").to_string(),
        gap: node.num("gap").unwrap_or(850.0),
        width: node.num("width").unwrap_or(0.0),
        full_size: node.bool("fullSz"),
        paragraphs: Vec::new(),
    };
    if let Some(list) = node.first("subList") {
        caption.paragraphs = list.all("p").filter_map(&mut *paragraph).collect();
    }
    Some(caption)
}

fn parse_equation(node: &Node) -> Shape {
    let [size, pos, out_margin, script] = node.first_each(["sz", "pos", "outMargin", "script"]);
    let mut shape = blank_shape("equation", parse_pos(size, pos), parse_margins(out_margin));
    shape.line_type.push_str("NONE");
    shape.text_vert_align.push_str("TOP");
    if let Some(size) = size {
        shape.width = size.num("width").unwrap_or(0.0);
        shape.height = size.num("height").unwrap_or(0.0);
    }
    shape.z_order = narrow(node.int("zOrder").unwrap_or(0));
    if let Some(text_wrap) = node.attr("textWrap") {
        shape.pos.text_wrap = text_wrap.to_string();
    }
    let mut equation = Equation {
        script: script.map(Node::all_text).unwrap_or_default(),
        ..Equation::default()
    };
    if let Some(size) = node.num("baseUnit").and_then(equation_size) {
        equation.size = size;
    }
    equation.color = color(node.attr("textColor")).unwrap_or(0);
    if let Some(baseline) = node.num("baseLine") {
        equation.baseline = baseline;
    }
    equation.font = node.attr("font").unwrap_or("").to_string();
    shape.equation = Some(equation);
    shape
}

pub(super) fn parse_pos(size: Option<&Node>, node: Option<&Node>) -> Pos {
    let relative = |name: &str| {
        size.and_then(|size| size.attr(name))
            .unwrap_or("ABSOLUTE")
            .to_string()
    };
    let Some(node) = node else {
        return Pos {
            width_rel_to: relative("widthRelTo"),
            height_rel_to: relative("heightRelTo"),
            ..Pos::default()
        };
    };
    let signed_offset = |name: &str| {
        let value = node.num(name).unwrap_or(0.0);
        if value.fract() == 0.0 && value > f64::from(i32::MAX) && value <= f64::from(u32::MAX) {
            f64::from((value as u32) as i32)
        } else {
            value
        }
    };
    let attr = |name: &str, default: &str| node.attr(name).unwrap_or(default).to_string();
    Pos {
        treat_as_char: node.bool("treatAsChar"),
        vert_rel_to: attr("vertRelTo", "PARA"),
        horz_rel_to: attr("horzRelTo", "COLUMN"),
        width_rel_to: relative("widthRelTo"),
        height_rel_to: relative("heightRelTo"),
        vert_align: attr("vertAlign", "TOP"),
        horz_align: attr("horzAlign", "LEFT"),
        vert_offset: signed_offset("vertOffset"),
        horz_offset: signed_offset("horzOffset"),
        flow_with_text: node.bool("flowWithText"),
        allow_overlap: node.bool("allowOverlap"),
        affect_l_spacing: node.bool("affectLSpacing"),
        text_wrap: attr("textWrap", "SQUARE"),
    }
}

pub(super) fn parse_margins(node: Option<&Node>) -> Margins {
    let mut margins = Margins::default();
    let Some(node) = node else {
        return margins;
    };
    margins.left = node.num("left").unwrap_or(0.0);
    margins.right = node.num("right").unwrap_or(0.0);
    margins.top = node.num("top").unwrap_or(0.0);
    margins.bottom = node.num("bottom").unwrap_or(0.0);
    margins
}

fn note_format_code(name: &str) -> i32 {
    hwp_model::num::format_code(name)
        .map(i32::from)
        .unwrap_or_else(|| name.parse().unwrap_or(0))
}

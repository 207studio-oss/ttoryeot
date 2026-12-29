use super::{
    invalid_xml, styles::no_change, xml, Dialect, EditError, Edits, Part, Revision, Updated,
};
use hwp_model::Document;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObjectId {
    pub section: u32,
    pub ordinal: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectKind {
    Table { rows: u16, columns: u16 },
    Picture,
    Shape,
}

#[derive(Clone, Debug)]
pub struct Object {
    pub id: ObjectId,
    pub kind: ObjectKind,
    pub title: String,
}

#[derive(Clone, Copy, Debug)]
pub enum Alignment {
    Top,
    Center,
    Bottom,
}

#[derive(Clone, Copy, Debug)]
pub enum ObjectChange {
    InsertRow {
        after: u16,
    },
    InsertColumn {
        after: u16,
    },
    RemoveRow {
        row: u16,
    },
    RemoveColumn {
        column: u16,
    },
    MergeCells {
        first_row: u16,
        first_column: u16,
        last_row: u16,
        last_column: u16,
    },
    SplitCell {
        row: u16,
        column: u16,
    },
    RowHeight {
        row: u16,
        height: u32,
    },
    ColumnWidth {
        column: u16,
        width: u32,
    },
    CellAlignment {
        row: u16,
        column: u16,
        alignment: Alignment,
    },
    CellPadding {
        row: u16,
        column: u16,
        padding: u32,
    },
    Resize {
        width: u32,
        height: u32,
    },
    Move {
        horizontal: i32,
        vertical: i32,
    },
}

impl Revision {
    pub fn objects(&self) -> Result<Vec<Object>, EditError> {
        let dialect = self.dialect();
        let mut result = Vec::new();
        for &section in &self.source.sections {
            let data = self.part(Part::Section(section))?;
            let root = self.section_root(data.body())?;
            for (ordinal, (node, kind)) in objects(dialect, &root).enumerate() {
                let title = match kind {
                    ObjectKind::Table { .. } => {
                        let row = dialect.choose("tr", "ROW");
                        let cell = dialect.choose("tc", "CELL");
                        node.named(row)
                            .next()
                            .and_then(|row| row.named(cell).next())
                            .map(xml::Element::text)
                            .unwrap_or_default()
                    }
                    ObjectKind::Picture => node
                        .walk()
                        .find_map(|child| child.attr(dialect.choose("binaryItemIDRef", "BinItem")))
                        .unwrap_or_default()
                        .to_owned(),
                    ObjectKind::Shape => String::new(),
                };
                result.push(Object {
                    id: ObjectId { section, ordinal },
                    kind,
                    title: title.trim().chars().take(48).collect(),
                });
            }
        }
        Ok(result)
    }

    pub fn change_object(
        &self,
        id: ObjectId,
        change: ObjectChange,
        model: &Document,
    ) -> Result<(Self, Updated), EditError> {
        let dialect = self.dialect();
        let part = self.part(Part::Section(id.section))?;
        let source = part.body();
        let root = self.section_root(source)?;
        let (target, kind) = objects(dialect, &root)
            .nth(id.ordinal)
            .ok_or(EditError::NotFound)?;
        let mut edits = Edits::new(source);
        let mut cells = Vec::new();
        match change {
            ObjectChange::Resize { width, height } if kind == ObjectKind::Picture => {
                let size = size(dialect, target).ok_or_else(invalid_xml)?;
                if dialect == Dialect::Hwpx
                    && ["widthRelTo", "heightRelTo"]
                        .iter()
                        .any(|key| size.attr(key).is_some_and(|value| value != "ABSOLUTE"))
                {
                    return Err(EditError::Write(
                        "비율로 정해진 그림 크기는 여기서 바꿀 수 없어요".into(),
                    ));
                }
                let grouped = root.walk().any(|node| {
                    node.local() == dialect.choose("container", "CONTAINER")
                        && node.elements().any(|child| child.opening == target.opening)
                });
                set_size(
                    dialect,
                    size,
                    grouped.then_some(target),
                    &mut edits,
                    width,
                    height,
                )?;
            }
            ObjectChange::Move {
                horizontal,
                vertical,
            } if !matches!(kind, ObjectKind::Table { .. }) => {
                if horizontal.unsigned_abs() > 200_000 || vertical.unsigned_abs() > 200_000 {
                    return Err(EditError::InvalidReplacement);
                }
                let node = shape(dialect, target)
                    .and_then(|shape| shape.named(dialect.choose("pos", "POSITION")).next())
                    .ok_or_else(invalid_xml)?;
                let inline = dialect.choose("treatAsChar", "TreatAsChar");
                if node
                    .attr(inline)
                    .is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"))
                {
                    return Err(EditError::Write(
                        "글자처럼 놓인 개체는 옮길 수 없어요".into(),
                    ));
                }
                node.set(
                    &mut edits,
                    dialect.choose("horzOffset", "HorzOffset"),
                    &horizontal.to_string(),
                );
                node.set(
                    &mut edits,
                    dialect.choose("vertOffset", "VertOffset"),
                    &vertical.to_string(),
                );
            }
            _ => {
                let ObjectKind::Table { rows, columns } = kind else {
                    return Err(EditError::NotFound);
                };
                cells = Table::read(dialect, target, rows, columns)?.change(change, &mut edits)?;
            }
        }
        if edits.patches.is_empty() {
            return Err(no_change());
        }
        for cell in cells {
            strip_layout(cell, &mut edits);
        }
        if let Some(paragraph) = root
            .walk()
            .filter(|node| {
                node.local() == dialect.choose("p", "P")
                    && node.range().contains(&target.opening.start)
            })
            .last()
        {
            super::super::remove_layout(paragraph, &mut edits);
        }
        self.with_edit(id.section, part.with_body(&edits.finish()), None, model)
    }
}

fn strip_layout(node: &xml::Element, edits: &mut Edits<'_>) {
    for layout in node.walk().filter(|node| node.local() == "linesegarray") {
        edits.replace(layout.range(), "");
    }
}

fn objects(
    dialect: Dialect,
    root: &xml::Element,
) -> impl Iterator<Item = (&xml::Element, ObjectKind)> {
    root.walk().filter_map(move |node| {
        let kind = match (dialect, node.local()) {
            (Dialect::Hwpx, "tbl") | (Dialect::Hml, "TABLE") => {
                let rows = grid_dimension(node, dialect.choose("rowCnt", "RowCount"))?;
                let columns = grid_dimension(node, dialect.choose("colCnt", "ColCount"))?;
                ObjectKind::Table { rows, columns }
            }
            (Dialect::Hwpx, "pic") | (Dialect::Hml, "PICTURE") => ObjectKind::Picture,
            (
                Dialect::Hwpx,
                "rect" | "ellipse" | "line" | "polygon" | "arc" | "curve" | "ole" | "container",
            )
            | (
                Dialect::Hml,
                "RECTANGLE" | "ELLIPSE" | "LINE" | "POLYGON" | "ARC" | "CURVE" | "CONTAINER",
            ) => ObjectKind::Shape,
            _ => return None,
        };
        Some((node, kind))
    })
}

fn grid_dimension(node: &xml::Element, key: &str) -> Option<u16> {
    node.number(key)
        .and_then(|value| u16::try_from(value).ok())
        .filter(|value| (1..=256).contains(value))
}

fn shape(dialect: Dialect, node: &xml::Element) -> Option<&xml::Element> {
    match dialect {
        Dialect::Hwpx => Some(node),
        Dialect::Hml => node.named("SHAPEOBJECT").next(),
    }
}

fn size(dialect: Dialect, node: &xml::Element) -> Option<&xml::Element> {
    shape(dialect, node)?
        .named(dialect.choose("sz", "SIZE"))
        .next()
}

fn set_size(
    dialect: Dialect,
    size: &xml::Element,
    grouped: Option<&xml::Element>,
    edits: &mut Edits<'_>,
    width: u32,
    height: u32,
) -> Result<(), EditError> {
    if !(1..=200_000).contains(&width) || !(1..=200_000).contains(&height) {
        return Err(EditError::InvalidReplacement);
    }
    let width = width.to_string();
    let height = height.to_string();
    size.set(edits, dialect.choose("width", "Width"), &width);
    size.set(edits, dialect.choose("height", "Height"), &height);
    let current = grouped.and_then(|picture| match dialect {
        Dialect::Hwpx => picture.named("curSz").next(),
        Dialect::Hml => picture.named("SHAPECOMPONENT").next().or_else(|| {
            picture
                .named("DRAWINGOBJECT")
                .next()?
                .named("SHAPECOMPONENT")
                .next()
        }),
    });
    if let Some(current) = current {
        current.set(edits, dialect.choose("width", "CurWidth"), &width);
        current.set(edits, dialect.choose("height", "CurHeight"), &height);
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Cell<'a> {
    node: &'a xml::Element,
    address: &'a xml::Element,
    size: &'a xml::Element,
    span: &'a xml::Element,
    row: u16,
    column: u16,
    row_span: u16,
    column_span: u16,
}

impl Cell<'_> {
    fn set_extent(
        &self,
        dialect: Dialect,
        vertical: bool,
        span: u16,
        size: i32,
        edits: &mut Edits<'_>,
    ) {
        let keys = AxisKeys::new(dialect, vertical);
        self.span.set(edits, keys.span, &span.to_string());
        self.size.set(edits, keys.size, &size.to_string());
    }

    fn track(&self, vertical: bool) -> (u16, u16) {
        if vertical {
            (self.row, self.row_span)
        } else {
            (self.column, self.column_span)
        }
    }
}

struct CellBox {
    row: u16,
    column: u16,
    rows: u16,
    columns: u16,
    width: i32,
    height: i32,
}

struct AxisKeys {
    address: &'static str,
    span: &'static str,
    size: &'static str,
}

impl AxisKeys {
    fn new(dialect: Dialect, vertical: bool) -> Self {
        let (address, span, size) = match (dialect, vertical) {
            (Dialect::Hwpx, true) => ("rowAddr", "rowSpan", "height"),
            (Dialect::Hwpx, false) => ("colAddr", "colSpan", "width"),
            (Dialect::Hml, true) => ("RowAddr", "RowSpan", "Height"),
            (Dialect::Hml, false) => ("ColAddr", "ColSpan", "Width"),
        };
        Self {
            address,
            span,
            size,
        }
    }
}

struct Table<'a> {
    dialect: Dialect,
    node: &'a xml::Element,
    rows: Vec<&'a xml::Element>,
    cells: Vec<Cell<'a>>,
    columns: u16,
}

impl<'a> Table<'a> {
    fn read(
        dialect: Dialect,
        node: &'a xml::Element,
        rows: u16,
        columns: u16,
    ) -> Result<Self, EditError> {
        let row_nodes: Vec<_> = node.named(dialect.choose("tr", "ROW")).collect();
        if row_nodes.len() != usize::from(rows) {
            return Err(invalid_xml());
        }
        let mut cells = Vec::new();
        let mut occupied = BTreeSet::new();
        for (row_index, row_node) in row_nodes.iter().enumerate() {
            for cell in row_node.named(dialect.choose("tc", "CELL")) {
                let (address, size, span) = match dialect {
                    Dialect::Hwpx => (
                        cell.named("cellAddr").next().ok_or_else(invalid_xml)?,
                        cell.named("cellSz").next().ok_or_else(invalid_xml)?,
                        cell.named("cellSpan").next().ok_or_else(invalid_xml)?,
                    ),
                    Dialect::Hml => (cell, cell, cell),
                };
                let coordinate = |key| {
                    address
                        .number(key)
                        .and_then(|n| u16::try_from(n).ok())
                        .ok_or_else(invalid_xml)
                };
                let row = coordinate(dialect.choose("rowAddr", "RowAddr"))?;
                let column = coordinate(dialect.choose("colAddr", "ColAddr"))?;
                let dimension = |key| {
                    if span.attr(key).is_none() {
                        Ok(1)
                    } else {
                        grid_dimension(span, key).ok_or_else(invalid_xml)
                    }
                };
                let row_span = dimension(dialect.choose("rowSpan", "RowSpan"))?;
                let column_span = dimension(dialect.choose("colSpan", "ColSpan"))?;
                if usize::from(row) != row_index
                    || column >= columns
                    || row + row_span > rows
                    || column + column_span > columns
                {
                    return Err(invalid_xml());
                }
                for r in row..row + row_span {
                    for c in column..column + column_span {
                        if !occupied.insert((r, c)) {
                            return Err(invalid_xml());
                        }
                    }
                }
                cells.push(Cell {
                    node: cell,
                    address,
                    size,
                    span,
                    row,
                    column,
                    row_span,
                    column_span,
                });
            }
        }
        if occupied.len() != usize::from(rows) * usize::from(columns) {
            return Err(invalid_xml());
        }
        Ok(Self {
            dialect,
            node,
            rows: row_nodes,
            cells,
            columns,
        })
    }

    fn change(
        &self,
        action: ObjectChange,
        edits: &mut Edits<'_>,
    ) -> Result<Vec<&'a xml::Element>, EditError> {
        use ObjectChange::*;
        match action {
            CellAlignment {
                row,
                column,
                alignment,
            } => {
                let cell = self.cell(row, column)?;
                let content = cell
                    .node
                    .named(self.dialect.choose("subList", "PARALIST"))
                    .next()
                    .ok_or_else(invalid_xml)?;
                let value = match alignment {
                    Alignment::Top => "Top",
                    Alignment::Center => "Center",
                    Alignment::Bottom => "Bottom",
                };
                content.set(
                    edits,
                    self.dialect.choose("vertAlign", "VertAlign"),
                    &self
                        .dialect
                        .choose(value.to_ascii_uppercase(), value.to_owned()),
                );
                Ok(vec![cell.node])
            }
            CellPadding {
                row,
                column,
                padding,
            } => {
                if padding > 7200 {
                    return Err(EditError::InvalidReplacement);
                }
                let cell = self.cell(row, column)?;
                let format = self.dialect;
                cell.node.set(
                    edits,
                    format.choose("hasMargin", "HasMargin"),
                    format.choose("1", "true"),
                );
                let tag = format.choose("cellMargin", "CELLMARGIN");
                let margin_keys = format.choose(
                    ["left", "right", "top", "bottom"],
                    ["Left", "Right", "Top", "Bottom"],
                );
                if let Some(margin) = cell.node.named(tag).next() {
                    for key in margin_keys {
                        margin.set(edits, key, &padding.to_string());
                    }
                } else {
                    let attrs = margin_keys
                        .map(|key| format!(" {key}=\"{padding}\""))
                        .concat();
                    cell.node
                        .append(edits, format!("<{}{attrs}/>", cell.node.qualified(tag)));
                }
                Ok(vec![cell.node])
            }
            MergeCells {
                first_row,
                first_column,
                last_row,
                last_column,
            } => self.merge(first_row, first_column, last_row, last_column, edits),
            SplitCell { row, column } => self.split(self.cell(row, column)?, edits),
            InsertRow { after } => self.edit_axis(true, after, Axis::Insert, edits),
            InsertColumn { after } => self.edit_axis(false, after, Axis::Insert, edits),
            RemoveRow { row } => self.edit_axis(true, row, Axis::Remove, edits),
            RemoveColumn { column } => self.edit_axis(false, column, Axis::Remove, edits),
            RowHeight { row, height } => self.edit_axis(true, row, Axis::Resize(height), edits),
            ColumnWidth { column, width } => {
                self.edit_axis(false, column, Axis::Resize(width), edits)
            }
            _ => Err(EditError::NotFound),
        }
    }

    fn cell(&self, row: u16, column: u16) -> Result<Cell<'a>, EditError> {
        self.cells
            .iter()
            .copied()
            .find(|cell| {
                (cell.row..cell.row + cell.row_span).contains(&row)
                    && (cell.column..cell.column + cell.column_span).contains(&column)
            })
            .ok_or(EditError::NotFound)
    }

    fn cell_spacing(&self) -> i32 {
        self.node
            .number(self.dialect.choose("cellSpacing", "CellSpacing"))
            .unwrap_or(0)
            .clamp(0, 200_000)
    }

    fn band_sizes(&self, vertical: bool, start: u16, end: u16) -> Vec<i32> {
        let count = if vertical {
            self.rows.len() as u16
        } else {
            self.columns
        };
        let key = AxisKeys::new(self.dialect, vertical).size;
        let spacing = self.cell_spacing();
        (start..end)
            .map(|track| {
                self.track_size(vertical, track, count, key, spacing)
                    .0
                    .max(1)
            })
            .collect()
    }

    fn merge(
        &self,
        first_row: u16,
        first_column: u16,
        last_row: u16,
        last_column: u16,
        edits: &mut Edits<'_>,
    ) -> Result<Vec<&'a xml::Element>, EditError> {
        if first_row > last_row
            || first_column > last_column
            || usize::from(last_row) >= self.rows.len()
            || last_column >= self.columns
        {
            return Err(EditError::InvalidReplacement);
        }
        let row_range = first_row..last_row + 1;
        let column_range = first_column..last_column + 1;
        let mut selected = Vec::new();
        for &cell in &self.cells {
            let row_end = cell.row + cell.row_span;
            let column_end = cell.column + cell.column_span;
            if cell.row >= row_range.end
                || row_end <= row_range.start
                || cell.column >= column_range.end
                || column_end <= column_range.start
            {
                continue;
            }
            if !row_range.contains(&cell.row)
                || row_end > row_range.end
                || !column_range.contains(&cell.column)
                || column_end > column_range.end
            {
                return Err(EditError::Write(
                    "이미 합친 칸은 전체가 들어가게 골라 주세요".into(),
                ));
            }
            selected.push(cell);
        }
        if selected.len() < 2 {
            return Err(no_change());
        }
        selected.sort_by_key(|cell| (cell.row, cell.column));
        let anchor = selected[0];
        let list_tag = self.dialect.choose("subList", "PARALIST");
        let anchor_list = anchor.node.named(list_tag).next().ok_or_else(invalid_xml)?;
        let mut content = String::new();
        for cell in &selected {
            let list = cell.node.named(list_tag).next().ok_or_else(invalid_xml)?;
            if ["linkListIDRef", "linkListNextIDRef"]
                .iter()
                .any(|key| list.number(key).is_some_and(|value| value != 0))
            {
                return Err(EditError::Write(
                    "다른 칸과 글이 이어진 칸은 합칠 수 없어요".into(),
                ));
            }
            if (cell.row, cell.column) != (first_row, first_column) {
                let mut moved = Edits::new(edits.data);
                strip_layout(list, &mut moved);
                let bytes = moved.apply(list.opening.end..list.closing.start);
                content.push_str(std::str::from_utf8(&bytes).map_err(|_| invalid_xml())?);
                edits.replace(cell.node.range(), "");
            }
        }
        if !content.is_empty() {
            anchor_list.append(edits, content);
        }
        let extent = |vertical, start, end| {
            let sizes = self.band_sizes(vertical, start, end);
            let padding = i64::from(end - start - 1) * i64::from(self.cell_spacing());
            (sizes.into_iter().map(i64::from).sum::<i64>() + padding).min(i64::from(i32::MAX))
                as i32
        };
        anchor.set_extent(
            self.dialect,
            true,
            row_range.len() as u16,
            extent(true, row_range.start, row_range.end),
            edits,
        );
        anchor.set_extent(
            self.dialect,
            false,
            column_range.len() as u16,
            extent(false, column_range.start, column_range.end),
            edits,
        );
        Ok(vec![anchor.node])
    }

    fn split(
        &self,
        cell: Cell<'a>,
        edits: &mut Edits<'_>,
    ) -> Result<Vec<&'a xml::Element>, EditError> {
        if cell.row_span == 1 && cell.column_span == 1 {
            return Err(no_change());
        }
        if self.cells.len() - 1 + usize::from(cell.row_span) * usize::from(cell.column_span)
            > 10_000
        {
            return Err(EditError::InvalidReplacement);
        }
        let heights = self.band_sizes(true, cell.row, cell.row + cell.row_span);
        let widths = self.split_widths(cell)?;
        cell.set_extent(self.dialect, true, 1, heights[0], edits);
        cell.set_extent(self.dialect, false, 1, widths[0], edits);
        for (row_offset, &height) in heights.iter().enumerate() {
            let row = cell.row + row_offset as u16;
            let first_column = usize::from(row_offset == 0);
            let mut children = String::new();
            for (column_offset, &width) in widths.iter().enumerate().skip(first_column) {
                let column = cell.column + column_offset as u16;
                children.push_str(&self.blank_cell(
                    cell,
                    CellBox {
                        row,
                        column,
                        rows: 1,
                        columns: 1,
                        width,
                        height,
                    },
                ));
            }
            if children.is_empty() {
                continue;
            }
            if let Some(before) = self
                .cells
                .iter()
                .filter(|other| other.row == row && other.column >= cell.column + cell.column_span)
                .min_by_key(|other| other.column)
            {
                let at = before.node.range().start;
                edits.replace(at..at, children);
            } else {
                self.rows[usize::from(row)].append(edits, children);
            }
        }
        Ok(vec![cell.node])
    }

    fn split_widths(&self, cell: Cell<'_>) -> Result<Vec<i32>, EditError> {
        let end = cell.column + cell.column_span;
        let key = AxisKeys::new(self.dialect, false).size;
        let spacing = self.cell_spacing();
        let width = cell.size.number(key).ok_or_else(invalid_xml)?;
        let available = i64::from(width) - i64::from(spacing) * i64::from(cell.column_span - 1);
        if available < i64::from(cell.column_span) {
            return Err(EditError::InvalidReplacement);
        }
        let mut widths = self.band_sizes(false, cell.column, end);
        if widths.iter().copied().map(i64::from).sum::<i64>() == available {
            return Ok(widths);
        }
        let mut measures = Vec::new();
        for other in &self.cells {
            if other.column < cell.column || other.column + other.column_span > end {
                continue;
            }
            if let Some(width) = other.size.number(key).filter(|&width| width > 0) {
                let span = other.column_span;
                measures.push((
                    span,
                    other.column - cell.column,
                    width - spacing * i32::from(span - 1),
                ));
            }
        }
        measures.sort_unstable();
        widths.fill(0);
        Self::distribute(&mut widths, &measures);
        for (span, start, size) in measures {
            let covered = &widths[usize::from(start)..usize::from(start + span)];
            if covered.iter().copied().map(i64::from).sum::<i64>() != i64::from(size) {
                return Err(EditError::InvalidReplacement);
            }
        }
        Ok(widths)
    }

    fn edit_axis(
        &self,
        vertical: bool,
        index: u16,
        action: Axis,
        edits: &mut Edits<'_>,
    ) -> Result<Vec<&'a xml::Element>, EditError> {
        let format = self.dialect;
        let count = if vertical {
            self.rows.len() as u16
        } else {
            self.columns
        };
        if index >= count {
            return Err(EditError::NotFound);
        }
        let keys = AxisKeys::new(format, vertical);
        let spacing = self.cell_spacing();
        let (old, identifiable) = self.track_size(vertical, index, count, keys.size, spacing);
        if matches!(action, Axis::Resize(_)) && !identifiable {
            return Err(EditError::Write(
                "이 행이나 열은 합친 칸에만 걸쳐 있어 따로 크기를 바꿀 수 없어요".into(),
            ));
        }
        let (new_count, delta) = match action {
            Axis::Resize(value) if (1..=200_000).contains(&value) => {
                (count, i64::from(value) - i64::from(old))
            }
            Axis::Insert if count < 256 => (count + 1, i64::from(old) + i64::from(spacing)),
            Axis::Remove if count > 1 => (count - 1, -i64::from(old) - i64::from(spacing)),
            _ => return Err(EditError::InvalidReplacement),
        };
        if new_count != count {
            self.shift_zones(vertical, index, action, edits)?;
            self.set_count(vertical, new_count, edits);
        }

        let deleted_row = vertical && matches!(action, Axis::Remove);
        let inserted_row = vertical && matches!(action, Axis::Insert);
        let mut row_cells = Vec::new();
        let mut resized = Vec::new();
        let mut cell_count = self.cells.len();
        for &cell in &self.cells {
            let (start, span) = cell.track(vertical);
            let end = start + span;
            let covers = (start..end).contains(&index);
            let (address, new_span) = match action {
                Axis::Insert => (
                    start + u16::from(start > index),
                    span + u16::from(covers && end > index + 1),
                ),
                Axis::Remove => (start - u16::from(start > index), span - u16::from(covers)),
                Axis::Resize(_) => (start, span),
            };

            if new_span == 0 {
                if !deleted_row {
                    edits.replace(cell.node.range(), "");
                }
                continue;
            }

            let reshaped = new_span != span || matches!(action, Axis::Resize(_)) && covers;
            let patch = |edits: &mut Edits<'_>| {
                if address != start {
                    cell.address.set(edits, keys.address, &address.to_string());
                }
                if new_span != span {
                    cell.span.set(edits, keys.span, &new_span.to_string());
                }
                let change = match action {
                    Axis::Resize(_) if covers => delta,
                    Axis::Insert | Axis::Remove if new_span != span => delta,
                    _ => 0,
                };
                let value = match action {
                    Axis::Resize(value) if covers && span == 1 => i64::from(value),
                    _ if change == 0 => return,
                    _ => {
                        let previous =
                            cell.size
                                .number(keys.size)
                                .map(i64::from)
                                .unwrap_or_else(|| {
                                    i64::from(old) * i64::from(span)
                                        + i64::from(spacing) * i64::from(span - 1)
                                });
                        (previous + change).clamp(1, i64::from(i32::MAX))
                    }
                };
                cell.size.set(edits, keys.size, &value.to_string());
            };

            if deleted_row && start == index {
                let mut moved = Edits::new(edits.data);
                patch(&mut moved);
                if reshaped {
                    strip_layout(cell.node, &mut moved);
                }
                let bytes = moved.apply(cell.node.range());
                let markup = String::from_utf8(bytes).map_err(|_| invalid_xml())?;
                row_cells.push((cell.column, markup));
            } else {
                patch(edits);
                if reshaped {
                    resized.push(cell.node);
                }
            }

            if matches!(action, Axis::Insert) && end == index + 1 {
                cell_count += 1;
                if cell_count > 10_000 {
                    return Err(EditError::InvalidReplacement);
                }
                let blank = self.blank_cell(
                    cell,
                    self.inserted_cell_box(
                        cell,
                        vertical,
                        index + 1,
                        if old > 0 { old } else { 1200 },
                    ),
                );
                if inserted_row {
                    row_cells.push((cell.column, blank));
                } else {
                    let at = cell.node.range().end;
                    edits.replace(at..at, blank);
                }
            }
        }

        if inserted_row {
            row_cells.sort_by_key(|(column, _)| *column);
            let children = row_cells
                .into_iter()
                .map(|(_, xml)| xml)
                .collect::<String>();
            let row = self.rows[usize::from(index)];
            let at = row.range().end;
            edits.replace(at..at, format!("<{0}>{children}</{0}>", row.name));
        } else if deleted_row {
            edits.replace(self.rows[usize::from(index)].range(), "");
            if !row_cells.is_empty() {
                let next = self.rows[usize::from(index + 1)];
                row_cells.sort_by_key(|(column, _)| *column);
                let next_cells: BTreeMap<_, _> = self
                    .cells
                    .iter()
                    .filter(|cell| cell.row == index + 1)
                    .map(|cell| (cell.column, cell.node.range().start))
                    .collect();
                let mut trailing = String::new();
                for (column, markup) in row_cells {
                    if let Some((_, &at)) = next_cells.range(column + 1..).next() {
                        edits.replace(at..at, markup);
                    } else {
                        trailing.push_str(&markup);
                    }
                }
                if !trailing.is_empty() {
                    next.append(edits, trailing);
                }
            }
        }

        if let Some(size) = size(format, self.node).filter(|_| delta != 0) {
            if let Some(total) = size.number(keys.size).filter(|value| *value > 0) {
                size.set(
                    edits,
                    keys.size,
                    &(i64::from(total) + delta)
                        .clamp(1, i64::from(i32::MAX))
                        .to_string(),
                );
            }
        }
        Ok(resized)
    }

    fn track_size(
        &self,
        vertical: bool,
        index: u16,
        count: u16,
        key: &str,
        spacing: i32,
    ) -> (i32, bool) {
        let mut measures = Vec::new();
        let mut has_single_cell = false;
        for cell in &self.cells {
            let (start, span) = cell.track(vertical);
            has_single_cell |= start == index && span == 1;
            let Some(size) = cell.size.number(key).filter(|value| *value > 0) else {
                continue;
            };
            let across_spacing = spacing * i32::from(span - 1);
            measures.push((span, start, (size - across_spacing).max(1)));
        }
        measures.sort_unstable();
        let index = usize::from(index);
        let mut tracks = vec![0; usize::from(count)];
        let mut edges = vec![Vec::new(); usize::from(count) + 1];
        for &(span, start, size) in &measures {
            let first = usize::from(start);
            if span == 1 {
                tracks[first] = tracks[first].max(size);
            }
        }
        if tracks[index] > 0 {
            return (tracks[index], true);
        }
        for &(span, start, size) in &measures {
            let first = usize::from(start);
            let last = first + usize::from(span);
            edges[first].push((last, i64::from(size)));
            edges[last].push((first, -i64::from(size)));
        }
        let mut offsets = vec![None; edges.len()];
        offsets[index] = Some(0);
        let mut pending = vec![index];
        while let Some(first) = pending.pop() {
            let offset = offsets[first].unwrap();
            for &(last, distance) in &edges[first] {
                if offsets[last].is_none() {
                    offsets[last] = Some(offset + distance);
                    pending.push(last);
                }
            }
        }
        let distinct_size = offsets[index + 1];
        if let Some(size) = distinct_size
            .and_then(|size| i32::try_from(size).ok())
            .filter(|&size| size > 0)
        {
            return (size, true);
        }

        Self::distribute(&mut tracks, &measures);
        let size = match tracks[index] {
            0 if has_single_cell => 0,
            0 => 1200,
            size => size,
        };
        (size, has_single_cell)
    }

    fn distribute(tracks: &mut [i32], measures: &[(u16, u16, i32)]) {
        for &(span, start, size) in measures {
            let covered = &mut tracks[usize::from(start)..usize::from(start + span)];
            let unknown = covered.iter().filter(|&&value| value == 0).count() as i64;
            if unknown > 0 {
                let known = covered.iter().map(|&value| i64::from(value)).sum::<i64>();
                let available = (i64::from(size) - known).max(unknown);
                for (position, track) in covered.iter_mut().filter(|value| **value == 0).enumerate()
                {
                    let units =
                        available / unknown + i64::from((position as i64) < available % unknown);
                    *track = units as i32;
                }
            }
        }
    }

    fn shift_zones(
        &self,
        vertical: bool,
        index: u16,
        action: Axis,
        edits: &mut Edits<'_>,
    ) -> Result<(), EditError> {
        let (start, end) = match (self.dialect, vertical) {
            (Dialect::Hwpx, true) => ("startRowAddr", "endRowAddr"),
            (Dialect::Hwpx, false) => ("startColAddr", "endColAddr"),
            (Dialect::Hml, true) => ("StartRowAddr", "EndRowAddr"),
            (Dialect::Hml, false) => ("StartColAddr", "EndColAddr"),
        };
        let index = i32::from(index);
        for list in self
            .node
            .elements()
            .filter(|node| node.local().eq_ignore_ascii_case("cellZoneList"))
        {
            let mut remaining = 0;
            for zone in list
                .elements()
                .filter(|node| node.local().eq_ignore_ascii_case("cellZone"))
            {
                let first = zone.number(start).ok_or_else(invalid_xml)?;
                let last = zone.number(end).ok_or_else(invalid_xml)?;
                let count = if vertical {
                    self.rows.len() as i32
                } else {
                    i32::from(self.columns)
                };
                if first < 0 || first > last || last >= count {
                    return Err(invalid_xml());
                }
                let (first, last) = match action {
                    Axis::Insert => (
                        first + i32::from(first > index),
                        last + i32::from(last > index),
                    ),
                    Axis::Remove if first == index && last == index => {
                        edits.replace(zone.range(), "");
                        continue;
                    }
                    Axis::Remove => (
                        first - i32::from(first > index),
                        last - i32::from(last >= index),
                    ),
                    Axis::Resize(_) => unreachable!(),
                };
                zone.set(edits, start, &first.to_string());
                zone.set(edits, end, &last.to_string());
                remaining += 1;
            }
            let count = self.dialect.choose("itemCnt", "Count");
            if list.attr(count).is_some() {
                list.set(edits, count, &remaining.to_string());
            }
        }
        Ok(())
    }

    fn set_count(&self, vertical: bool, count: u16, edits: &mut Edits<'_>) {
        let key = match (self.dialect, vertical) {
            (Dialect::Hwpx, true) => "rowCnt",
            (Dialect::Hwpx, false) => "colCnt",
            (Dialect::Hml, true) => "RowCount",
            (Dialect::Hml, false) => "ColCount",
        };
        self.node.set(edits, key, &count.to_string());
    }

    fn inserted_cell_box(
        &self,
        source: Cell<'_>,
        vertical: bool,
        index: u16,
        track_size: i32,
    ) -> CellBox {
        let size = |key: &str| {
            source
                .size
                .number(key)
                .filter(|value| *value > 0)
                .unwrap_or(1200)
        };
        let width = AxisKeys::new(self.dialect, false).size;
        let height = AxisKeys::new(self.dialect, true).size;
        let (row, column, rows, columns, width, height) = if vertical {
            (
                index,
                source.column,
                1,
                source.column_span,
                size(width),
                track_size,
            )
        } else {
            (
                source.row,
                index,
                source.row_span,
                1,
                track_size,
                size(height),
            )
        };
        CellBox {
            row,
            column,
            rows,
            columns,
            width,
            height,
        }
    }

    fn blank_cell(&self, source: Cell<'_>, bounds: CellBox) -> String {
        let CellBox {
            row,
            column,
            rows,
            columns,
            width,
            height,
        } = bounds;
        let border = source
            .node
            .number(self.dialect.choose("borderFillIDRef", "BorderFill"))
            .unwrap_or(0);
        match self.dialect {
            Dialect::Hwpx => {
                let q = |name| source.node.qualified(name);
                let (cell, sub, para, run, addr, span, sz, margin) = (
                    q("tc"),
                    q("subList"),
                    q("p"),
                    q("run"),
                    q("cellAddr"),
                    q("cellSpan"),
                    q("cellSz"),
                    q("cellMargin"),
                );
                format!(
                    concat!(
                        "<{cell} name=\"\" header=\"0\" hasMargin=\"0\" protect=\"0\" editable=\"0\" dirty=\"0\" borderFillIDRef=\"{border}\">",
                        "<{sub} id=\"\" textDirection=\"HORIZONTAL\" lineWrap=\"BREAK\" vertAlign=\"TOP\" linkListIDRef=\"0\" linkListNextIDRef=\"0\" textWidth=\"0\" textHeight=\"0\" hasTextRef=\"0\" hasNumRef=\"0\">",
                        "<{para} id=\"0\" paraPrIDRef=\"0\" styleIDRef=\"0\" pageBreak=\"0\" columnBreak=\"0\" merged=\"0\"><{run} charPrIDRef=\"0\"/></{para}></{sub}>",
                        "<{addr} colAddr=\"{column}\" rowAddr=\"{row}\"/><{span} colSpan=\"{columns}\" rowSpan=\"{rows}\"/><{sz} width=\"{width}\" height=\"{height}\"/><{margin} left=\"0\" right=\"0\" top=\"0\" bottom=\"0\"/></{cell}>"
                    ),
                    cell = cell,
                    sub = sub,
                    para = para,
                    run = run,
                    addr = addr,
                    span = span,
                    sz = sz,
                    margin = margin,
                    border = border,
                    column = column,
                    row = row,
                    width = width,
                    height = height,
                    columns = columns,
                    rows = rows
                )
            }
            Dialect::Hml => {
                format!(
                    "<CELL ColAddr=\"{column}\" RowAddr=\"{row}\" ColSpan=\"{columns}\" RowSpan=\"{rows}\" Width=\"{width}\" Height=\"{height}\" BorderFill=\"{border}\"><PARALIST><P ParaShape=\"0\" Style=\"0\"><TEXT CharShape=\"0\"/></P></PARALIST></CELL>"
                )
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Axis {
    Insert,
    Remove,
    Resize(u32),
}

#[cfg(test)]
mod tests;

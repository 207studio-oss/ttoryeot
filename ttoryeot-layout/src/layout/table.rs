use super::block::{Block, FragmentLimits, Lines};
use super::index::{
    Boundary, FIT_TOLERANCE, Side, TableIndex, col_span, row_span, stored_row_heights,
};
use super::object::{Edge, LineGrid, border_items, frame_items};
use super::record::Flags;
use super::{Renderer, body_height, body_rect, page_scale, pt};
use crate::components::Kind;
use crate::scene::{Item, Rect};
use hwp_model::{Cell, Paragraph, RunItem, Section, Table, line_ranges};
use std::collections::HashMap;
use std::sync::Arc;

struct Paged<'a> {
    block: Block<'a>,
    fragments: Vec<Lines>,
}

struct Piece {
    repeated: usize,
    rows: Vec<(usize, f64)>,
}

struct Split<'a> {
    pieces: Vec<Piece>,
    cells: HashMap<usize, Paged<'a>>,
    stretched: bool,
}

fn stack_offsets(cell: &Cell) -> Vec<f64> {
    let mut offsets = Vec::with_capacity(cell.paragraphs.len());
    let mut floor: Option<f64> = None;
    let mut offset = 0.0;
    for para in &cell.paragraphs {
        if let (Some(first), Some(last)) = (para.line_segs.first(), para.line_segs.last()) {
            let needed = floor.map_or(0.0, |floor| floor - first.vertpos);
            offset = if needed > FIT_TOLERANCE { needed } else { 0.0 };
            floor = Some(last.vertpos + offset + last.vertsize + last.spacing);
        }
        offsets.push(offset);
    }
    offsets
}

fn lines_bottom(block: &Block<'_>, lines: &Lines) -> f64 {
    lines
        .iter()
        .flat_map(|(pi, lines)| lines.iter().map(|li| &block.paragraphs[*pi].segs[*li]))
        .map(|seg| seg.vertpos + seg.vertsize)
        .fold(0.0, f64::max)
}

fn content_width(cell: &Cell, columns: &[f64], spacing: f64) -> f64 {
    let margins = cell.margins.left + cell.margins.right;
    match index_in(cell.col, columns.len()) {
        Some(col) => {
            let end = columns.len().min(col + cell.col_span.max(1) as usize);
            (columns[col..end].iter().sum::<f64>() + (end - col).saturating_sub(1) as f64 * spacing
                - margins)
                .max(0.0)
        }
        None => (cell.width - margins).max(0.0),
    }
}

const SETTLE_PASSES: usize = 3;

fn spacing(table: &Table) -> f64 {
    table.cell_spacing.max(0.0)
}

fn row_count(table: &Table) -> usize {
    table.rows.max(1) as usize
}

fn index_in(value: i32, len: usize) -> Option<usize> {
    usize::try_from(value).ok().filter(|value| *value < len)
}

type Fills<'f> = HashMap<i32, &'f hwp_model::BorderFill>;

fn vertical_at<'f>(
    table: &Table,
    index: &TableIndex,
    fills: &Fills<'f>,
    row: usize,
    boundary: usize,
) -> Option<&'f hwp_model::Border> {
    let (row, boundary) = (row as i64, boundary as i64);
    [Side::End, Side::Start]
        .into_iter()
        .filter_map(|side| {
            let cell = &table.cells[index.at(Boundary::Column, boundary, side, row)?];
            let fill = fills.get(&cell.border_fill_id)?;
            let border = if side == Side::End {
                &fill.right
            } else {
                &fill.left
            };
            (border.border_type != "NONE").then_some(border)
        })
        .max_by(|a, b| a.width.total_cmp(&b.width))
}

fn crossing_double<'f>(
    table: &Table,
    index: &TableIndex,
    fills: &Fills<'f>,
    cell: &Cell,
    row: usize,
    col: usize,
) -> Option<&'f hwp_model::Border> {
    let line = if row == 0 {
        row_span(cell).start
    } else {
        row_span(cell).end
    };
    let boundary = if col == 0 {
        col_span(cell).start
    } else {
        col_span(cell).end
    };
    let edges = |beyond: bool| {
        let side = if beyond == (col == 1) {
            Side::Start
        } else {
            Side::End
        };
        [line - 1, line].into_iter().filter_map(move |position| {
            let other = &table.cells[index.at(Boundary::Column, boundary, side, position)?];
            let fill = fills.get(&other.border_fill_id)?;
            let border = if position < line {
                (row_span(other).end == line).then_some(&fill.bottom)?
            } else {
                (row_span(other).start == line).then_some(&fill.top)?
            };
            (border.border_type != "NONE").then_some(border)
        })
    };
    let cross = edges(true).max_by(|a, b| a.width.total_cmp(&b.width))?;
    let own = edges(false).map(|border| border.width).fold(0.0, f64::max);
    (cross.border_type.starts_with("DOUBLE") && cross.width > own).then_some(cross)
}

fn left_neighbor<'t>(
    table: &'t Table,
    index: &TableIndex,
    cell: &Cell,
    bottom: bool,
) -> Option<&'t Cell> {
    let edge = |c: &Cell| {
        if bottom {
            row_span(c).end
        } else {
            row_span(c).start
        }
    };
    let position = if bottom { edge(cell) - 1 } else { edge(cell) };
    let other = index.at(Boundary::Column, i64::from(cell.col), Side::End, position)?;
    Some(&table.cells[other]).filter(|other| edge(other) == edge(cell))
}

fn border_joins(
    table: &Table,
    index: &TableIndex,
    cell: &Cell,
    fills: &Fills<'_>,
    vertical: bool,
) -> [[bool; 2]; 2] {
    let continues = |low: bool, forward: bool| {
        let (rows, cols) = (row_span(cell), col_span(cell));
        let (along, across, boundary) = if vertical {
            (rows, cols, Boundary::Column)
        } else {
            (cols, rows, Boundary::Row)
        };
        let next = if forward { along.end } else { along.start - 1 };
        let (line, side) = if low {
            (across.start, Side::Start)
        } else {
            (across.end, Side::End)
        };
        let border = |fill: &hwp_model::BorderFill| {
            let border = match (vertical, low) {
                (false, true) => &fill.top,
                (false, false) => &fill.bottom,
                (true, true) => &fill.left,
                (true, false) => &fill.right,
            };
            (border.border_type.clone(), border.width)
        };
        let Some(own) = fills.get(&cell.border_fill_id).map(|fill| border(fill)) else {
            return false;
        };
        index.at(boundary, line, side, next).is_some_and(|other| {
            fills
                .get(&table.cells[other].border_fill_id)
                .is_some_and(|fill| border(fill) == own)
        })
    };
    if vertical {
        [
            [continues(true, false), continues(false, false)],
            [continues(true, true), continues(false, true)],
        ]
    } else {
        [
            [continues(true, false), continues(true, true)],
            [continues(false, false), continues(false, true)],
        ]
    }
}

fn grid_edges(len: usize, spans: &[(usize, usize, f64)], spacing: f64) -> Vec<Option<f64>> {
    let mut edges: Vec<Option<f64>> = vec![None; len + 1];
    edges[0] = Some(0.0);
    let mut changed = true;
    while changed {
        changed = false;
        for &(start, end, size) in spans {
            match (edges[start], edges[end]) {
                (Some(left), None) => edges[end] = Some(left + size + spacing),
                (None, Some(right)) => edges[start] = Some(right - size - spacing),
                _ => continue,
            }
            changed = true;
        }
    }
    edges
}

fn header_bottom_drawn(
    table: &Table,
    index: &TableIndex,
    fills: &Fills<'_>,
    row: usize,
    cols: std::ops::Range<usize>,
) -> bool {
    let cols = cols.start as i64..cols.end as i64;
    let mut above = index
        .overlapping(Boundary::Row, row as i64 + 1, Side::End, cols)
        .peekable();
    above.peek().is_some()
        && above.all(|cell| {
            fills
                .get(&table.cells[cell].border_fill_id)
                .is_some_and(|fill| fill.bottom.border_type != "NONE")
        })
}

impl<'a> Renderer<'a> {
    fn table_index(&mut self, table: &'a Table) -> Arc<TableIndex> {
        self.table_indexes
            .entry(table as *const Table as usize)
            .or_insert_with(|| Arc::new(TableIndex::new(table)))
            .clone()
    }

    pub(crate) fn grid(&mut self, table: &'a Table) -> (Vec<f64>, Vec<f64>) {
        let key = table as *const Table as usize;
        if let Some(grid) = self.grids.get(&key) {
            return grid.clone();
        }
        let spacing = spacing(table);
        let mut columns = vec![0.0f64; table.cols.max(1) as usize];
        let mut rows = vec![0.0f64; row_count(table)];
        for cell in &table.cells {
            if cell.col_span == 1
                && let Some(col) = index_in(cell.col, columns.len())
            {
                columns[col] = columns[col].max(cell.width);
            }
        }
        let spans: Vec<(usize, usize, f64)> = columns
            .iter()
            .enumerate()
            .filter(|(_, width)| **width > 0.0)
            .map(|(col, width)| (col, col + 1, *width))
            .chain(table.cells.iter().filter_map(|cell| {
                let col = index_in(cell.col, columns.len())?;
                let end = columns.len().min(col + cell.col_span.max(1) as usize);
                (cell.col_span > 1 && cell.width > 0.0).then_some((col, end, cell.width))
            }))
            .collect();
        let edges = grid_edges(columns.len(), &spans, spacing);
        for (col, column) in columns.iter_mut().enumerate() {
            if *column == 0.0
                && let (Some(left), Some(right)) = (edges[col], edges[col + 1])
            {
                *column = (right - left - spacing).max(0.0);
            }
        }
        for cell in &table.cells {
            if cell.col_span > 1
                && let Some(col) = index_in(cell.col, columns.len())
            {
                let span: Vec<usize> =
                    (col..columns.len().min(col + cell.col_span as usize)).collect();
                let known = span.iter().map(|i| columns[*i]).sum::<f64>()
                    + span.len().saturating_sub(1) as f64 * spacing;
                let zeros: Vec<usize> = span
                    .iter()
                    .copied()
                    .filter(|i| columns[*i] == 0.0)
                    .collect();
                if !zeros.is_empty() {
                    let each = (cell.width - known).max(0.0) / zeros.len() as f64;
                    for i in zeros {
                        columns[i] = each;
                    }
                }
            }
        }
        let short =
            table.width - columns.iter().sum::<f64>() - (columns.len() + 1) as f64 * spacing;
        if short > 0.0
            && let Some(last) = columns.last_mut()
        {
            *last += short;
        }
        let widths: Vec<f64> = table
            .cells
            .iter()
            .map(|cell| content_width(cell, &columns, spacing))
            .collect();
        let split_table = self.table_index(table).split;
        let contents: Vec<f64> = table
            .cells
            .iter()
            .zip(&widths)
            .map(|(cell, width)| {
                if index_in(cell.col, columns.len()).is_some()
                    && index_in(cell.row, rows.len()).is_some()
                {
                    self.saved_cell_content_height(cell, *width, !split_table)
                } else {
                    0.0
                }
            })
            .collect();
        for (cell, content) in table.cells.iter().zip(&contents) {
            if cell.row_span == 1
                && let Some(row) = index_in(cell.row, rows.len())
            {
                rows[row] = rows[row].max(
                    cell.height
                        .max(content + cell.margins.top + cell.margins.bottom),
                );
            }
        }
        let spans: Vec<(usize, usize, f64)> = rows
            .iter()
            .enumerate()
            .filter(|(_, height)| **height > 0.0)
            .map(|(row, height)| (row, row + 1, *height))
            .chain(table.cells.iter().filter_map(|cell| {
                let row = index_in(cell.row, rows.len())?;
                let end = rows.len().min(row + cell.row_span.max(1) as usize);
                (cell.row_span > 1 && cell.height > 0.0).then_some((row, end, cell.height))
            }))
            .collect();
        let edges = grid_edges(rows.len(), &spans, spacing);
        for (row, height) in rows.iter_mut().enumerate() {
            if *height == 0.0
                && let (Some(top), Some(bottom)) = (edges[row], edges[row + 1])
            {
                *height = (bottom - top - spacing).max(0.0);
            }
        }
        for (cell, content) in table.cells.iter().zip(&contents) {
            if cell.row_span > 1
                && let Some(row) = index_in(cell.row, rows.len())
            {
                let span: Vec<usize> =
                    (row..rows.len().min(row + cell.row_span as usize)).collect();
                let sum = |rows: &[f64]| {
                    span.iter().map(|i| rows[*i]).sum::<f64>()
                        + span.len().saturating_sub(1) as f64 * spacing
                };
                let zeros: Vec<usize> = span.iter().copied().filter(|i| rows[*i] == 0.0).collect();
                if !zeros.is_empty() {
                    let each = (cell.height - sum(&rows)).max(0.0) / zeros.len() as f64;
                    for i in zeros {
                        rows[i] = each;
                    }
                }
                if !split_table {
                    let need = cell
                        .height
                        .max(content + cell.margins.top + cell.margins.bottom);
                    let have = sum(&rows);
                    if need > have
                        && let Some(last) = span.last()
                    {
                        rows[*last] += need - have;
                    }
                }
            }
        }
        self.grids.insert(key, (columns.clone(), rows.clone()));
        (columns, rows)
    }

    pub(crate) fn stacked_growth(&mut self, table: &'a Table, line_height: f64) -> f64 {
        if self.table_index(table).split
            || !table.cells.iter().any(|cell| {
                stack_offsets(cell).iter().any(|offset| *offset > 0.0)
                    || cell.paragraphs.iter().any(|para| para.line_segs.is_empty())
            })
        {
            return 0.0;
        }
        let (_, rows) = self.grid(table);
        let height = rows.iter().sum::<f64>()
            + (rows.len() + 1) as f64 * spacing(table)
            + table.out_margins.top
            + table.out_margins.bottom;
        let growth = height - line_height;
        if growth > FIT_TOLERANCE { growth } else { 0.0 }
    }

    fn merged_extra(
        &mut self,
        table: &'a Table,
        columns: &[f64],
        rows: &[f64],
        drawn: Option<&[f64]>,
    ) -> Vec<f64> {
        let spacing = spacing(table);
        let measured = drawn.unwrap_or(rows);
        let restack = !self.table_index(table).split;
        let mut extra = vec![0.0f64; rows.len()];
        for cell in &table.cells {
            if cell.row_span <= 1 {
                continue;
            }
            let Some(row) = index_in(cell.row, rows.len()) else {
                continue;
            };
            let end = rows.len().min(row + cell.row_span as usize);
            let Some(last) = end.checked_sub(1) else {
                continue;
            };
            let width = content_width(cell, columns, spacing);
            let content = self.saved_cell_content_height(cell, width, restack)
                + cell.margins.top
                + cell.margins.bottom;
            let need = cell.height.max(content);
            let before = measured[row..last].iter().sum::<f64>() + (last - row) as f64 * spacing;
            let room = (need - before).max(0.0);
            if room > rows[last] {
                extra[last] = extra[last].max(room - rows[last]);
            }
        }
        extra
    }

    fn squeezed<T>(&mut self, cell: &Cell, run: impl FnOnce(&mut Self) -> T) -> T {
        let saved = std::mem::replace(&mut self.cell_squeeze, cell.line_wrap == "SQUEEZE");
        let out = run(self);
        self.cell_squeeze = saved;
        out
    }

    fn cell_block(&mut self, cell: &'a Cell, width: f64, restack: bool) -> Block<'a> {
        let offsets = if restack {
            stack_offsets(cell)
        } else {
            Vec::new()
        };
        self.squeezed(cell, |renderer| {
            renderer.measure_block(&cell.paragraphs, width.max(0.0), &offsets)
        })
    }

    fn cell_height(&mut self, cell: &'a Cell, block: &Block<'a>, only: Option<&Lines>) -> f64 {
        self.squeezed(cell, |renderer| {
            let mut bottom = 0.0f64;
            for (pi, (para, resolved)) in cell.paragraphs.iter().zip(&block.paragraphs).enumerate()
            {
                let selected: Vec<usize> = match only {
                    Some(only) => match only.get(&pi) {
                        Some(lines) => lines.iter().copied().collect(),
                        None => continue,
                    },
                    None => (0..resolved.segs.len()).collect(),
                };
                for li in &selected {
                    let seg = &resolved.segs[*li];
                    bottom = bottom.max(seg.vertpos + seg.vertsize);
                }
                bottom =
                    bottom.max(renderer.floating_bottom_in_segs(para, &resolved.segs, &selected));
            }
            bottom
        })
    }

    fn saved_cell_content_height(&mut self, cell: &'a Cell, width: f64, restack: bool) -> f64 {
        let block = self.cell_block(cell, width, restack);
        self.cell_height(cell, &block, None)
    }

    fn floating_bottom_in_segs(
        &mut self,
        para: &'a Paragraph,
        segs: &[hwp_model::LineSeg],
        selected: &[usize],
    ) -> f64 {
        let stream = self.atoms(para);
        let ranges = line_ranges(segs, stream.len());
        let mut bottom = 0.0f64;
        for li in selected {
            let top = segs[*li].vertpos;
            for atom in &stream[ranges[*li].clone()] {
                let Some(item) = atom.object else {
                    continue;
                };
                let pos = super::object_pos(item);
                if pos.treat_as_char || pos.vert_rel_to != "PARA" || !pos.flow_with_text {
                    continue;
                }
                let (_, height) = self.object_size(item);
                let margins = super::object_margins(item);
                bottom = bottom.max(
                    top + pos.vert_offset.max(0.0)
                        + margins.top
                        + f64::from(height) * 100.0
                        + margins.bottom,
                );
            }
        }
        bottom
    }

    pub(crate) fn layout_table(
        &mut self,
        table: &'a Table,
        origin: (f32, f32),
        section: &'a Section,
    ) {
        let (columns, natural) = self.grid(table);
        let extra = if self.table_index(table).split {
            self.merged_extra(table, &columns, &natural, None)
        } else {
            vec![0.0; natural.len()]
        };
        let rows: Vec<(usize, f64)> = natural
            .iter()
            .zip(&extra)
            .map(|(height, extra)| height + extra)
            .enumerate()
            .collect();
        self.draw_table_piece(
            table,
            &columns,
            &rows,
            &|_| None,
            &HashMap::new(),
            origin,
            section,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_table_piece(
        &mut self,
        table: &'a Table,
        columns: &[f64],
        rows: &[(usize, f64)],
        fragment: &dyn Fn(usize) -> Option<usize>,
        paged: &HashMap<usize, Paged<'a>>,
        origin: (f32, f32),
        section: &'a Section,
    ) {
        let page = &section.page;
        let grid = if page_scale(self.doc.track_changes, pt(page.width), section) == 1.0 {
            let body = body_rect(page);
            LineGrid::Body(body.x, body.y)
        } else {
            LineGrid::Scaled
        };
        let spacing = pt(spacing(table));
        let mut col_x = vec![spacing];
        for width in columns {
            col_x.push(col_x[col_x.len() - 1] + pt(*width) + spacing);
        }
        let mut row_y = vec![spacing];
        for (_, height) in rows {
            row_y.push(row_y[row_y.len() - 1] + pt(*height) + spacing);
        }
        let index = self.table_index(table);
        let restack = !index.split;
        let leading = rows
            .iter()
            .take(index.header_rows)
            .enumerate()
            .take_while(|(at, (row, _))| at == row)
            .count();
        let repeated = match rows.get(leading) {
            Some((row, _)) if leading > 0 && *row != leading => leading,
            _ => 0,
        };
        let mut borders: Vec<Item> = Vec::new();
        let flags = Flags {
            floating: !table.pos.treat_as_char && !self.rec.inside_object(),
            behind: self.behind,
            hidden: false,
        };
        self.rec.begin(Kind::Table, "표", "", flags);
        self.rec_extend(Rect::new(
            origin.0,
            origin.1,
            col_x[col_x.len() - 1],
            row_y[row_y.len() - 1],
        ));
        for ci in index.cells_in(table, rows) {
            let cell = &table.cells[ci];
            let Some(col) = index_in(cell.col, columns.len()) else {
                continue;
            };
            let span = row_span(cell);
            let first = rows.partition_point(|(row, _)| (*row as i64) < span.start);
            let end_row = rows.partition_point(|(row, _)| (*row as i64) < span.end);
            if first >= end_row {
                continue;
            }
            let last = end_row - 1;
            let x = origin.0 + col_x[col];
            let y = origin.1 + row_y[first];
            let end = (col + cell.col_span.max(1) as usize).min(col_x.len() - 1);
            let rect = Rect::new(
                x,
                y,
                col_x[end] - col_x[col] - spacing,
                row_y[last + 1] - row_y[first] - spacing,
            );
            let span_text = if cell.row_span > 1 || cell.col_span > 1 {
                format!("{}행 {}열 병합", cell.row_span.max(1), cell.col_span.max(1))
            } else {
                String::new()
            };
            self.rec.begin(
                Kind::Cell,
                &format!("{}행 {}열", cell.row + 1, cell.col + 1),
                &span_text,
                Flags::default(),
            );
            self.rec_extend(rect);
            let fill = self.border_fills.get(&cell.border_fill_id).copied();
            if let Some(fill) = fill {
                match &fill.gradation {
                    Some(gradient) => self.gradient_fill(rect, fill.fill_color, gradient),
                    None => {
                        if let Some(color) = fill.fill_color {
                            self.fill(rect, color, 1.0);
                        }
                    }
                }
            }
            let margins = &cell.margins;
            let inner = Rect::new(
                x + pt(margins.left),
                y + pt(margins.top),
                rect.width - pt(margins.left + margins.right),
                rect.height - pt(margins.top + margins.bottom),
            );
            let width = f64::from(inner.width.max(0.0)) * 100.0;
            let computed;
            let cell_paged = match paged.get(&ci) {
                Some(cell_paged) => cell_paged,
                None => {
                    let mut block = self.cell_block(cell, width, restack);
                    let fragments = match fragment(ci) {
                        Some(_) => block.fragments(&cell.paragraphs, None),
                        None => Vec::new(),
                    };
                    computed = Paged { block, fragments };
                    &computed
                }
            };
            let only: Option<Lines> =
                fragment(ci).map(|k| cell_paged.fragments.get(k).cloned().unwrap_or_default());
            let content = pt(self.cell_height(cell, &cell_paged.block, only.as_ref()));
            let dy = match cell.vert_align.as_str() {
                "CENTER" => ((inner.height - content) / 2.0).max(0.0),
                "BOTTOM" => (inner.height - content).max(0.0),
                _ => 0.0,
            };
            let prev_squeeze = self.cell_squeeze;
            self.cell_squeeze = cell.line_wrap == "SQUEEZE";
            self.add(Item::Clip(rect));
            for (pi, (para, resolved)) in cell
                .paragraphs
                .iter()
                .zip(&cell_paged.block.paragraphs)
                .enumerate()
            {
                let lines = match &only {
                    Some(only) => match only.get(&pi) {
                        Some(lines) => Some(lines),
                        None => continue,
                    },
                    None => None,
                };
                self.draw_resolved(
                    para,
                    &resolved.segs,
                    (inner.x, inner.y + dy),
                    inner.width,
                    section,
                    lines,
                );
            }
            self.cell_squeeze = prev_squeeze;
            self.add(Item::Pop);
            if let Some(fill) = fill {
                let joins = border_joins(table, &index, cell, &self.border_fills, false);
                let mut vertical_joins =
                    border_joins(table, &index, cell, &self.border_fills, true);
                for (corner, joined) in vertical_joins.iter_mut().enumerate() {
                    if let Some(left) = left_neighbor(table, &index, cell, corner == 1) {
                        joined[0] &=
                            border_joins(table, &index, left, &self.border_fills, true)[corner][1];
                    }
                }
                let bottom = if repeated > 0 && last + 1 == repeated {
                    Edge::Open
                } else {
                    Edge::Drawn
                };
                let below_header = repeated > 0
                    && first == repeated
                    && header_bottom_drawn(
                        table,
                        &index,
                        &self.border_fills,
                        rows[repeated - 1].0,
                        col..end,
                    );
                let above = match first.checked_sub(1).map(|prev| rows[prev].0) {
                    Some(prev) if prev + 1 == rows[first].0 => [col, end].map(|boundary| {
                        vertical_at(table, &index, &self.border_fills, prev, boundary)
                    }),
                    _ => [None; 2],
                };
                frame_items(
                    fill,
                    rect,
                    grid,
                    (
                        if below_header {
                            Edge::Hidden
                        } else {
                            Edge::Drawn
                        },
                        bottom,
                    ),
                    joins,
                    vertical_joins,
                    above,
                    [0, 1].map(|row| {
                        [0, 1].map(|col| {
                            crossing_double(table, &index, &self.border_fills, cell, row, col)
                        })
                    }),
                    &mut borders,
                );
                if fill.slash != "NONE" {
                    border_items(
                        &fill.diagonal,
                        (rect.x, rect.bottom()),
                        (rect.right(), rect.y),
                        &mut borders,
                    );
                }
                if fill.back_slash != "NONE" {
                    border_items(
                        &fill.diagonal,
                        (rect.x, rect.y),
                        (rect.right(), rect.bottom()),
                        &mut borders,
                    );
                }
            }
            self.rec.end();
        }
        if table.cell_spacing > 0.0
            && let Some(fill) = self.border_fills.get(&table.border_fill_id).copied()
            && let (Some(first), Some(last)) = (rows.first(), rows.last())
        {
            let rect = Rect::new(
                origin.0,
                origin.1,
                col_x[col_x.len() - 1],
                row_y[row_y.len() - 1],
            );
            let last_row = table.rows.max(1) as usize - 1;
            let edge = |drawn: bool| if drawn { Edge::Drawn } else { Edge::Hidden };
            let drawn = (edge(first.0 == 0), edge(last.0 == last_row));
            frame_items(
                fill,
                rect,
                grid,
                drawn,
                [[false; 2]; 2],
                [[false; 2]; 2],
                [None; 2],
                [[None; 2]; 2],
                &mut borders,
            );
        }
        for item in borders {
            self.add(item);
        }
        self.rec.end();
    }

    fn split_pieces(
        &mut self,
        table: &'a Table,
        capacity: f64,
        first_capacity: f64,
        caption_top: f64,
        caption_bottom: f64,
    ) -> Split<'a> {
        let index = self.table_index(table);
        let saved = index.split;
        let (columns, natural) = self.grid(table);
        let stored = stored_row_heights(table);
        let spacing = spacing(table);
        let count = natural.len();
        let mut fragment_heights: Vec<Vec<f64>> = vec![Vec::new(); count];
        let mut content = vec![0.0f64; count];
        let mut cut_reserve = vec![0.0f64; count];
        let mut reflowed: Vec<Vec<(usize, Block<'a>)>> = (0..count).map(|_| Vec::new()).collect();
        for (ci, cell) in table.cells.iter().enumerate() {
            if cell.row_span != 1 {
                continue;
            }
            let Some(row) = index_in(cell.row, count) else {
                continue;
            };
            let margins = cell.margins.top + cell.margins.bottom;
            let line = self
                .border_fills
                .get(&cell.border_fill_id)
                .filter(|fill| fill.bottom.border_type != "NONE")
                .map_or(0.0, |fill| fill.bottom.width * 7200.0 / 25.4);
            cut_reserve[row] = cut_reserve[row].max(cell.margins.bottom - line);
            let mut block = Block::stored(&cell.paragraphs);
            let fragments = block.fragments(&cell.paragraphs, None);
            let list = &mut fragment_heights[row];
            list.resize(list.len().max(fragments.len()), 0.0);
            for (k, fragment) in fragments.iter().enumerate() {
                list[k] = list[k].max(lines_bottom(&block, fragment) + margins);
            }
            let width = content_width(cell, &columns, spacing);
            let measured = self.cell_block(cell, width, !saved);
            content[row] = content[row].max(self.cell_height(cell, &measured, None) + margins);
            if cell.paragraphs.iter().any(|para| para.line_segs.is_empty()) {
                reflowed[row].push((ci, measured));
            }
        }
        let header_rows = index.header_rows.min(count);
        let build = |heights: &[f64]| -> Split<'a> {
            let header: f64 = heights[..header_rows]
                .iter()
                .map(|height| height + spacing)
                .sum();
            let repeats = |row: usize, need: f64| {
                row >= header_rows
                    && spacing + header + need + spacing <= capacity - spacing + FIT_TOLERANCE
            };
            let mut pieces = vec![Piece {
                repeated: 0,
                rows: Vec::new(),
            }];
            let mut cells = HashMap::new();
            let mut stretched = false;
            let mut used = spacing;
            let mut cap = if saved && table.height > 0.0 {
                table.height
            } else {
                first_capacity
            } - spacing;
            let mut body_rows = 0;
            let new_piece = |pieces: &mut Vec<Piece>,
                             used: &mut f64,
                             cap: &mut f64,
                             body_rows: &mut usize,
                             row: usize,
                             need: f64| {
                let repeated = if repeats(row, need) { header_rows } else { 0 };
                *used = spacing;
                *cap = capacity - spacing;
                if pieces.len() == 1 && pieces[0].rows.is_empty() {
                    *cap -= caption_top;
                }
                *body_rows = 0;
                let rows = (0..repeated).map(|row| (row, heights[row])).collect();
                if repeated > 0 {
                    *used += header;
                }
                pieces.push(Piece { repeated, rows });
            };
            for row in 0..count {
                let tail = if row + 1 == count {
                    caption_bottom
                } else {
                    0.0
                };
                let row_stored = if stored[row] > 0.0 {
                    stored[row]
                } else {
                    heights[row]
                };
                let mut fragments = fragment_heights[row].clone();
                let head = if row == 0 { caption_top } else { 0.0 };
                if !reflowed[row].is_empty()
                    && spacing + heights[row] + spacing + head + tail
                        > capacity - spacing + FIT_TOLERANCE
                {
                    let need = reflowed[row]
                        .iter()
                        .filter_map(|(ci, block)| {
                            let margins = &table.cells[*ci].margins;
                            let seg = block.paragraphs.iter().find_map(|para| para.segs.first())?;
                            Some(seg.vertpos + seg.vertsize + margins.top + margins.bottom)
                        })
                        .fold(0.0, f64::max);
                    if cap - used - spacing < need
                        && (body_rows > 0 || (pieces.len() == 1 && cap < capacity - spacing))
                    {
                        new_piece(&mut pieces, &mut used, &mut cap, &mut body_rows, row, need);
                    }
                    let first = cap - used - spacing;
                    let rest =
                        capacity - 3.0 * spacing - if repeats(row, need) { header } else { 0.0 };
                    for (ci, block) in &reflowed[row] {
                        let cell = &table.cells[*ci];
                        let margins = cell.margins.top + cell.margins.bottom;
                        let mut block = block.clone();
                        let lines = block.fragments(
                            &cell.paragraphs,
                            Some(FragmentLimits {
                                first: first - margins,
                                rest: rest - margins,
                                after_last: tail,
                            }),
                        );
                        fragments.resize(fragments.len().max(lines.len()), 0.0);
                        for (k, fragment) in lines.iter().enumerate() {
                            fragments[k] =
                                fragments[k].max(lines_bottom(&block, fragment) + margins);
                        }
                        cells.insert(
                            *ci,
                            Paged {
                                block,
                                fragments: lines,
                            },
                        );
                    }
                }
                if fragments.len() > 1 {
                    let mut done = 0.0;
                    for (k, height) in fragments.iter().copied().enumerate() {
                        if let Some(&next) = fragments.get(k + 1) {
                            let part = (cap - used - spacing).max(height);
                            if let Some(piece) = pieces.last_mut() {
                                piece.rows.push((row, part));
                            }
                            done += part;
                            new_piece(&mut pieces, &mut used, &mut cap, &mut body_rows, row, next);
                        } else {
                            let part = height.max(row_stored - done);
                            if let Some(piece) = pieces.last_mut() {
                                piece.rows.push((row, part));
                            }
                            used += part + spacing;
                            body_rows += 1;
                        }
                    }
                } else if used + heights[row] + spacing + tail <= cap + FIT_TOLERANCE {
                    if let Some(piece) = pieces.last_mut() {
                        piece.rows.push((row, heights[row]));
                    }
                    used += heights[row] + spacing;
                    body_rows += 1;
                } else if saved
                    && (body_rows > 0 || pieces.len() == 1)
                    && content[row] < heights[row]
                    && used + content[row] + spacing + tail <= cap + FIT_TOLERANCE
                {
                    let reserve = if pieces.len() > 1 {
                        cut_reserve[row]
                    } else {
                        0.0
                    };
                    let part = (cap - used - spacing - reserve - tail).max(0.0);
                    if let Some(piece) = pieces.last_mut() {
                        piece.rows.push((row, part));
                    }
                    stretched = true;
                    if row + 1 < count {
                        new_piece(
                            &mut pieces,
                            &mut used,
                            &mut cap,
                            &mut body_rows,
                            row + 1,
                            heights[row + 1],
                        );
                    }
                } else {
                    if body_rows > 0 || (!saved && pieces.len() == 1 && cap < capacity - spacing) {
                        if index.spans_across(table, row)
                            && let Some((_, height)) =
                                pieces.last_mut().and_then(|piece| piece.rows.last_mut())
                        {
                            *height += (cap - used).max(0.0);
                        }
                        new_piece(
                            &mut pieces,
                            &mut used,
                            &mut cap,
                            &mut body_rows,
                            row,
                            heights[row] + tail,
                        );
                    }
                    if let Some(piece) = pieces.last_mut() {
                        piece.rows.push((row, heights[row]));
                    }
                    used += heights[row] + spacing;
                    body_rows += 1;
                }
            }
            let mut leading = true;
            pieces.retain(|piece| std::mem::take(&mut leading) || !piece.rows.is_empty());
            Split {
                pieces,
                cells,
                stretched,
            }
        };
        let mut heights = natural.clone();
        let mut split = build(&heights);
        for _ in 0..SETTLE_PASSES {
            let mut drawn = vec![0.0f64; count];
            for piece in &split.pieces {
                for (row, height) in &piece.rows {
                    drawn[*row] += *height;
                }
            }
            let extra = self.merged_extra(table, &columns, &natural, Some(&drawn));
            let mut changed = false;
            for (row, extra) in extra.iter().enumerate() {
                let height = natural[row] + extra;
                if (height - heights[row]).abs() > 0.5 {
                    changed = true;
                }
                heights[row] = height;
            }
            if !changed {
                break;
            }
            split = build(&heights);
        }
        split
    }

    pub(crate) fn place_split_table(
        &mut self,
        item: &'a RunItem,
        rect: Rect,
        origin: (f32, f32),
        section: &'a Section,
        reflow: bool,
    ) -> Option<f64> {
        let RunItem::Table(table) = item else {
            return None;
        };
        if table.page_break_mode == "NONE" || table.rows <= 0 {
            return None;
        }
        let [_, caption_top, _, caption_bottom] = self.caption_space(item, rect.width);
        let first_y = if table.pos.treat_as_char {
            rect.y
        } else {
            rect.y + caption_top
        };
        let tail = f64::from(caption_bottom) * 100.0;
        let body_height = body_height(&section.page);
        let capacity = body_height - table.out_margins.top - table.out_margins.bottom;
        let first_capacity = ((f64::from(origin.1 + pt(body_height) - first_y) * 100.0)
            - table.out_margins.bottom)
            .clamp(0.0, capacity.max(0.0));
        let index = self.table_index(table);
        if !index.split {
            let paras = || table.cells.iter().flat_map(|cell| &cell.paragraphs);
            let reflowed = if table.pos.treat_as_char {
                reflow && paras().all(|para| para.line_segs.is_empty())
            } else {
                paras().any(|para| para.line_segs.is_empty())
            };
            if !reflowed {
                return None;
            }
            let (_, rows) = self.grid(table);
            if rows.iter().sum::<f64>() + f64::from(table.rows + 1) * spacing(table) + tail
                <= first_capacity + FIT_TOLERANCE
            {
                return None;
            }
        }
        let Split {
            pieces,
            cells,
            stretched,
        } = self.split_pieces(
            table,
            capacity,
            first_capacity,
            f64::from(caption_top) * 100.0,
            tail,
        );
        if pieces.len() < 2 && !stretched {
            return None;
        }
        let (columns, _) = self.grid(table);
        let mut seen = vec![0usize; table.cells.len()];
        let (mut x, mut y) = (rect.x, first_y);
        let first = pieces.iter().position(|piece| !piece.rows.is_empty())?;
        let caption_first = table
            .caption
            .as_ref()
            .is_some_and(|caption| matches!(caption.side.as_str(), "TOP" | "LEFT" | "RIGHT"));
        let mut bottom = 0.0;
        for (i, piece) in pieces.iter().enumerate() {
            if i > 0 {
                let old_column = self.column;
                self.next_column(section, true);
                x += (self.column as f32 - old_column as f32) * self.column_step;
                y = origin.1 + pt(table.out_margins.top);
                if i == first {
                    y += caption_top;
                }
            }
            if piece.rows.is_empty() {
                continue;
            }
            let height = piece.rows.iter().map(|(_, height)| height).sum::<f64>()
                + (piece.rows.len() + 1) as f64 * spacing(table);
            let fragment = Rect::new(x, y, rect.width, pt(height));
            if i == first && caption_first {
                self.draw_caption(item, fragment, section);
            }
            let mut fragments: HashMap<usize, Option<usize>> = HashMap::new();
            for ci in index.cells_in(table, &piece.rows) {
                if usize::try_from(table.cells[ci].row).is_ok_and(|row| row < piece.repeated) {
                    fragments.insert(ci, None);
                    continue;
                }
                fragments.insert(ci, Some(seen[ci]));
                seen[ci] += 1;
            }
            let lookup = |ci: usize| fragments.get(&ci).copied().flatten();
            self.draw_table_piece(
                table,
                &columns,
                &piece.rows,
                &lookup,
                &cells,
                (x, y),
                section,
            );
            if i + 1 == pieces.len() && !caption_first {
                self.draw_caption(item, fragment, section);
            }
            let top = if i == first { caption_top } else { 0.0 };
            let below = if i + 1 == pieces.len() {
                caption_bottom
            } else {
                0.0
            };
            self.extend_columns(y - top, fragment.bottom() + below);
            bottom = f64::from(y - origin.1 + below) * 100.0 + height + table.out_margins.bottom;
        }
        Some(bottom)
    }
}

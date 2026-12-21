use super::object::{Edge, LineGrid, border_items, frame_items};
use super::record::Flags;
use super::{Renderer, page_scale, pt};
use crate::components::Kind;
use crate::scene::{Item, Rect};
use hwp_model::{Cell, Paragraph, Section, Table};
use std::collections::{BTreeSet, HashMap, HashSet};

type Lines = HashMap<usize, BTreeSet<usize>>;

fn cell_fragments(cell: &Cell) -> Vec<Vec<(usize, usize)>> {
    let mut out = vec![Vec::new()];
    let mut last = -1.0;
    let mut started = false;
    for (pi, para) in cell.paragraphs.iter().enumerate() {
        for (li, seg) in para.line_segs.iter().enumerate() {
            if started && seg.vertpos <= last + 0.5 {
                out.push(Vec::new());
            }
            started = true;
            last = seg.vertpos;
            if let Some(fragment) = out.last_mut() {
                fragment.push((pi, li));
            }
        }
    }
    out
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

fn content_width(cell: &Cell, columns: &[f64], spacing: f64) -> f64 {
    let margins = cell.margins.left + cell.margins.right;
    match index(cell.col, columns.len()) {
        Some(col) => {
            let end = columns.len().min(col + cell.col_span.max(1) as usize);
            (columns[col..end].iter().sum::<f64>() + (end - col).saturating_sub(1) as f64 * spacing
                - margins)
                .max(0.0)
        }
        None => (cell.width - margins).max(0.0),
    }
}

const FIT_TOLERANCE: f64 = 100.0;
const SETTLE_PASSES: usize = 3;

fn spacing(table: &Table) -> f64 {
    table.cell_spacing.max(0.0)
}

fn row_count(table: &Table) -> usize {
    table.rows.max(1) as usize
}

fn index(value: i32, len: usize) -> Option<usize> {
    usize::try_from(value).ok().filter(|value| *value < len)
}

fn vertical_at<'f>(
    table: &Table,
    fills: &HashMap<i32, &'f hwp_model::BorderFill>,
    row: usize,
    boundary: usize,
) -> Option<&'f hwp_model::Border> {
    table
        .cells
        .iter()
        .filter(|cell| {
            let start = cell.row.max(0) as usize;
            (start..start + cell.row_span.max(1) as usize).contains(&row)
        })
        .filter_map(|cell| {
            let fill = fills.get(&cell.border_fill_id)?;
            let start = cell.col.max(0) as usize;
            let border = if start + cell.col_span.max(1) as usize == boundary {
                &fill.right
            } else if start == boundary {
                &fill.left
            } else {
                return None;
            };
            (border.border_type != "NONE").then_some(border)
        })
        .max_by(|a, b| a.width.total_cmp(&b.width))
}

fn crossing_double<'f>(
    table: &Table,
    fills: &HashMap<i32, &'f hwp_model::BorderFill>,
    cell: &Cell,
    row: usize,
    col: usize,
) -> Option<&'f hwp_model::Border> {
    let line = if row == 0 {
        cell.row
    } else {
        cell.row + cell.row_span.max(1)
    };
    let boundary = if col == 0 {
        cell.col
    } else {
        cell.col + cell.col_span.max(1)
    };
    let edges = |beyond: bool| {
        table.cells.iter().filter_map(move |other| {
            let (start, end) = (other.col, other.col + other.col_span.max(1));
            let side = if beyond == (col == 1) {
                start == boundary
            } else {
                end == boundary
            };
            if !side {
                return None;
            }
            let fill = fills.get(&other.border_fill_id)?;
            let border = if other.row + other.row_span.max(1) == line {
                &fill.bottom
            } else if other.row == line {
                &fill.top
            } else {
                return None;
            };
            (border.border_type != "NONE").then_some(border)
        })
    };
    let cross = edges(true).max_by(|a, b| a.width.total_cmp(&b.width))?;
    let own = edges(false).map(|border| border.width).fold(0.0, f64::max);
    (cross.border_type.starts_with("DOUBLE") && cross.width > own).then_some(cross)
}

fn left_neighbor<'t>(table: &'t Table, cell: &Cell, bottom: bool) -> Option<&'t Cell> {
    let edge = |c: &Cell| {
        if bottom {
            c.row + c.row_span.max(1)
        } else {
            c.row
        }
    };
    table
        .cells
        .iter()
        .find(|other| other.col + other.col_span.max(1) == cell.col && edge(other) == edge(cell))
}

fn border_joins(
    table: &Table,
    cell: &Cell,
    fills: &HashMap<i32, &hwp_model::BorderFill>,
    vertical: bool,
) -> [[bool; 2]; 2] {
    let spans = |cell: &Cell| {
        let rows = (cell.row, cell.row_span.max(1));
        let cols = (cell.col, cell.col_span.max(1));
        if vertical { (rows, cols) } else { (cols, rows) }
    };
    let continues = |low: bool, forward: bool| {
        let ((along, along_span), (across, across_span)) = spans(cell);
        let next = if forward {
            along + along_span
        } else {
            along - 1
        };
        let line = if low {
            across
        } else {
            across + across_span - 1
        };
        let side = |fill: &hwp_model::BorderFill| {
            let border = match (vertical, low) {
                (false, true) => &fill.top,
                (false, false) => &fill.bottom,
                (true, true) => &fill.left,
                (true, false) => &fill.right,
            };
            (border.border_type.clone(), border.width)
        };
        let Some(own) = fills.get(&cell.border_fill_id).map(|fill| side(fill)) else {
            return false;
        };
        table.cells.iter().any(|other| {
            let ((o_along, o_along_span), (o_across, o_across_span)) = spans(other);
            let edge = if low {
                o_across == line
            } else {
                o_across + o_across_span - 1 == line
            };
            (o_along..o_along + o_along_span).contains(&next)
                && (o_across..o_across + o_across_span).contains(&line)
                && edge
                && fills
                    .get(&other.border_fill_id)
                    .is_some_and(|fill| side(fill) == own)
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

fn spans_across(table: &Table, row: usize) -> bool {
    let row = i64::try_from(row).unwrap_or(i64::MAX);
    table.cells.iter().any(|cell| {
        let start = i64::from(cell.row);
        cell.row_span > 1 && start < row && row < start + i64::from(cell.row_span)
    })
}

fn stored_row_heights(table: &Table) -> Vec<f64> {
    let mut heights = vec![0.0f64; row_count(table)];
    for cell in &table.cells {
        if cell.row_span == 1
            && let Some(row) = index(cell.row, heights.len())
        {
            heights[row] = heights[row].max(cell.height);
        }
    }
    heights
}

fn is_split_table(table: &Table) -> bool {
    if table.page_break_mode == "NONE" || table.rows <= 0 {
        return false;
    }
    if table
        .cells
        .iter()
        .any(|cell| cell_fragments(cell).len() > 1)
    {
        return true;
    }
    table.height + 100.0
        < stored_row_heights(table).iter().sum::<f64>() + f64::from(table.rows + 1) * spacing(table)
}

fn header_bottom_drawn(
    table: &Table,
    fills: &HashMap<i32, &hwp_model::BorderFill>,
    row: usize,
    cols: std::ops::Range<usize>,
) -> bool {
    let mut above = table
        .cells
        .iter()
        .filter(|cell| {
            let start = usize::try_from(cell.col).unwrap_or(usize::MAX);
            let end = start.saturating_add(cell.col_span.max(1) as usize);
            let last = i64::from(cell.row) + i64::from(cell.row_span.max(1)) - 1;
            last == row as i64 && start < cols.end && cols.start < end
        })
        .peekable();
    above.peek().is_some()
        && above.all(|cell| {
            fills
                .get(&cell.border_fill_id)
                .is_some_and(|fill| fill.bottom.border_type != "NONE")
        })
}

fn repeated_header_rows(table: &Table) -> Vec<usize> {
    if !table.repeat_header {
        return Vec::new();
    }
    let mut out = Vec::new();
    for row in 0..table.rows.max(0) {
        let starting: Vec<&Cell> = table.cells.iter().filter(|cell| cell.row == row).collect();
        if starting.is_empty()
            || !starting.iter().all(|cell| cell.row_span == 1)
            || !starting.iter().any(|cell| cell.header)
        {
            break;
        }
        out.push(row as usize);
    }
    out
}

impl<'a> Renderer<'a> {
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
                && let Some(col) = index(cell.col, columns.len())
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
                let col = index(cell.col, columns.len())?;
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
                && let Some(col) = index(cell.col, columns.len())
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
        let split_table = is_split_table(table);
        let contents: Vec<f64> = table
            .cells
            .iter()
            .zip(&widths)
            .map(|(cell, width)| {
                if index(cell.col, columns.len()).is_some() && index(cell.row, rows.len()).is_some()
                {
                    self.saved_cell_content_height(cell, None, Some(*width), !split_table)
                } else {
                    0.0
                }
            })
            .collect();
        for (cell, content) in table.cells.iter().zip(&contents) {
            if cell.row_span == 1
                && let Some(row) = index(cell.row, rows.len())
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
                let row = index(cell.row, rows.len())?;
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
                && let Some(row) = index(cell.row, rows.len())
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
        if is_split_table(table)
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
        let restack = !is_split_table(table);
        let mut extra = vec![0.0f64; rows.len()];
        for cell in &table.cells {
            if cell.row_span <= 1 {
                continue;
            }
            let Some(row) = index(cell.row, rows.len()) else {
                continue;
            };
            let end = rows.len().min(row + cell.row_span as usize);
            let Some(last) = end.checked_sub(1) else {
                continue;
            };
            let width = content_width(cell, columns, spacing);
            let content = self.saved_cell_content_height(cell, None, Some(width), restack)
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

    pub(crate) fn saved_cell_content_height(
        &mut self,
        cell: &'a Cell,
        lines: Option<&Lines>,
        width: Option<f64>,
        restack: bool,
    ) -> f64 {
        let width = width
            .unwrap_or(cell.width - cell.margins.left - cell.margins.right)
            .max(0.0);
        let offsets = if restack {
            stack_offsets(cell)
        } else {
            vec![0.0; cell.paragraphs.len()]
        };
        let mut bottom = 0.0f64;
        let mut next_top = 0.0f64;
        for (pi, para) in cell.paragraphs.iter().enumerate() {
            let pp = self.para_pr(para.para_pr_id);
            let offset = offsets[pi];
            if para.line_segs.is_empty() {
                if lines.is_none_or(|lines| lines.contains_key(&pi)) {
                    let segs = self.flow_segs(para, width, next_top + pp.prev);
                    if let Some(last) = segs.last() {
                        bottom = bottom.max(last.vertpos + last.vertsize);
                        next_top = last.vertpos + last.vertsize + last.spacing + pp.next;
                    }
                }
                continue;
            }
            let selected: Vec<usize> = (0..para.line_segs.len())
                .filter(|li| {
                    lines.is_none_or(|lines| lines.get(&pi).is_some_and(|set| set.contains(li)))
                })
                .collect();
            for li in &selected {
                let seg = &para.line_segs[*li];
                bottom = bottom.max(seg.vertpos + offset + seg.vertsize);
                next_top = seg.vertpos + offset + seg.vertsize + seg.spacing + pp.next;
            }
            bottom = bottom.max(self.floating_bottom(para, &selected, offset));
        }
        bottom
    }

    fn floating_bottom(&mut self, para: &'a Paragraph, selected: &[usize], offset: f64) -> f64 {
        let stream = self.atoms(para);
        let segs = &para.line_segs;
        let mut bottom = 0.0f64;
        for li in selected {
            let top = segs[*li].vertpos + offset;
            let start = (segs[*li].textpos.max(0) as usize).min(stream.len());
            let end = segs
                .get(li + 1)
                .map_or(stream.len(), |next| {
                    (next.textpos.max(0) as usize).min(stream.len())
                })
                .max(start);
            for atom in &stream[start..end] {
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
        let extra = if is_split_table(table) {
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
        self.draw_table_piece(table, &columns, &rows, &|_| None, origin, section);
    }

    fn draw_table_piece(
        &mut self,
        table: &'a Table,
        columns: &[f64],
        rows: &[(usize, f64)],
        fragment: &dyn Fn(usize) -> Option<usize>,
        origin: (f32, f32),
        section: &'a Section,
    ) {
        let page = &section.page;
        let grid = if page_scale(self.doc.track_changes, pt(page.width), section) == 1.0 {
            LineGrid::Body(
                pt(page.margin_left + page.gutter),
                pt(page.margin_top + page.header),
            )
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
        let restack = !is_split_table(table);
        let headers = repeated_header_rows(table);
        let leading = rows
            .iter()
            .zip(&headers)
            .take_while(|((row, _), header)| row == *header)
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
        for (ci, cell) in table.cells.iter().enumerate() {
            let Some(col) = index(cell.col, columns.len()) else {
                continue;
            };
            let span = i64::from(cell.row)..i64::from(cell.row) + i64::from(cell.row_span.max(1));
            let (Some(first), Some(last)) = (
                rows.iter()
                    .position(|(row, _)| span.contains(&(*row as i64))),
                rows.iter()
                    .rposition(|(row, _)| span.contains(&(*row as i64))),
            ) else {
                continue;
            };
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
            let only: Option<Lines> = fragment(ci).map(|k| {
                let mut map = Lines::new();
                if let Some(lines) = cell_fragments(cell).get(k) {
                    for (pi, li) in lines {
                        map.entry(*pi).or_default().insert(*li);
                    }
                }
                if k == 0 {
                    for (pi, para) in cell.paragraphs.iter().enumerate() {
                        if para.line_segs.is_empty() {
                            map.insert(pi, BTreeSet::new());
                        }
                    }
                }
                map
            });
            let content = pt(self.saved_cell_content_height(
                cell,
                only.as_ref(),
                Some(f64::from(inner.width.max(0.0)) * 100.0),
                restack,
            ));
            let offsets = if restack {
                stack_offsets(cell)
            } else {
                vec![0.0; cell.paragraphs.len()]
            };
            let dy = match cell.vert_align.as_str() {
                "CENTER" => ((inner.height - content) / 2.0).max(0.0),
                "BOTTOM" => (inner.height - content).max(0.0),
                _ => 0.0,
            };
            let mut last_vert = -1.0;
            self.add(Item::Clip(rect));
            for (pi, para) in cell.paragraphs.iter().enumerate() {
                let lines = match &only {
                    Some(only) => match only.get(&pi) {
                        Some(lines) => (!para.line_segs.is_empty()).then_some(lines),
                        None => continue,
                    },
                    None => None,
                };
                self.layout_paragraph(
                    para,
                    (inner.x, inner.y + dy + pt(offsets[pi])),
                    inner.width,
                    section,
                    false,
                    &mut last_vert,
                    lines,
                );
            }
            self.add(Item::Pop);
            if let Some(fill) = fill {
                let joins = border_joins(table, cell, &self.border_fills, false);
                let mut vertical_joins = border_joins(table, cell, &self.border_fills, true);
                for (corner, joined) in vertical_joins.iter_mut().enumerate() {
                    if let Some(left) = left_neighbor(table, cell, corner == 1) {
                        joined[0] &= border_joins(table, left, &self.border_fills, true)[corner][1];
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
                        &self.border_fills,
                        rows[repeated - 1].0,
                        col..end,
                    );
                let above = match first.checked_sub(1).map(|prev| rows[prev].0) {
                    Some(prev) if prev + 1 == rows[first].0 => [col, end]
                        .map(|boundary| vertical_at(table, &self.border_fills, prev, boundary)),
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
                        [0, 1].map(|col| crossing_double(table, &self.border_fills, cell, row, col))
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
    ) -> (Vec<Vec<(usize, f64)>>, bool) {
        let saved = is_split_table(table);
        let (columns, natural) = self.grid(table);
        let stored = stored_row_heights(table);
        let spacing = spacing(table);
        let count = natural.len();
        let mut fragment_count = vec![1usize; count];
        let mut fragment_heights: Vec<Vec<f64>> = vec![Vec::new(); count];
        for cell in &table.cells {
            if cell.row_span != 1 {
                continue;
            }
            let Some(row) = index(cell.row, count) else {
                continue;
            };
            let fragments = cell_fragments(cell);
            fragment_count[row] = fragment_count[row].max(fragments.len());
            for (k, fragment) in fragments.iter().enumerate() {
                let height = fragment
                    .iter()
                    .map(|(pi, li)| {
                        let seg = &cell.paragraphs[*pi].line_segs[*li];
                        seg.vertpos + seg.vertsize
                    })
                    .fold(0.0, f64::max)
                    + cell.margins.top
                    + cell.margins.bottom;
                let list = &mut fragment_heights[row];
                if list.len() <= k {
                    list.resize(k + 1, 0.0);
                }
                list[k] = list[k].max(height);
            }
        }
        let mut content = vec![0.0f64; count];
        for cell in &table.cells {
            if cell.row_span != 1 {
                continue;
            }
            let Some(row) = index(cell.row, count) else {
                continue;
            };
            if fragment_count[row] > 1 {
                continue;
            }
            let width = content_width(cell, &columns, spacing);
            let height = self.saved_cell_content_height(cell, None, Some(width), !saved)
                + cell.margins.top
                + cell.margins.bottom;
            content[row] = content[row].max(height);
        }
        let mut cut_reserve = vec![0.0f64; count];
        for cell in &table.cells {
            if cell.row_span != 1 {
                continue;
            }
            let Some(row) = index(cell.row, count) else {
                continue;
            };
            let line = self
                .border_fills
                .get(&cell.border_fill_id)
                .filter(|fill| fill.bottom.border_type != "NONE")
                .map_or(0.0, |fill| fill.bottom.width * 7200.0 / 25.4);
            cut_reserve[row] = cut_reserve[row].max(cell.margins.bottom - line);
        }
        let header_rows = repeated_header_rows(table);
        let mut stretched = false;
        let mut build = |heights: &[f64]| -> Vec<Vec<(usize, f64)>> {
            let mut pieces: Vec<Vec<(usize, f64)>> = vec![Vec::new()];
            let mut used = spacing;
            let mut cap = if saved && table.height > 0.0 {
                table.height
            } else {
                first_capacity
            } - spacing;
            let mut body_rows = 0;
            let new_piece = |pieces: &mut Vec<Vec<(usize, f64)>>,
                             used: &mut f64,
                             cap: &mut f64,
                             body_rows: &mut usize| {
                let mut piece = Vec::new();
                *used = spacing;
                *cap = capacity - spacing;
                *body_rows = 0;
                for row in &header_rows {
                    piece.push((*row, heights[*row]));
                    *used += heights[*row] + spacing;
                }
                pieces.push(piece);
            };
            for row in 0..count {
                let row_stored = if stored[row] > 0.0 {
                    stored[row]
                } else {
                    heights[row]
                };
                if fragment_count[row] > 1 {
                    let mut done = 0.0;
                    for k in 0..fragment_count[row] {
                        let height = fragment_heights[row].get(k).copied().unwrap_or(0.0);
                        if k + 1 < fragment_count[row] {
                            let part = (cap - used - spacing).max(height);
                            if let Some(piece) = pieces.last_mut() {
                                piece.push((row, part));
                            }
                            done += part;
                            new_piece(&mut pieces, &mut used, &mut cap, &mut body_rows);
                        } else {
                            let part = height.max(row_stored - done);
                            if let Some(piece) = pieces.last_mut() {
                                piece.push((row, part));
                            }
                            used += part + spacing;
                            body_rows += 1;
                        }
                    }
                } else if used + heights[row] + spacing <= cap + FIT_TOLERANCE {
                    if let Some(piece) = pieces.last_mut() {
                        piece.push((row, heights[row]));
                    }
                    used += heights[row] + spacing;
                    body_rows += 1;
                } else if saved
                    && (body_rows > 0 || pieces.len() == 1)
                    && content[row] < heights[row]
                    && used + content[row] + spacing <= cap + FIT_TOLERANCE
                {
                    let reserve = if pieces.len() > 1 {
                        cut_reserve[row]
                    } else {
                        0.0
                    };
                    let part = (cap - used - spacing - reserve).max(0.0);
                    if let Some(piece) = pieces.last_mut() {
                        piece.push((row, part));
                    }
                    stretched = true;
                    if row + 1 < count {
                        new_piece(&mut pieces, &mut used, &mut cap, &mut body_rows);
                    }
                } else {
                    if body_rows > 0 || (!saved && pieces.len() == 1 && cap < capacity - spacing) {
                        if spans_across(table, row)
                            && let Some((_, height)) =
                                pieces.last_mut().and_then(|piece| piece.last_mut())
                        {
                            *height += (cap - used).max(0.0);
                        }
                        new_piece(&mut pieces, &mut used, &mut cap, &mut body_rows);
                    }
                    if let Some(piece) = pieces.last_mut() {
                        piece.push((row, heights[row]));
                    }
                    used += heights[row] + spacing;
                    body_rows += 1;
                }
            }
            pieces.retain(|piece| !piece.is_empty());
            pieces
        };
        let mut heights = natural.clone();
        let mut pieces = build(&heights);
        for _ in 0..SETTLE_PASSES {
            let mut drawn = vec![0.0f64; count];
            for piece in &pieces {
                for (row, height) in piece {
                    drawn[*row] += *height;
                }
            }
            let extra = self.merged_extra(table, &columns, &natural, Some(&drawn));
            let mut changed = false;
            for (index, extra) in extra.iter().enumerate() {
                let height = natural[index] + extra;
                if (height - heights[index]).abs() > 0.5 {
                    changed = true;
                }
                heights[index] = height;
            }
            if !changed {
                break;
            }
            pieces = build(&heights);
        }
        (pieces, stretched)
    }

    pub(crate) fn place_split_table(
        &mut self,
        table: &'a Table,
        rect: Rect,
        origin: (f32, f32),
        section: &'a Section,
        reflow: bool,
    ) -> Option<f64> {
        if table.page_break_mode == "NONE" || table.rows <= 0 {
            return None;
        }
        let page = &section.page;
        let body_height =
            page.height - page.margin_top - page.header - page.margin_bottom - page.footer;
        let capacity = body_height - table.out_margins.top - table.out_margins.bottom;
        let first_capacity = ((f64::from(origin.1 + pt(body_height) - rect.y) * 100.0)
            - table.out_margins.bottom)
            .clamp(0.0, capacity.max(0.0));
        if !is_split_table(table) {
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
            if rows.iter().sum::<f64>() + f64::from(table.rows + 1) * spacing(table)
                <= first_capacity + FIT_TOLERANCE
            {
                return None;
            }
        }
        let (pieces, stretched) = self.split_pieces(table, capacity, first_capacity);
        if pieces.len() < 2 && !stretched {
            return None;
        }
        let (columns, _) = self.grid(table);
        let header_rows: HashSet<usize> = repeated_header_rows(table).into_iter().collect();
        let mut seen = vec![0usize; table.cells.len()];
        let (mut x, mut y) = (rect.x, rect.y);
        let mut bottom = 0.0;
        for (i, piece) in pieces.iter().enumerate() {
            if i > 0 {
                let old_column = self.column;
                if self.column + 1 < self.column_count {
                    self.column += 1;
                } else {
                    let index = self.page.map_or(0, |page| self.pages[page].section);
                    self.new_page(section, index);
                    self.column = 0;
                }
                self.object_bottom = 0.0;
                self.object_top = 0.0;
                self.stack_shift = 0.0;
                self.stacked_bottom = None;
                x += (self.column as f32 - old_column as f32) * self.column_step;
                y = origin.1 + pt(table.out_margins.top);
            }
            let repeated: HashSet<usize> = if i > 0 {
                piece
                    .iter()
                    .take_while(|(row, _)| header_rows.contains(row))
                    .map(|(row, _)| *row)
                    .collect()
            } else {
                HashSet::new()
            };
            let mut fragments: HashMap<usize, Option<usize>> = HashMap::new();
            for (ci, cell) in table.cells.iter().enumerate() {
                let span =
                    i64::from(cell.row)..i64::from(cell.row) + i64::from(cell.row_span.max(1));
                if !piece.iter().any(|(row, _)| span.contains(&(*row as i64))) {
                    continue;
                }
                if usize::try_from(cell.row).is_ok_and(|row| repeated.contains(&row)) {
                    fragments.insert(ci, None);
                    continue;
                }
                fragments.insert(ci, Some(seen[ci]));
                seen[ci] += 1;
            }
            let lookup = |ci: usize| fragments.get(&ci).copied().flatten();
            self.draw_table_piece(table, &columns, piece, &lookup, (x, y), section);
            let height = piece.iter().map(|(_, height)| height).sum::<f64>()
                + (piece.len() + 1) as f64 * spacing(table);
            self.extend_columns(y, y + pt(height));
            bottom = table.out_margins.top + height + table.out_margins.bottom;
        }
        Some(bottom)
    }
}

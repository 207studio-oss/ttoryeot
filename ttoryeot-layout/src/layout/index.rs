use hwp_model::{Cell, Table};

pub(crate) const FIT_TOLERANCE: f64 = 100.0;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Boundary {
    Row,
    Column,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Side {
    Start,
    End,
}

type Key = (Boundary, i64, Side);

struct Span {
    key: Key,
    start: i64,
    end: i64,
    cell: usize,
}

pub(crate) struct TableIndex {
    edges: Vec<Span>,
    starting: Vec<(i32, usize)>,
    spanning: Vec<usize>,
    pub header_rows: usize,
    pub split: bool,
}

pub(crate) fn row_span(cell: &Cell) -> std::ops::Range<i64> {
    i64::from(cell.row)..i64::from(cell.row) + i64::from(cell.row_span.max(1))
}

pub(crate) fn col_span(cell: &Cell) -> std::ops::Range<i64> {
    i64::from(cell.col)..i64::from(cell.col) + i64::from(cell.col_span.max(1))
}

impl TableIndex {
    pub fn new(table: &Table) -> Self {
        let mut edges: Vec<Span> = Vec::with_capacity(table.cells.len() * 4);
        for (cell, value) in table.cells.iter().enumerate() {
            let (rows, cols) = (row_span(value), col_span(value));
            for (boundary, at, side, along) in [
                (Boundary::Column, cols.start, Side::Start, &rows),
                (Boundary::Column, cols.end, Side::End, &rows),
                (Boundary::Row, rows.start, Side::Start, &cols),
                (Boundary::Row, rows.end, Side::End, &cols),
            ] {
                edges.push(Span {
                    key: (boundary, at, side),
                    start: along.start,
                    end: along.end,
                    cell,
                });
            }
        }
        edges.sort_by_key(|span| (span.key, span.start));
        let mut held: Option<(Key, i64)> = None;
        edges.retain(|span| {
            let free = held.is_none_or(|(key, covered)| key != span.key || span.start >= covered);
            if free {
                held = Some((span.key, span.end));
            }
            free
        });
        let mut starting: Vec<(i32, usize)> = table
            .cells
            .iter()
            .enumerate()
            .map(|(index, cell)| (cell.row, index))
            .collect();
        starting.sort_unstable();
        let spanning = (0..table.cells.len())
            .filter(|cell| table.cells[*cell].row_span > 1)
            .collect();
        let mut index = Self {
            edges,
            starting,
            spanning,
            header_rows: 0,
            split: is_split(table),
        };
        if table.repeat_header {
            index.header_rows = (0..table.rows.max(0))
                .take_while(|row| {
                    let cells = || index.starting_at(*row).map(|cell| &table.cells[cell]);
                    cells().all(|cell| cell.row_span == 1) && cells().any(|cell| cell.header)
                })
                .count();
        }
        index
    }

    fn starting_at(&self, row: i32) -> impl Iterator<Item = usize> + '_ {
        let from = self.starting.partition_point(|(at, _)| *at < row);
        self.starting[from..]
            .iter()
            .take_while(move |(at, _)| *at == row)
            .map(|(_, cell)| *cell)
    }

    fn spans(&self, key: Key) -> &[Span] {
        let from = self.edges.partition_point(|span| span.key < key);
        let rest = &self.edges[from..];
        &rest[..rest.partition_point(|span| span.key == key)]
    }

    pub fn at(&self, boundary: Boundary, at: i64, side: Side, position: i64) -> Option<usize> {
        let spans = self.spans((boundary, at, side));
        let span = spans[..spans.partition_point(|span| span.start <= position)].last()?;
        (position < span.end).then_some(span.cell)
    }

    pub fn overlapping(
        &self,
        boundary: Boundary,
        at: i64,
        side: Side,
        along: std::ops::Range<i64>,
    ) -> impl Iterator<Item = usize> + '_ {
        let spans = self.spans((boundary, at, side));
        let from = spans.partition_point(|span| span.end <= along.start);
        spans[from..]
            .iter()
            .take_while(move |span| span.start < along.end)
            .map(|span| span.cell)
    }

    pub fn cells_in(&self, table: &Table, rows: &[(usize, f64)]) -> Vec<usize> {
        let mut out: Vec<usize> = rows
            .iter()
            .filter_map(|(row, _)| i32::try_from(*row).ok())
            .flat_map(|row| self.starting_at(row))
            .collect();
        out.extend(self.spanning.iter().copied().filter(|cell| {
            let span = row_span(&table.cells[*cell]);
            let first = rows.partition_point(|(row, _)| (*row as i64) < span.start);
            rows.get(first)
                .is_some_and(|(row, _)| (*row as i64) < span.end)
        }));
        out.sort_unstable();
        out.dedup();
        out
    }

    pub fn spans_across(&self, table: &Table, row: usize) -> bool {
        let row = i64::try_from(row).unwrap_or(i64::MAX);
        self.spanning.iter().any(|cell| {
            let span = row_span(&table.cells[*cell]);
            span.start < row && row < span.end
        })
    }
}

pub(crate) fn stored_row_heights(table: &Table) -> Vec<f64> {
    let mut heights = vec![0.0f64; table.rows.max(1) as usize];
    for cell in &table.cells {
        if cell.row_span == 1
            && let Ok(row) = usize::try_from(cell.row)
            && let Some(height) = heights.get_mut(row)
        {
            *height = height.max(cell.height);
        }
    }
    heights
}

pub(crate) fn has_stored_split(table: &Table) -> bool {
    table.cells.iter().any(|cell| {
        let mut last: Option<f64> = None;
        cell.paragraphs
            .iter()
            .flat_map(|para| &para.line_segs)
            .any(|seg| {
                let restarts = last.is_some_and(|last| seg.vertpos <= last + 0.5);
                last = Some(seg.vertpos);
                restarts
            })
    })
}

fn is_split(table: &Table) -> bool {
    if table.page_break_mode == "NONE" || table.rows <= 0 {
        return false;
    }
    if has_stored_split(table) {
        return true;
    }
    let spacing = table.cell_spacing.max(0.0);
    table.height + FIT_TOLERANCE
        < stored_row_heights(table).iter().sum::<f64>() + f64::from(table.rows + 1) * spacing
}

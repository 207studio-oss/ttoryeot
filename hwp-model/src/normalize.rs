use crate::Table;

pub const SHAPE_LINE_TYPES: [&str; 12] = [
    "NONE",
    "SOLID",
    "DASH",
    "DOT",
    "DASH_DOT",
    "DASH_DOT_DOT",
    "LONG_DASH",
    "CIRCLE",
    "DOUBLE_SLIM",
    "SLIM_THICK",
    "THICK_SLIM",
    "SLIM_THICK_SLIM",
];
pub const CHAR_HWPUNIT: f64 = 500.0;

pub fn normalize_grid(table: &mut Table) {
    table
        .cells
        .retain(|cell| cell.col >= 0 && cell.row >= 0 && cell.col <= 4095 && cell.row <= 65535);
    for cell in &mut table.cells {
        cell.col_span = cell.col_span.clamp(1, 4096);
        cell.row_span = cell.row_span.clamp(1, 65536);
    }
    let max_col = table
        .cells
        .iter()
        .map(|cell| cell.col + cell.col_span)
        .max()
        .unwrap_or(0);
    let max_row = table
        .cells
        .iter()
        .map(|cell| cell.row + cell.row_span)
        .max()
        .unwrap_or(0);
    table.cols = table.cols.max(max_col).min(8192);
    table.rows = table.rows.max(max_row).min(131_072);
}

#[cfg(test)]
mod tests {
    use super::normalize_grid;
    use crate::model::{Cell, Table};

    #[test]
    fn normalize_grid_matches_swift_bounds() {
        let mut table = Table {
            rows: 1,
            cols: 1,
            cells: vec![
                Cell {
                    col: 3,
                    row: 4,
                    col_span: 0,
                    row_span: 0,
                    ..Cell::default()
                },
                Cell {
                    col: -1,
                    ..Cell::default()
                },
                Cell {
                    col: 5000,
                    ..Cell::default()
                },
            ],
            ..Table::default()
        };
        normalize_grid(&mut table);
        assert_eq!(table.cells.len(), 1);
        assert_eq!(table.cells[0].col_span, 1);
        assert_eq!(table.cells[0].row_span, 1);
        assert_eq!(table.cols, 4);
        assert_eq!(table.rows, 5);
    }
}

use crate::model::HwpUnit;
use crate::report::{Warning, WarningKind};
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

pub fn paragraph_length(raw: i32) -> f64 {
    let half = f64::from(raw / 2);
    if raw % 2 == 0 {
        half
    } else {
        half * CHAR_HWPUNIT / 100.0
    }
}

pub fn tab_kind(value: Option<&str>) -> String {
    const KINDS: [&str; 4] = ["LEFT", "RIGHT", "CENTER", "DECIMAL"];
    let raw = value.unwrap_or("LEFT");
    if let Ok(index) = raw.parse::<usize>() {
        if (1..=4).contains(&index) {
            return KINDS[index - 1].to_string();
        }
        return "LEFT".to_string();
    }
    if KINDS.contains(&raw) {
        raw.to_string()
    } else {
        "LEFT".to_string()
    }
}

pub fn tab_leader(value: Option<&str>) -> String {
    let raw = value.unwrap_or("NONE");
    if let Ok(index) = raw.parse::<usize>() {
        return SHAPE_LINE_TYPES
            .get(index)
            .copied()
            .unwrap_or("NONE")
            .to_string();
    }
    if SHAPE_LINE_TYPES.contains(&raw) {
        raw.to_string()
    } else {
        "NONE".to_string()
    }
}

pub fn font_kind(value: Option<&str>) -> i32 {
    match value.map(str::to_ascii_uppercase).as_deref() {
        Some("TTF") => 1,
        Some("HFT") => 2,
        _ => 0,
    }
}

pub fn equation_size(value: f64) -> Option<f64> {
    (value > 0.0 && value < 100_000.0).then_some(value)
}

pub fn column_count(raw: i64) -> i32 {
    raw.clamp(1, 255) as i32
}

pub fn gradient_step(raw: i64) -> i32 {
    raw.clamp(0, 255) as i32
}

pub fn millimetres(value: &str) -> Option<f64> {
    let value = value.trim();
    value
        .strip_suffix("mm")
        .unwrap_or(value)
        .trim_end()
        .parse()
        .ok()
        .filter(|number: &f64| number.is_finite() && number.abs() <= 10_000_000.0)
}

pub fn note_line_type(value: Option<&str>) -> i32 {
    value
        .and_then(|value| {
            value.parse().ok().or_else(|| {
                SHAPE_LINE_TYPES
                    .iter()
                    .position(|kind| *kind == value)
                    .map(|index| index as i32)
            })
        })
        .unwrap_or(1)
}

pub fn note_width(value: Option<&str>) -> HwpUnit {
    value.and_then(millimetres).unwrap_or(0.12)
}

#[derive(Debug)]
pub struct GridBudget {
    remaining: usize,
}

impl Default for GridBudget {
    fn default() -> Self {
        Self {
            remaining: 4_194_304,
        }
    }
}

pub fn normalize_grid(
    table: &mut Table,
    budget: &mut GridBudget,
    section: Option<u32>,
    warnings: &mut Vec<Warning>,
) {
    let declared_cells = table.cells.len();
    table
        .cells
        .retain(|cell| cell.col >= 0 && cell.row >= 0 && cell.col <= 4095 && cell.row <= 65535);
    let rejected = declared_cells - table.cells.len();
    if rejected > 0 {
        warnings.push(Warning::new(
            WarningKind::CountMismatch,
            section,
            format!("table cells with out-of-range addresses rejected: {rejected}"),
        ));
    }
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
    let size = table.rows as usize + table.cols as usize;
    match budget.remaining.checked_sub(size) {
        Some(remaining) => budget.remaining = remaining,
        None => {
            warnings.push(Warning::new(
                WarningKind::UnsupportedObject,
                section,
                format!(
                    "table grid {}x{} exceeds the document grid budget",
                    table.rows, table.cols
                ),
            ));
            table.cells.clear();
            table.rows = 0;
            table.cols = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        column_count, equation_size, font_kind, gradient_step, millimetres, normalize_grid,
        note_line_type, note_width, GridBudget,
    };
    use crate::model::{Cell, Table};
    use crate::report::{Warning, WarningKind};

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
        let mut warnings = Vec::new();
        normalize_grid(
            &mut table,
            &mut GridBudget::default(),
            Some(2),
            &mut warnings,
        );
        assert_eq!(
            warnings,
            [Warning::new(
                WarningKind::CountMismatch,
                Some(2),
                "table cells with out-of-range addresses rejected: 2"
            )]
        );
        assert_eq!(table.cells.len(), 1);
        assert_eq!(table.cells[0].col_span, 1);
        assert_eq!(table.cells[0].row_span, 1);
        assert_eq!(table.cols, 4);
        assert_eq!(table.rows, 5);
    }

    #[test]
    fn grid_budget_is_shared_across_tables_and_empties_the_overflowing_one() {
        let mut budget = GridBudget::default();
        let mut warnings = Vec::new();
        let largest = Table {
            rows: i32::MAX,
            cols: i32::MAX,
            cells: vec![Cell::default()],
            ..Table::default()
        };
        let mut grid_total = 0;
        let rejected = loop {
            let mut table = largest.clone();
            normalize_grid(&mut table, &mut budget, Some(0), &mut warnings);
            if table.cells.is_empty() {
                break table;
            }
            grid_total += table.rows + table.cols;
            assert!(grid_total <= 4_194_304);
        };
        assert!(grid_total > 4_000_000);
        assert_eq!((rejected.rows, rejected.cols), (0, 0));
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].kind, WarningKind::UnsupportedObject);
        assert_eq!(warnings[0].section, Some(0));
    }

    #[test]
    fn boundary_helpers_bound_hostile_values() {
        assert_eq!([i64::MIN, 0, 2, i64::MAX].map(column_count), [1, 1, 2, 255]);
        assert_eq!(
            [i64::MIN, 0, 64, i64::MAX].map(gradient_step),
            [0, 0, 64, 255]
        );
        assert_eq!(millimetres(" 0.4 mm "), Some(0.4));
        assert_eq!(millimetres("12"), Some(12.0));
        assert_eq!(millimetres("-10000000mm"), Some(-10_000_000.0));
        for value in [
            "NaN",
            "inf",
            "-infinity mm",
            "1e300mm",
            "10000001",
            "mm",
            "",
        ] {
            assert_eq!(millimetres(value), None, "{value}");
        }
        assert_eq!(note_width(Some("0.7mm")), 0.7);
        assert_eq!(note_width(Some("NaNmm")), 0.12);
        assert_eq!(note_width(None), 0.12);
        assert_eq!(note_line_type(Some("DASH")), 2);
        assert_eq!(note_line_type(Some("3")), 3);
        assert_eq!(note_line_type(Some("unknown")), 1);
        assert_eq!(note_line_type(None), 1);
    }

    #[test]
    fn font_kinds_and_equation_sizes_are_bounded() {
        assert_eq!(
            [Some("ttf"), Some("HFT"), Some("rep"), None].map(font_kind),
            [1, 2, 0, 0]
        );
        assert_eq!(equation_size(1_200.0), Some(1_200.0));
        for size in [0.0, -1.0, 100_000.0, f64::NAN, f64::INFINITY] {
            assert_eq!(equation_size(size), None);
        }
    }
}

use hwp_model::model::ColumnDef;
use hwp_model::normalize::{column_count, millimetres};

use super::dom::Node;
use super::header::color;

pub(super) fn parse_columns(node: &Node) -> ColumnDef {
    let mut columns = ColumnDef {
        count: column_count(node.int("colCount").unwrap_or(1)),
        gap: node.num("sameGap").unwrap_or(1134.0),
        same_width: node.attr("sameSz").is_none() || node.bool("sameSz"),
        direction: node.attr("layout").unwrap_or("LEFT").to_string(),
        ..ColumnDef::default()
    };
    if !columns.same_width {
        columns.widths = node
            .all("colSz")
            .map(|size| size.num("width").unwrap_or(0.0))
            .collect();
        columns.gaps = node
            .all("colSz")
            .take(columns.widths.len().saturating_sub(1))
            .map(|size| size.num("gap").unwrap_or(0.0))
            .collect();
        if columns.gaps.iter().all(|&gap| gap == 0.0) {
            columns.gaps.clear();
        }
    }
    if let Some(line) = node.first("colLine") {
        columns.line_type = line.attr("type").unwrap_or("NONE").to_string();
        columns.line_width = line.attr("width").and_then(millimetres).unwrap_or(0.1);
        columns.line_color = color(line.attr("color")).unwrap_or(0);
    }
    columns.fix_non_finite();
    columns
}

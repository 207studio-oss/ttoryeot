use hwp_model::model::{ColumnDef, HwpUnit};

use super::control::{rgb, BORDER_WIDTHS};
use super::reader::BinReader;
use super::record::Record;
use hwp_model::normalize::SHAPE_LINE_TYPES;

pub(super) fn parse_columns<D: AsRef<[u8]>>(record: &Record<D>) -> Option<ColumnDef> {
    let mut reader = record.reader();
    if reader.u32() != u32::from_be_bytes(*b"cold") {
        return None;
    }
    read_columns(&mut reader)
}

pub(super) fn read_columns(reader: &mut BinReader<'_>) -> Option<ColumnDef> {
    if reader.remaining() < 4 {
        return None;
    }
    let attr = reader.u16();
    let count = (attr >> 2) & 0xFF;
    if count == 0 {
        return None;
    }
    let mut columns = ColumnDef {
        count: i32::from(count),
        gap: HwpUnit::from(reader.u16()),
        same_width: attr & 0x1000 != 0,
        direction: match (attr >> 10) & 3 {
            0 => "LEFT",
            1 => "RIGHT",
            2 => "MIRROR",
            _ => "UNKNOWN",
        }
        .to_string(),
        ..ColumnDef::default()
    };
    if !columns.same_width && count > 1 {
        if reader.remaining() < (2 * usize::from(count) - 1) * 2 {
            return Some(columns);
        }
        columns.widths.push(HwpUnit::from(reader.u16()));
        for _ in 1..count {
            columns.gaps.push(HwpUnit::from(reader.u16()));
            columns.widths.push(HwpUnit::from(reader.u16()));
        }
    }
    if reader.remaining() >= 8 {
        let _ = reader.u16();
        columns.line_type = SHAPE_LINE_TYPES
            .get(usize::from(reader.u8()))
            .unwrap_or(&"NONE")
            .to_string();
        columns.line_width = BORDER_WIDTHS[usize::from(reader.u8()).min(15)];
        columns.line_color = rgb(reader.u32());
    }
    Some(columns)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uneven(count: u16, values: &[u16]) -> ColumnDef {
        let mut data = b"dloc".to_vec();
        data.extend_from_slice(&(count << 2).to_le_bytes());
        data.extend_from_slice(&0u16.to_le_bytes());
        for value in values {
            data.extend_from_slice(&value.to_le_bytes());
        }
        parse_columns(&Record {
            tag: 0,
            level: 0,
            data,
            children: Vec::new(),
        })
        .expect("columns")
    }

    fn assert_divider(columns: &ColumnDef) {
        assert_eq!(columns.line_type, "SOLID");
        assert_eq!(columns.line_width, 0.15);
        assert_eq!(columns.line_color, 0x00FF_0000);
    }

    #[test]
    fn uneven_columns_interleave_widths_and_gaps() {
        let two = uneven(2, &[15291, 1744, 15733, 0, 513, 255, 0]);
        assert_eq!(two.widths, [15291.0, 15733.0]);
        assert_eq!(two.gaps, [1744.0]);
        assert_divider(&two);

        let three = uneven(3, &[10336, 870, 10336, 434, 10792, 0, 513, 255, 0]);
        assert_eq!(three.widths, [10336.0, 10336.0, 10792.0]);
        assert_eq!(three.gaps, [870.0, 434.0]);
        assert_divider(&three);
    }

    #[test]
    fn truncated_uneven_columns_keep_only_the_header() {
        let columns = uneven(3, &[10336, 870, 10336, 434]);
        assert_eq!(columns.count, 3);
        assert!(columns.widths.is_empty());
        assert!(columns.gaps.is_empty());
    }
}

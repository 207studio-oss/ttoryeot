use hwp_model::model::{HwpUnit, Margins, PageBorderFill};
use hwp_model::report::{Warning, WarningKind};

use super::record::Record;
use super::tags::T_PAGE_BORDER_FILL;

pub(super) fn parse_fills<D: AsRef<[u8]>>(
    records: &[Record<D>],
    section: Option<u32>,
    warnings: &mut Vec<Warning>,
) -> Vec<PageBorderFill> {
    records
        .iter()
        .filter(|record| record.tag == T_PAGE_BORDER_FILL)
        .enumerate()
        .filter_map(|(index, record)| {
            if record.data.as_ref().len() < 14 {
                warnings.push(Warning::new(
                    WarningKind::RecordTruncated,
                    section,
                    format!(
                        "PAGE_BORDER_FILL {index} needs 14 bytes, found {}",
                        record.data.as_ref().len()
                    ),
                ));
                return None;
            }
            let mut reader = record.reader();
            let flags = reader.u32();
            let offsets = Margins {
                left: HwpUnit::from(reader.i16()),
                right: HwpUnit::from(reader.i16()),
                top: HwpUnit::from(reader.i16()),
                bottom: HwpUnit::from(reader.i16()),
            };
            Some(PageBorderFill {
                kind: ["BOTH", "EVEN", "ODD"]
                    .get(index)
                    .unwrap_or(&"UNKNOWN")
                    .to_string(),
                border_fill_id: i32::from(reader.u16()),
                text_border: if flags & 1 == 0 { "PAPER" } else { "CONTENT" }.to_string(),
                header_inside: flags & 2 != 0,
                footer_inside: flags & 4 != 0,
                fill_area: match (flags >> 3) & 3 {
                    0 => "PAPER",
                    1 => "PAGE",
                    2 => "BORDER",
                    _ => "UNKNOWN",
                }
                .to_string(),
                offsets,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn border_record(flags: u32) -> Record<Vec<u8>> {
        let mut data = Vec::new();
        data.extend(flags.to_le_bytes());
        for off in [1417i16; 4] {
            data.extend(off.to_le_bytes());
        }
        data.extend(3u16.to_le_bytes());
        Record {
            tag: T_PAGE_BORDER_FILL,
            level: 2,
            data,
            children: Vec::new(),
        }
    }

    #[test]
    fn bit_zero_maps_paper_and_content_text_border() {
        let records = vec![border_record(0), border_record(1)];
        let mut warnings = Vec::new();
        let fills = parse_fills(&records, Some(0), &mut warnings);
        assert!(warnings.is_empty());
        assert_eq!(fills.len(), 2);
        assert_eq!(fills[0].text_border, "PAPER");
        assert_eq!(fills[1].text_border, "CONTENT");
    }
}

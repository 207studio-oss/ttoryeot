use std::borrow::Cow;

use hwp_model::model::{LineSeg, Memo, Paragraph, RangeTag, Run, RunItem};
use hwp_model::report::{Warning, WarningKind};
use hwp_model::HwpUnit;

use super::columns::parse_columns;
use super::control::{
    auto_number_supscript, list_groups, parse_control_record, parse_nested, ParseContext,
};
use super::record::Record;
use super::tags::{
    T_CTRL_HEADER, T_MEMO_LIST, T_PARA_CHAR_SHAPE, T_PARA_LINE_SEG, T_PARA_RANGE_TAG, T_PARA_TEXT,
};
use hwp_model::normalize::SHAPE_LINE_TYPES;

const TAB_KINDS: [&str; 4] = ["LEFT", "RIGHT", "CENTER", "DECIMAL"];

fn flush_text(buffer: &mut String, run: &mut Run) {
    if !buffer.is_empty() {
        run.items.push(RunItem::Text(std::mem::take(buffer)));
    }
}

fn append_control(item: RunItem, supscript: bool, current: &mut Run, runs: &mut Vec<Run>) {
    if supscript && matches!(item, RunItem::Text(_)) {
        let char_pr_id = current.char_pr_id;
        let finished = std::mem::replace(
            current,
            Run {
                char_pr_id,
                ..Run::default()
            },
        );
        if !finished.items.is_empty() {
            runs.push(finished);
        }
        runs.push(Run {
            char_pr_id,
            items: vec![item],
            supscript: true,
        });
    } else {
        current.items.push(item);
    }
}

fn warn_lone_surrogate(unit: u16, context: &mut ParseContext<'_>) {
    let section_index = context.section_index;
    let count = &mut context.state.lone_surrogate_count;
    *count += 1;
    if *count <= 100 {
        context.warnings.push(Warning::new(
            WarningKind::LoneSurrogate,
            section_index,
            format!("unpaired UTF-16 surrogate U+{unit:04X}"),
        ));
    } else if *count == 101 {
        context.warnings.push(Warning::new(
            WarningKind::LoneSurrogate,
            section_index,
            "more than 100 unpaired UTF-16 surrogates; further warnings suppressed".to_string(),
        ));
    }
}

fn unit(chars: &[[u8; 2]], index: usize) -> u16 {
    u16::from_le_bytes(chars[index])
}

fn tab_item(chars: &[[u8; 2]], index: usize) -> RunItem {
    if index + 2 >= chars.len() {
        return RunItem::Tab;
    }
    let bits = u32::from(unit(chars, index + 1)) | (u32::from(unit(chars, index + 2)) << 16);
    let width = bits as i32;
    let info = if index + 7 < chars.len() {
        unit(chars, index + 3)
    } else {
        0
    };
    let raw_leader = usize::from(info & 0xFF);
    let raw_kind = usize::from(info >> 8);
    let leader = SHAPE_LINE_TYPES.get(raw_leader).copied().unwrap_or("NONE");
    let kind = raw_kind
        .checked_sub(1)
        .and_then(|value| TAB_KINDS.get(value))
        .copied()
        .unwrap_or("LEFT");
    if leader != "NONE" || kind != "LEFT" {
        RunItem::FormattedTab(hwp_model::model::Tab {
            width: (width > 0).then_some(HwpUnit::from(width)),
            kind: kind.to_string(),
            leader: leader.to_string(),
        })
    } else if width > 0 {
        RunItem::SizedTab(HwpUnit::from(width))
    } else {
        RunItem::Tab
    }
}

fn entry_position(entry: &[u8; 8]) -> u32 {
    u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]])
}

fn entry_id(entry: &[u8; 8]) -> i32 {
    i32::from_le_bytes([entry[4], entry[5], entry[6], entry[7]])
}

pub fn parse_paragraph(record: &Record, context: &mut ParseContext<'_>) -> Paragraph {
    parse_paragraph_record(record, context)
}

pub(super) fn parse_paragraph_record<D: AsRef<[u8]>>(
    record: &Record<D>,
    context: &mut ParseContext<'_>,
) -> Paragraph {
    let mut paragraph = Paragraph::default();
    let mut reader = record.reader();
    let _text_length = reader.u32() & 0x7FFF_FFFF;
    let _ = reader.u32();
    paragraph.para_pr_id = i32::from(reader.u16());
    paragraph.style_id = i32::from(reader.u8());
    let column_type = reader.u8();
    paragraph.page_break = column_type & 0x04 != 0;
    paragraph.column_break = column_type & 0x08 != 0;
    let _ = reader.u16();
    let _ = reader.u16();
    let _ = reader.u16();
    let _ = reader.u32();

    for ranges in record
        .children
        .iter()
        .filter(|child| child.tag == T_PARA_RANGE_TAG)
    {
        let mut reader = ranges.reader();
        while reader.remaining() >= 12 {
            paragraph.range_tags.push(RangeTag {
                start: reader.u32(),
                end: reader.u32(),
                tag: reader.u32(),
            });
        }
        if !reader.is_empty() {
            context.warnings.push(Warning::new(
                WarningKind::RecordTruncated,
                context.section_index,
                "PARA_RANGE_TAG has an incomplete entry",
            ));
        }
    }

    let entries = record
        .children
        .iter()
        .find(|child| child.tag == T_PARA_CHAR_SHAPE)
        .map_or(&[][..], |shapes| shapes.data.as_ref().as_chunks::<8>().0);
    let mut shape_at = Cow::Borrowed(entries);
    if !shape_at.is_sorted_by_key(entry_position) {
        shape_at.to_mut().sort_by_key(entry_position);
    }
    let fallback_id = if shape_at.is_empty() {
        context
            .document
            .styles
            .get(paragraph.style_id as usize)
            .map(|style| style.char_pr_id)
            .unwrap_or(0)
    } else {
        0
    };

    let mut controls = record
        .children
        .iter()
        .filter(|child| child.tag == T_CTRL_HEADER);
    if context.state.is_top_level() {
        paragraph.columns = controls.clone().find_map(parse_columns);
    }

    let chars = record
        .children
        .iter()
        .find(|child| child.tag == T_PARA_TEXT)
        .map_or(&[][..], |text| text.data.as_ref().as_chunks::<2>().0);

    let mut position = 0u32;
    let mut current = Run {
        char_pr_id: shape_at.first().map_or(fallback_id, entry_id),
        ..Run::default()
    };
    let mut buffer = String::new();
    let mut index = 0usize;
    let mut run_cursor = 0usize;
    while index < chars.len() {
        let code = unit(chars, index);
        while shape_at
            .get(run_cursor + 1)
            .is_some_and(|entry| entry_position(entry) <= position)
        {
            run_cursor += 1;
        }
        let shape = shape_at.get(run_cursor).map_or(fallback_id, entry_id);
        if shape != current.char_pr_id {
            flush_text(&mut buffer, &mut current);
            let finished = std::mem::replace(
                &mut current,
                Run {
                    char_pr_id: shape,
                    ..Run::default()
                },
            );
            if !finished.items.is_empty() {
                paragraph.runs.push(finished);
            }
        }
        if code == 13 {
            index += 1;
            position += 1;
            continue;
        }
        if matches!(code, 0..=23 | 25..=29) {
            flush_text(&mut buffer, &mut current);
        }
        if buffer.is_empty() && !context.take_run_item() {
            break;
        }
        match code {
            24 => {
                buffer.push('-');
                index += 1;
                position += 1;
            }
            30 => {
                buffer.push(hwp_model::NO_BREAK_SPACE);
                index += 1;
                position += 1;
            }
            31 => {
                buffer.push(hwp_model::FIXED_SPACE);
                index += 1;
                position += 1;
            }
            0 | 25..=29 => {
                current.items.push(RunItem::Skip(1));
                index += 1;
                position += 1;
            }
            10 => {
                current.items.push(RunItem::LineBreak);
                index += 1;
                position += 1;
            }
            9 => {
                current.items.push(tab_item(chars, index));
                index += 8;
                position += 8;
            }
            4..=8 | 19 | 20 => {
                current.items.push(RunItem::Skip(8));
                index += 8;
                position += 8;
            }
            1..=3 | 11 | 12 | 14..=18 | 21..=23 => {
                let (item, supscript) = if let Some(control) = controls.next() {
                    (
                        parse_control_record(control, context),
                        auto_number_supscript(control),
                    )
                } else {
                    (None, false)
                };
                match item {
                    Some(RunItem::Text(text)) => {
                        let units = text.encode_utf16().count();
                        append_control(
                            RunItem::Text(text),
                            supscript,
                            &mut current,
                            &mut paragraph.runs,
                        );
                        if units < 8 && context.take_run_item() {
                            current.items.push(RunItem::Skip((8 - units) as i32));
                        }
                    }
                    Some(item) => current.items.push(item),
                    None => current.items.push(RunItem::Skip(8)),
                }
                index += 8;
                position += 8;
            }
            _ => {
                if (0xD800..=0xDBFF).contains(&code) {
                    if let Some(low) = chars.get(index + 1).map(|&low| u16::from_le_bytes(low)) {
                        if (0xDC00..=0xDFFF).contains(&low) {
                            let value = 0x1_0000
                                + ((u32::from(code) - 0xD800) << 10)
                                + (u32::from(low) - 0xDC00);
                            if let Some(character) = char::from_u32(value) {
                                buffer.push(character);
                            } else {
                                warn_lone_surrogate(code, context);
                                buffer.push('\u{FFFD}');
                            }
                            index += 1;
                            position += 1;
                        } else {
                            warn_lone_surrogate(code, context);
                            buffer.push('\u{FFFD}');
                        }
                    } else {
                        warn_lone_surrogate(code, context);
                        buffer.push('\u{FFFD}');
                    }
                } else if (0xDC00..=0xDFFF).contains(&code) {
                    warn_lone_surrogate(code, context);
                    buffer.push('\u{FFFD}');
                } else {
                    buffer.push(char::from_u32(u32::from(code)).unwrap_or('\u{FFFD}'));
                }
                index += 1;
                position += 1;
            }
        }
    }
    flush_text(&mut buffer, &mut current);
    if current.items.is_empty() && paragraph.runs.last().is_some_and(|run| !run.supscript) {
        if let Some(previous) = paragraph.runs.pop() {
            current = previous;
        }
    }

    while context.state.run_items_left.is_some() {
        let Some(control) = controls.next() else {
            break;
        };
        if let Some(item) = parse_control_record(control, context) {
            if !context.take_run_item() {
                break;
            }
            append_control(
                item,
                auto_number_supscript(control),
                &mut current,
                &mut paragraph.runs,
            );
        }
    }
    if !current.items.is_empty() || paragraph.runs.is_empty() {
        paragraph.runs.push(current);
    }

    if let Some(line_seg) = record
        .children
        .iter()
        .find(|child| child.tag == T_PARA_LINE_SEG)
    {
        let mut line_reader = line_seg.reader();
        while line_reader.remaining() >= 36 {
            paragraph.line_segs.push(LineSeg {
                textpos: line_reader.u32() as i32,
                vertpos: HwpUnit::from(line_reader.i32()),
                vertsize: HwpUnit::from(line_reader.i32()),
                textheight: HwpUnit::from(line_reader.i32()),
                baseline: HwpUnit::from(line_reader.i32()),
                spacing: HwpUnit::from(line_reader.i32()),
                horzpos: HwpUnit::from(line_reader.i32()),
                horzsize: HwpUnit::from(line_reader.i32()),
                flags: line_reader.u32(),
            });
        }
    }

    paragraph.memos = parse_memos(&record.children, context);
    paragraph
}

fn parse_memos<D: AsRef<[u8]>>(
    children: &[Record<D>],
    context: &mut ParseContext<'_>,
) -> Vec<Memo> {
    let mut memos = Vec::new();
    let mut index = 0;
    while index < children.len() {
        if children[index].tag != T_MEMO_LIST {
            index += 1;
            continue;
        }
        let mut reader = children[index].reader();
        let shape_id = reader.u32() as i32;
        let end = children[index + 1..]
            .iter()
            .position(|child| child.tag == T_MEMO_LIST)
            .map_or(children.len(), |offset| index + 1 + offset);
        let paragraphs = list_groups(&children[index + 1..end])
            .next()
            .map_or_else(Vec::new, |group| parse_nested(group.paragraphs(), context));
        memos.push(Memo {
            shape_id,
            paragraphs,
        });
        index = end;
    }
    memos
}

#[cfg(test)]
mod tests {
    use hwp_model::model::{Document, RunItem, Section};

    use super::*;
    use crate::control::ParseState;

    fn record(tag: u16, data: Vec<u8>, children: Vec<Record>) -> Record {
        Record {
            tag,
            level: 0,
            data,
            children,
        }
    }

    #[test]
    fn repeated_line_breaks_stop_at_the_document_run_item_budget() {
        let text = record(T_PARA_TEXT, 0x000Au16.to_le_bytes().repeat(4), vec![]);
        let header = record(0, vec![0; 22], vec![text]);
        let document = Document::default();
        let mut state = ParseState::default();
        state.run_items_left = Some(6);
        let mut warnings = Vec::new();
        for (index, expected) in [(0, 4), (1, 2), (2, 0)] {
            state.start_section();
            let mut section = Section::default();
            let paragraph = parse_paragraph(
                &header,
                &mut ParseContext::new(
                    &document,
                    &mut section,
                    &mut state,
                    Some(index),
                    &mut warnings,
                ),
            );
            assert_eq!(paragraph.runs[0].items, vec![RunItem::LineBreak; expected]);
        }
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].kind, WarningKind::UnsupportedObject);
        assert!(warnings[0].detail.contains("run item budget"));
    }

    fn char_prs_by_unit(units: usize, shapes: &[(u32, i32)]) -> Vec<i32> {
        let text = std::iter::repeat_n(u16::from(b'a'), units)
            .flat_map(u16::to_le_bytes)
            .collect();
        let entries = shapes
            .iter()
            .flat_map(|&(start, id)| [start.to_le_bytes(), id.to_le_bytes()].concat())
            .collect();
        let header = record(
            0,
            vec![0; 22],
            vec![
                record(T_PARA_TEXT, text, Vec::new()),
                record(T_PARA_CHAR_SHAPE, entries, Vec::new()),
            ],
        );
        let document = Document::default();
        let mut section = Section::default();
        let mut state = ParseState::default();
        let mut warnings = Vec::new();
        let paragraph = parse_paragraph(
            &header,
            &mut ParseContext::new(&document, &mut section, &mut state, None, &mut warnings),
        );
        paragraph
            .runs
            .iter()
            .flat_map(|run| {
                run.items.iter().flat_map(|item| match item {
                    RunItem::Text(text) => vec![run.char_pr_id; text.len()],
                    other => panic!("unexpected item {other:?}"),
                })
            })
            .collect()
    }

    #[test]
    fn large_paragraph_matches_the_positional_mapping() {
        let shapes: Vec<(u32, i32)> = (0..5000)
            .map(|index: i32| (3 + (index as u32 / 2) * 7, index % 11))
            .collect();
        let expected: Vec<i32> = (0..20_000u32)
            .map(|position| {
                shapes
                    .iter()
                    .rev()
                    .find(|(start, _)| *start <= position)
                    .unwrap_or(&shapes[0])
                    .1
            })
            .collect();
        assert_eq!(char_prs_by_unit(20_000, &shapes), expected);
    }

    #[test]
    fn unsorted_char_shape_runs_apply_by_position() {
        assert_eq!(
            char_prs_by_unit(6, &[(4, 3), (0, 1), (2, 2)]),
            [1, 1, 2, 2, 3, 3]
        );
    }
}

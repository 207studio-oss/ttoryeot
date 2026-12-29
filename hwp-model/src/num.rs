use std::collections::BTreeMap;

use crate::model::{
    Bullet, Caption, Document, NumberingHead, ParaPr, Paragraph, RunItem, NUMBERING_LEVELS,
};
use crate::report::{Warning, WarningKind};

const HEAD_TEXT_BUDGET: usize = 16 << 20;
const ALWAYS_RESOLVED_LEVELS: usize = 7;

type Levels<'a> = [Option<&'a NumberingHead>; NUMBERING_LEVELS];

pub const FORMAT_NAMES: [&str; 17] = [
    "DIGIT",
    "CIRCLED_DIGIT",
    "ROMAN_CAPITAL",
    "ROMAN_SMALL",
    "LATIN_CAPITAL",
    "LATIN_SMALL",
    "CIRCLED_LATIN_CAPITAL",
    "CIRCLED_LATIN_SMALL",
    "HANGUL_SYLLABLE",
    "CIRCLED_HANGUL_SYLLABLE",
    "HANGUL_JAMO",
    "CIRCLED_HANGUL_JAMO",
    "HANGUL_PHONETIC",
    "IDEOGRAPH",
    "CIRCLED_IDEOGRAPH",
    "DECAGON_CIRCLE",
    "DECAGON_CIRCLE_HANJA",
];

pub fn format_name(code: u8) -> Option<&'static str> {
    match code {
        0x80 => Some("SYMBOL"),
        0x81 => Some("USER_CHAR"),
        _ => FORMAT_NAMES.get(usize::from(code)).copied(),
    }
}

pub fn format_code(name: &str) -> Option<u8> {
    match name {
        "SYMBOL" => Some(0x80),
        "USER_CHAR" => Some(0x81),
        _ => FORMAT_NAMES
            .iter()
            .position(|candidate| *candidate == name)
            .map(|n| n as u8),
    }
}

pub fn hwp5_format(attr: u32, warnings: &mut Vec<Warning>) -> &'static str {
    let code = ((attr >> 5) & 0x1F) as u8;
    format_name(code).unwrap_or_else(|| {
        warnings.push(Warning::new(
            WarningKind::UnknownNumberFormat,
            None,
            format!("number format code {code}"),
        ));
        "DIGIT"
    })
}

pub fn hwpx_format(name: &str, warnings: &mut Vec<Warning>) -> String {
    if format_code(name).is_some() {
        name.to_string()
    } else {
        warnings.push(Warning::new(
            WarningKind::UnknownNumberFormat,
            None,
            "unknown numbering numFormat",
        ));
        "DIGIT".to_string()
    }
}

pub fn format_number(number: i64, format: &str) -> String {
    if matches!(format, "SYMBOL" | "USER_CHAR") {
        return String::new();
    }
    if number <= 0 {
        return number.to_string();
    }
    let glyph = match format {
        "CIRCLED_DIGIT" if number <= 20 => range_char(number, 0x2460, 20),
        "CIRCLED_DIGIT" if number <= 35 => range_char(number - 20, 0x3251, 15),
        "CIRCLED_DIGIT" => range_char(number - 35, 0x32B1, 15),
        "ROMAN_CAPITAL" | "ROMAN_SMALL" => roman(number).map(|text| {
            if format == "ROMAN_SMALL" {
                text.to_lowercase()
            } else {
                text
            }
        }),
        "LATIN_CAPITAL" => range_char(number, 0x41, 26),
        "LATIN_SMALL" => range_char(number, 0x61, 26),
        "CIRCLED_LATIN_CAPITAL" => range_char(number, 0x24B6, 26),
        "CIRCLED_LATIN_SMALL" => range_char(number, 0x24D0, 26),
        "HANGUL_SYLLABLE" => hangul_syllable(number),
        "CIRCLED_HANGUL_SYLLABLE" => range_char(number, 0x326E, 14),
        "HANGUL_JAMO" => sequence(number, "ㄱㄴㄷㄹㅁㅂㅅㅇㅈㅊㅋㅌㅍㅎ"),
        "CIRCLED_HANGUL_JAMO" => range_char(number, 0x3260, 14),
        "HANGUL_PHONETIC" => positional(number, "일이삼사오육칠팔구", "십백천"),
        "IDEOGRAPH" => positional(number, "一二三四五六七八九", "十百千"),
        "CIRCLED_IDEOGRAPH" => range_char(number, 0x3280, 10),
        "DECAGON_CIRCLE" => sequence(number, "갑을병정무기경신임계"),
        "DECAGON_CIRCLE_HANJA" => sequence(number, "甲乙丙丁戊己庚辛壬癸"),
        _ => None,
    };
    glyph.unwrap_or_else(|| number.to_string())
}

fn range_char(number: i64, first: u32, count: i64) -> Option<String> {
    (1..=count)
        .contains(&number)
        .then_some(number)
        .and_then(|n| char::from_u32(first + n as u32 - 1))
        .map(String::from)
}

fn sequence(number: i64, chars: &str) -> Option<String> {
    usize::try_from(number - 1)
        .ok()
        .and_then(|n| chars.chars().nth(n))
        .map(String::from)
}

fn hangul_syllable(number: i64) -> Option<String> {
    const INITIALS: [u32; 14] = [0, 2, 3, 5, 6, 7, 9, 11, 12, 14, 15, 16, 17, 18];
    const VOWELS: [u32; 6] = [0, 4, 8, 13, 18, 20];
    let index = usize::try_from(number - 1).ok()?;
    let initial = INITIALS.get(index % 14)?;
    let vowel = VOWELS.get(index / 14)?;
    char::from_u32(0xAC00 + initial * 588 + vowel * 28).map(String::from)
}

fn roman(mut number: i64) -> Option<String> {
    if number > 3999 {
        return None;
    }
    let mut text = String::new();
    for (value, symbol) in [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ] {
        while number >= value {
            text.push_str(symbol);
            number -= value;
        }
    }
    Some(text)
}

fn positional(number: i64, digits: &str, units: &str) -> Option<String> {
    if number > 9999 {
        return None;
    }
    let mut text = String::new();
    for (index, divisor) in [1, 10, 100, 1000].into_iter().enumerate().rev() {
        let digit = (number / divisor) % 10;
        if digit == 0 {
            continue;
        }
        if digit != 1 || index == 0 {
            text.push_str(&sequence(digit, digits)?);
        }
        if index > 0 {
            text.push_str(&sequence(index as i64, units)?);
        }
    }
    Some(text)
}

pub fn resolve_heads(document: &mut Document) -> Vec<Warning> {
    let mut resolver = HeadResolver {
        para_prs: document.para_prs.iter().map(|p| (p.id, p)).collect(),
        numberings: document
            .numberings
            .iter()
            .map(|n| (n.id, n.levels()))
            .collect(),
        bullets: document.bullets.iter().map(|b| (b.id, b)).collect(),
        counters: BTreeMap::new(),
        outline_numbering_id: None,
        header: None,
        footer: None,
        budget: Some(HEAD_TEXT_BUDGET),
        section: 0,
        warnings: Vec::new(),
    };
    for (index, section) in (0..).zip(&mut document.sections) {
        resolver.section = index;
        resolver.outline_numbering_id = section.outline_numbering_id;
        resolver.header = None;
        resolver.footer = None;
        resolver.paragraphs(&mut section.paragraphs);
        let header = resolver.header.take();
        let footer = resolver.footer.take();
        match header {
            Some(header) => section.header = header,
            None => resolver.paragraphs(&mut section.header),
        }
        match footer {
            Some(footer) => section.footer = footer,
            None => resolver.paragraphs(&mut section.footer),
        }
        let body_counters = std::mem::take(&mut resolver.counters);
        for master in &mut section.master_pages {
            resolver.counters.clear();
            resolver.paragraphs(&mut master.paragraphs);
        }
        resolver.counters = body_counters;
    }
    resolver.warnings
}

struct HeadResolver<'a> {
    para_prs: BTreeMap<i32, &'a ParaPr>,
    numberings: BTreeMap<i32, Levels<'a>>,
    bullets: BTreeMap<i32, &'a Bullet>,
    counters: BTreeMap<i32, [i64; NUMBERING_LEVELS]>,
    outline_numbering_id: Option<i32>,
    header: Option<Vec<Paragraph>>,
    footer: Option<Vec<Paragraph>>,
    budget: Option<usize>,
    section: u32,
    warnings: Vec<Warning>,
}

impl HeadResolver<'_> {
    fn charge(&mut self, cost: usize) -> bool {
        let left = self.budget.and_then(|left| left.checked_sub(cost));
        if left.is_none() && self.budget.is_some() {
            self.warnings.push(Warning::new(
                WarningKind::UnsupportedObject,
                Some(self.section),
                "paragraph head text exceeds the document budget",
            ));
        }
        self.budget = left;
        left.is_some()
    }

    fn head(&mut self, paragraph: &Paragraph) -> Option<String> {
        let budget = self.budget?;
        let para_pr = self.para_prs.get(&paragraph.para_pr_id)?;
        if para_pr.heading_type == "BULLET" {
            let bullet = *self.bullets.get(&para_pr.heading_id_ref)?;
            return self
                .charge(bullet.char.len())
                .then(|| bullet.char.replace('\u{00AD}', "-"));
        }
        if !matches!(para_pr.heading_type.as_str(), "NUMBER" | "OUTLINE") {
            return None;
        }
        let level = usize::try_from(para_pr.heading_level).ok()?;
        let id = para_pr.numbering_id(self.outline_numbering_id);
        let levels = *self.numberings.get(&id)?;
        let head = (*levels.get(level)?)?;
        let starts = levels.map(|head| head.map_or(0, |head| i64::from(head.start) - 1));
        let counters = self.counters.entry(id).or_insert(starts);
        if let Some(counter) = counters.get_mut(level) {
            *counter = counter.saturating_add(1);
        }
        for (counter, start) in counters.iter_mut().zip(starts).skip(level + 1) {
            *counter = start;
        }
        let mut text = String::new();
        let mut chars = head.text.chars();
        while let Some(ch) = chars.next() {
            if text.len() > budget {
                break;
            }
            if ch == '^' {
                let referenced = match chars.as_str().as_bytes() {
                    [b'1', b'0', ..] => Some((9, 2)),
                    [digit @ b'1'..=b'9', ..] => Some((usize::from(digit - b'1'), 1)),
                    _ => None,
                }
                .filter(|&(n, _)| n < ALWAYS_RESOLVED_LEVELS || levels[n].is_some());
                if let Some((index, digits)) = referenced {
                    chars.nth(digits - 1);
                    let format = levels[index].map_or("DIGIT", |head| head.format.as_str());
                    text.push_str(&format_number(counters[index], format));
                    continue;
                }
            }
            text.push(ch);
        }
        self.charge(text.len().max(head.text.len())).then_some(text)
    }

    fn paragraphs(&mut self, paragraphs: &mut [Paragraph]) {
        for paragraph in paragraphs {
            paragraph.head_text = self.head(paragraph);
            for run in &mut paragraph.runs {
                for item in &mut run.items {
                    self.item(item);
                }
            }
            for memo in &mut paragraph.memos {
                self.paragraphs(&mut memo.paragraphs);
            }
        }
    }

    fn caption(&mut self, caption: &mut Option<Caption>) {
        if let Some(caption) = caption {
            self.paragraphs(&mut caption.paragraphs);
        }
    }

    fn item(&mut self, item: &mut RunItem) {
        match item {
            RunItem::Table(table) => {
                self.caption(&mut table.caption);
                for cell in &mut table.cells {
                    self.paragraphs(&mut cell.paragraphs);
                }
            }
            RunItem::Picture(picture) => self.caption(&mut picture.caption),
            RunItem::Shape(shape) => {
                self.caption(&mut shape.caption);
                self.paragraphs(&mut shape.paragraphs);
                for child in &mut shape.children {
                    self.item(&mut child.item);
                }
            }
            RunItem::Note(note) => self.paragraphs(&mut note.paragraphs),
            RunItem::Header { paragraphs, .. } => {
                self.paragraphs(paragraphs);
                if self.header.is_none() && !paragraphs.is_empty() {
                    self.header = Some(paragraphs.clone());
                }
            }
            RunItem::Footer { paragraphs, .. } => {
                self.paragraphs(paragraphs);
                if self.footer.is_none() && !paragraphs.is_empty() {
                    self.footer = Some(paragraphs.clone());
                }
            }
            RunItem::Text(_)
            | RunItem::Tab
            | RunItem::SizedTab(_)
            | RunItem::FormattedTab(_)
            | RunItem::LineBreak
            | RunItem::AutoNum(_)
            | RunItem::Control(_)
            | RunItem::Compose(_)
            | RunItem::Skip(_)
            | RunItem::PageHiding { .. }
            | RunItem::NewNum(_)
            | RunItem::PageNum { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{resolve_heads, HEAD_TEXT_BUDGET};
    use crate::model::{
        Bullet, Document, MasterPage, Numbering, NumberingHead, ParaPr, Paragraph, Run, RunItem,
        Section,
    };
    use crate::{DocumentInfo, Parsed};

    fn paragraph(para_pr_id: i32) -> Paragraph {
        Paragraph {
            para_pr_id,
            ..Paragraph::default()
        }
    }

    fn head_texts(paragraphs: &[Paragraph]) -> Vec<&str> {
        paragraphs
            .iter()
            .filter_map(|paragraph| paragraph.head_text.as_deref())
            .collect()
    }

    #[test]
    fn master_pages_resolve_heads_without_shifting_body_numbering() {
        let section = Section {
            paragraphs: vec![paragraph(1)],
            master_pages: vec![
                MasterPage {
                    applies: "BOTH".into(),
                    paragraphs: vec![paragraph(2), paragraph(1), paragraph(1)],
                },
                MasterPage {
                    applies: "ODD".into(),
                    paragraphs: vec![paragraph(1)],
                },
            ],
            ..Section::default()
        };
        let mut document = Document {
            para_prs: vec![
                ParaPr {
                    id: 1,
                    heading_type: "NUMBER".into(),
                    heading_id_ref: 1,
                    ..ParaPr::default()
                },
                ParaPr {
                    id: 2,
                    heading_type: "BULLET".into(),
                    heading_id_ref: 1,
                    ..ParaPr::default()
                },
            ],
            numberings: vec![Numbering {
                id: 1,
                heads: vec![NumberingHead {
                    level: 1,
                    start: 1,
                    text: "^1.".into(),
                    format: "DIGIT".into(),
                    ..NumberingHead::default()
                }],
                ..Numbering::default()
            }],
            bullets: vec![Bullet {
                id: 1,
                ..Bullet::default()
            }],
            sections: vec![section.clone(), section],
            ..Document::default()
        };
        resolve_heads(&mut document);
        for (section, body) in document.sections.iter().zip(["1.", "2."]) {
            assert_eq!(head_texts(&section.paragraphs), [body]);
            assert_eq!(
                head_texts(&section.master_pages[0].paragraphs),
                ["•", "1.", "2."]
            );
            assert_eq!(head_texts(&section.master_pages[1].paragraphs), ["1."]);
        }
    }

    fn numbered(heads: Vec<NumberingHead>, levels: &[i32]) -> Document {
        Document {
            para_prs: levels
                .iter()
                .map(|&level| ParaPr {
                    id: level,
                    heading_type: "NUMBER".into(),
                    heading_id_ref: 1,
                    heading_level: level,
                    ..ParaPr::default()
                })
                .collect(),
            numberings: vec![Numbering {
                id: 1,
                heads,
                ..Numbering::default()
            }],
            sections: vec![Section {
                paragraphs: levels.iter().map(|&level| paragraph(level)).collect(),
                ..Section::default()
            }],
            ..Document::default()
        }
    }

    fn head(level: i32, text: &str) -> NumberingHead {
        NumberingHead {
            level,
            text: text.into(),
            ..NumberingHead::default()
        }
    }

    #[test]
    fn head_text_stops_at_the_document_budget_with_one_warning() {
        let mut document = numbered(vec![head(1, &"x".repeat(1 << 20))], &[0]);
        document.sections[0].paragraphs = vec![paragraph(0); 100_000];
        let warnings = resolve_heads(&mut document);
        let total: usize = head_texts(&document.sections[0].paragraphs)
            .iter()
            .map(|text| text.len())
            .sum();
        assert!(total > 0 && total <= HEAD_TEXT_BUDGET);
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn templates_that_print_nothing_still_spend_the_budget() {
        let mut symbol = head(1, &"^1".repeat(1 << 19));
        symbol.format = "SYMBOL".into();
        let mut document = numbered(vec![symbol], &[0]);
        document.sections[0].paragraphs = vec![paragraph(0); 1_000];
        assert_eq!(resolve_heads(&mut document).len(), 1);
    }

    #[test]
    fn bullets_spend_the_budget_and_parsed_keeps_the_warning() {
        let document = Document {
            para_prs: vec![ParaPr {
                id: 1,
                heading_type: "BULLET".into(),
                heading_id_ref: 1,
                ..ParaPr::default()
            }],
            bullets: vec![Bullet {
                id: 1,
                char: "x".repeat(HEAD_TEXT_BUDGET / 2 + 1),
                ..Bullet::default()
            }],
            sections: vec![Section {
                paragraphs: vec![paragraph(1); 3],
                ..Section::default()
            }],
            ..Document::default()
        };
        let parsed = Parsed {
            document,
            warnings: Vec::new(),
            info: DocumentInfo::default(),
        }
        .with_resolved_heads();
        assert_eq!(head_texts(&parsed.document.sections[0].paragraphs).len(), 1);
        assert_eq!(parsed.warnings.len(), 1);
    }

    #[test]
    fn tenth_level_reference_uses_the_tenth_counter() {
        let mut document = numbered(vec![head(1, "^1."), head(10, "^10.")], &[0, 9, 9]);
        resolve_heads(&mut document);
        assert_eq!(
            head_texts(&document.sections[0].paragraphs),
            ["1.", "1.", "2."]
        );
    }

    #[test]
    fn declared_levels_past_seven_resolve_and_undeclared_references_stay_literal() {
        let mut document = numbered(
            vec![head(1, "^1 ^7 ^8 ^9 ^10 ^0"), head(8, "^8.")],
            &[0, 7, 8],
        );
        resolve_heads(&mut document);
        assert_eq!(
            head_texts(&document.sections[0].paragraphs),
            ["1 0 0 ^9 ^10 ^0", "1."]
        );
        let mut document = numbered(vec![head(1, "^8"), head(10, "열")], &[0, 9]);
        resolve_heads(&mut document);
        assert_eq!(head_texts(&document.sections[0].paragraphs), ["^8", "열"]);
    }

    #[test]
    fn added_heads_keep_the_first_of_each_valid_level() {
        let mut numbering = Numbering::default();
        for (level, text) in [(0, "a"), (11, "b"), (10, "c"), (10, "d")] {
            numbering.add_head(head(level, text));
        }
        assert_eq!(numbering.heads, [head(10, "c")]);
    }

    #[test]
    fn resolving_twice_derives_the_same_header_and_footer_from_the_body() {
        let inline = |items| Paragraph {
            runs: vec![Run {
                items,
                ..Run::default()
            }],
            ..paragraph(0)
        };
        let footer = RunItem::Footer {
            paragraphs: vec![paragraph(0)],
            applies: "BOTH".into(),
        };
        let mut document = numbered(vec![head(1, "^1.")], &[0]);
        document.sections[0]
            .paragraphs
            .push(inline(vec![RunItem::Header {
                paragraphs: vec![paragraph(0)],
                applies: "BOTH".into(),
            }]));
        document.sections[0].footer = vec![inline(vec![footer])];
        resolve_heads(&mut document);
        let once = document.clone();
        resolve_heads(&mut document);
        assert_eq!(document, once);
        assert_eq!(head_texts(&document.sections[0].header), ["3."]);
        assert!(matches!(
            document.sections[0].footer[0].runs[0].items[0],
            RunItem::Footer { .. }
        ));
    }
}

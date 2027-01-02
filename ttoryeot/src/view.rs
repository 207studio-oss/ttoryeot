use std::collections::{BTreeSet, HashMap};

use hwp_core::{Document, Fatal, Metadata, Paragraph, ParseOptions, Parsed, RunItem, Warning};
use serde::Serialize;

use crate::fonts::FontBook;

use crate::scene;
use crate::{Error, markdown, pdf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageSet(Vec<(usize, Option<usize>)>);

impl PageSet {
    pub fn parse(value: &str) -> Result<Self, String> {
        let number = |text: &str| {
            text.trim()
                .parse::<usize>()
                .ok()
                .filter(|page| *page > 0)
                .ok_or_else(|| format!("쪽 범위가 올바르지 않습니다: {value}"))
        };
        let mut ranges = Vec::new();
        for part in value.split(',') {
            let range = match part.split_once('-') {
                Some((first, "")) => (number(first)?, None),
                Some((first, last)) => (number(first)?, Some(number(last)?)),
                None => (number(part)?, Some(number(part)?)),
            };
            if range.1.is_some_and(|last| last < range.0) {
                return Err(format!("쪽 범위가 올바르지 않습니다: {value}"));
            }
            ranges.push(range);
        }
        Ok(Self(ranges))
    }

    pub fn select(&self, total: usize) -> Vec<usize> {
        let mut pages = BTreeSet::new();
        for (first, last) in &self.0 {
            let last = last.unwrap_or(total).min(total);
            pages.extend(*first - 1..last);
        }
        pages.into_iter().collect()
    }
}

fn selected(pages: Option<&PageSet>, total: usize) -> Vec<usize> {
    pages.map_or_else(|| (0..total).collect(), |set| set.select(total))
}

fn parse(bytes: &[u8], password: Option<&str>) -> Result<Parsed, Fatal> {
    hwp_core::parse(
        bytes,
        &ParseOptions {
            password: password.map(str::to_string),
            ..ParseOptions::default()
        },
    )
}

const LANGS: [&str; 7] = [
    "hangul", "latin", "hanja", "japanese", "other", "symbol", "user",
];

pub fn used_fonts(document: &Document) -> BTreeSet<String> {
    let char_prs: HashMap<i32, _> = document.char_prs.iter().map(|pr| (pr.id, pr)).collect();
    let mut used = HashMap::new();
    for section in &document.sections {
        mark_paragraphs(&section.paragraphs, &mut used);
        for master in &section.master_pages {
            mark_paragraphs(&master.paragraphs, &mut used);
        }
    }
    let mut names = BTreeSet::new();
    for (id, mask) in used {
        let Some(char_pr) = char_prs.get(&id) else {
            continue;
        };
        for (bit, lang) in LANGS.into_iter().enumerate() {
            if mask & (1 << bit) != 0
                && let Some(&index) = char_pr.font_ref.get(lang)
                && let Some(face) = document.font_face(lang, index)
                && !face.name.is_empty()
                && !names.contains(&face.name)
            {
                names.insert(face.name.clone());
            }
        }
    }
    names
}

fn mark_paragraphs(paragraphs: &[Paragraph], used: &mut HashMap<i32, u8>) {
    for paragraph in paragraphs {
        for run in &paragraph.runs {
            let mut mask = 0_u8;
            for item in &run.items {
                match item {
                    RunItem::Text(text) => mask |= lang_mask(text),
                    RunItem::Compose(compose) => mask |= lang_mask(&compose.text),
                    _ => mark_nested(item, used),
                }
            }
            if mask != 0 {
                *used.entry(run.char_pr_id).or_default() |= mask;
            }
        }
        for memo in &paragraph.memos {
            mark_paragraphs(&memo.paragraphs, used);
        }
    }
}

fn mark_nested(item: &RunItem, used: &mut HashMap<i32, u8>) {
    let caption = match item {
        RunItem::Table(table) => {
            for cell in &table.cells {
                mark_paragraphs(&cell.paragraphs, used);
            }
            &table.caption
        }
        RunItem::Picture(picture) => &picture.caption,
        RunItem::Shape(shape) => {
            mark_paragraphs(&shape.paragraphs, used);
            for child in &shape.children {
                mark_nested(&child.item, used);
            }
            &shape.caption
        }
        RunItem::Note(note) => return mark_paragraphs(&note.paragraphs, used),
        RunItem::Header { paragraphs, .. } | RunItem::Footer { paragraphs, .. } => {
            return mark_paragraphs(paragraphs, used);
        }
        _ => return,
    };
    if let Some(caption) = caption {
        mark_paragraphs(&caption.paragraphs, used);
    }
}

fn lang_mask(text: &str) -> u8 {
    text.chars()
        .filter(|ch| !ch.is_whitespace())
        .fold(0, |mask, ch| {
            let lang = crate::lang_of(ch);
            LANGS
                .iter()
                .position(|known| *known == lang)
                .map_or(mask, |bit| mask | (1 << bit))
        })
}

#[derive(Debug, Clone, Serialize)]
pub struct UsedFont {
    pub name: String,
    pub available: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DocumentReport {
    pub format: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub encrypted: bool,
    pub opened: bool,
    pub distribution: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pages: Option<usize>,
    pub metadata: Metadata,
    pub fonts: Vec<UsedFont>,
    pub warnings: Vec<Warning>,
}

pub fn inspect(
    bytes: &[u8],
    password: Option<&str>,
    fonts: &mut FontBook,
) -> Result<DocumentReport, Error> {
    let format = hwp_core::format_name(bytes);
    let parsed = match parse(bytes, password) {
        Ok(parsed) => parsed,
        Err(Fatal::PasswordProtected) => {
            return Ok(DocumentReport {
                format,
                version: None,
                encrypted: true,
                opened: false,
                distribution: false,
                pages: None,
                metadata: Metadata::default(),
                fonts: Vec::new(),
                warnings: Vec::new(),
            });
        }
        Err(error) => return Err(error.into()),
    };
    let Parsed {
        document,
        warnings,
        info,
    } = parsed;
    let pages = crate::render(&document, fonts).len();
    let fonts = used_fonts(&document)
        .into_iter()
        .map(|name| UsedFont {
            available: fonts.has(&name),
            name,
        })
        .collect();
    Ok(DocumentReport {
        format,
        version: info.version,
        encrypted: info.encrypted,
        opened: true,
        distribution: info.distribution,
        pages: Some(pages),
        metadata: info.metadata,
        fonts,
        warnings,
    })
}

pub struct SelectedPdf {
    pub pdf: Vec<u8>,
    pub page_count: usize,
    pub pages: Vec<usize>,
    pub warnings: Vec<Warning>,
}

pub struct SelectedPages {
    pub pages: Vec<scene::Page>,
    pub page_count: usize,
    pub page_numbers: Vec<usize>,
    pub warnings: Vec<Warning>,
}

pub fn selected_pages(
    bytes: &[u8],
    password: Option<&str>,
    fonts: &mut FontBook,
    pages: Option<&PageSet>,
) -> Result<SelectedPages, Error> {
    let Parsed {
        document,
        mut warnings,
        ..
    } = parse(bytes, password)?;
    let all = crate::render(&document, fonts);
    pdf::warn_invalid_headers(&document, &mut warnings);
    drop(document);
    let page_count = all.len();
    let chosen = selected(pages, page_count);
    let page_numbers = chosen.iter().map(|page| page + 1).collect();
    let chosen: BTreeSet<usize> = chosen.into_iter().collect();
    let pages = all
        .into_iter()
        .enumerate()
        .filter_map(|(index, page)| chosen.contains(&index).then_some(page))
        .collect();
    Ok(SelectedPages {
        pages,
        page_count,
        page_numbers,
        warnings,
    })
}

pub fn selected_pdf(
    bytes: &[u8],
    password: Option<&str>,
    fonts: &mut FontBook,
    pages: Option<&PageSet>,
) -> Result<SelectedPdf, Error> {
    let SelectedPages {
        pages: scene,
        page_count,
        page_numbers,
        mut warnings,
    } = selected_pages(bytes, password, fonts, pages)?;
    let pdf = if scene.is_empty() {
        Vec::new()
    } else {
        pdf::write_with_warnings(scene, fonts, None, &mut warnings).map_err(Error::Pdf)?
    };
    Ok(SelectedPdf {
        pdf,
        page_count,
        pages: page_numbers,
        warnings,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextFormat {
    Plain,
    Markdown,
}

#[derive(Debug, Clone, Serialize)]
pub struct TextOutput {
    pub page_count: usize,
    pub pages: Vec<usize>,
    pub text: String,
    pub warnings: Vec<Warning>,
}

fn plain_page(lines: &[String]) -> String {
    let mut out: Vec<&str> = Vec::new();
    for line in lines {
        if !line.is_empty() || out.last().is_some_and(|last| !last.is_empty()) {
            out.push(line);
        }
    }
    while out.last().is_some_and(|last| last.is_empty()) {
        out.pop();
    }
    out.join("\n")
}

pub fn extract_text(
    bytes: &[u8],
    password: Option<&str>,
    fonts: &mut FontBook,
    format: TextFormat,
    pages: Option<&PageSet>,
) -> Result<TextOutput, Error> {
    let Parsed {
        document, warnings, ..
    } = parse(bytes, password)?;
    let layout = ttoryeot_layout::render_with_text(&document, fonts);
    let page_count = layout.pages.len();
    let chosen = selected(pages, page_count);
    let text = match format {
        TextFormat::Plain => chosen
            .iter()
            .map(|index| plain_page(&layout.text[*index]))
            .collect::<Vec<_>>()
            .join("\u{C}"),
        TextFormat::Markdown => {
            let wanted: BTreeSet<usize> = chosen.iter().copied().collect();
            let mut paragraphs: HashMap<usize, BTreeSet<usize>> = HashMap::new();
            for span in &layout.paragraphs {
                if wanted
                    .range(span.first_page..=span.last_page)
                    .next()
                    .is_some()
                {
                    paragraphs
                        .entry(span.section)
                        .or_default()
                        .insert(span.paragraph);
                }
            }
            markdown::write(&document, &paragraphs)
        }
    };
    Ok(TextOutput {
        page_count,
        pages: chosen.iter().map(|page| page + 1).collect(),
        text,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use hwp_core::{Cell, CharPr, FontFace, MasterPage, Run, Section, Table};

    use super::*;

    #[test]
    fn page_sets_clamp_sort_and_reject_bad_ranges() {
        let set = PageSet::parse("7-,1-3,2,5").unwrap();
        assert_eq!(set.select(8), [0, 1, 2, 4, 6, 7]);
        assert_eq!(set.select(2), [0, 1]);
        assert!(PageSet::parse("9").unwrap().select(2).is_empty());
        for bad in ["", "0", "3-2", "a", "1,,2", "-3"] {
            assert!(PageSet::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn used_fonts_lists_only_fonts_of_runs_with_text() {
        let char_pr = |id: i32, face: i32| CharPr {
            id,
            font_ref: BTreeMap::from([("hangul".to_string(), face), ("hanja".to_string(), 3)]),
            ..CharPr::default()
        };
        let run = |char_pr_id: i32, text: &str| Run {
            char_pr_id,
            items: vec![RunItem::Text(text.to_string())],
            supscript: false,
        };
        let face = |id: i32, name: &str| FontFace {
            id,
            ..FontFace::new(name)
        };
        let document = Document {
            font_faces: BTreeMap::from([
                (
                    "hangul".to_string(),
                    vec![
                        face(40, "안 쓰는 글꼴"),
                        face(30, "빈 칸 글꼴"),
                        face(7, "쓰는 글꼴"),
                    ],
                ),
                ("hanja".to_string(), vec![face(3, "한자 글꼴")]),
            ]),
            char_prs: vec![char_pr(9, 40), char_pr(20, 30), char_pr(5, 7)],
            sections: vec![Section {
                paragraphs: vec![Paragraph {
                    runs: vec![run(5, "가"), run(20, " ")],
                    ..Paragraph::default()
                }],
                ..Section::default()
            }],
            ..Document::default()
        };
        assert_eq!(
            used_fonts(&document),
            BTreeSet::from(["쓰는 글꼴".to_string()])
        );
    }

    #[test]
    fn used_fonts_reaches_nested_paragraphs_and_master_pages() {
        let paragraph = |char_pr_id: i32, items: Vec<RunItem>| Paragraph {
            runs: vec![Run {
                char_pr_id,
                items,
                supscript: false,
            }],
            ..Paragraph::default()
        };
        let text = |id: i32| paragraph(id, vec![RunItem::Text("가".to_string())]);
        let table = Table {
            cells: vec![Cell {
                paragraphs: vec![text(1)],
                ..Cell::default()
            }],
            ..Table::default()
        };
        let header = RunItem::Header {
            paragraphs: vec![text(2)],
            applies: "BOTH".to_string(),
        };
        let document = Document {
            font_faces: BTreeMap::from([(
                "hangul".to_string(),
                (1..=3)
                    .map(|id| FontFace {
                        id,
                        ..FontFace::new(format!("글꼴 {id}"))
                    })
                    .collect(),
            )]),
            char_prs: (1..=3)
                .map(|id| CharPr {
                    id,
                    font_ref: BTreeMap::from([("hangul".to_string(), id)]),
                    ..CharPr::default()
                })
                .collect(),
            sections: vec![Section {
                paragraphs: vec![paragraph(9, vec![RunItem::Table(Box::new(table)), header])],
                master_pages: vec![MasterPage {
                    applies: "BOTH".to_string(),
                    paragraphs: vec![text(3)],
                }],
                ..Section::default()
            }],
            ..Document::default()
        };
        assert_eq!(
            used_fonts(&document),
            BTreeSet::from([1, 2, 3].map(|id| format!("글꼴 {id}")))
        );
    }
}

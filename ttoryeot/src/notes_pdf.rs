use crate::annotation_export::{self, Annotation, Pin};
use crate::fonts::{FaceId, FontBook};
use crate::scene::{self, GlyphRun, Item, Page, PathOp, Rect};
use std::borrow::Cow;
use std::collections::HashMap;

const OPEN: u32 = 0xc2410c;
const INK: u32 = 0x1a1d21;
const MUTED: u32 = 0x6b737d;
const LINE: u32 = 0xd5dae0;
const BAR: u32 = 0xf7f8fa;
const MARGIN: f32 = 56.0;
const LINE_HEIGHT: f32 = 17.0;

struct Typesetter<'a> {
    fonts: &'a mut FontBook,
    regular: FaceId,
    bold: FaceId,
    faces: Vec<FaceId>,
    glyphs: HashMap<(char, bool), (FaceId, u32, f32)>,
}

impl<'a> Typesetter<'a> {
    fn new(fonts: &'a mut FontBook) -> Result<Self, String> {
        let regular = fonts
            .find_installed("Noto Sans KR", false)
            .map(|face| face.0)
            .or_else(|| fonts.any_face())
            .ok_or("PDF에 쓸 글꼴이 없어요")?;
        let bold = fonts
            .find_installed("Noto Sans KR", true)
            .map(|face| face.0)
            .unwrap_or(regular);
        let faces = fonts.embeddable_faces().collect();
        Ok(Self {
            fonts,
            regular,
            bold,
            faces,
            glyphs: HashMap::new(),
        })
    }

    fn glyph(&mut self, c: char, bold: bool, size: f32) -> (FaceId, u32, f32) {
        if let Some(&(face, glyph, advance)) = self.glyphs.get(&(c, bold)) {
            return (face, glyph, advance * size);
        }
        let first = if bold { self.bold } else { self.regular };
        let mut selected = self.fonts.glyph(first, c).map(|g| (first, g));
        if selected.is_none()
            && let Some((fallback, _)) = self.fonts.fallback(first, bold)
            && self.fonts.covers(fallback, c)
        {
            selected = self.fonts.glyph(fallback, c).map(|g| (fallback, g));
        }
        if selected.is_none() {
            for &face in &self.faces {
                if self.fonts.covers(face, c)
                    && let Some(glyph) = self.fonts.glyph(face, c)
                {
                    selected = Some((face, glyph));
                    break;
                }
            }
        }
        let (face, glyph, advance) = selected.map_or((first, 0, 0.6), |(face, glyph)| {
            (face, glyph.glyph, glyph.advance)
        });
        self.glyphs.insert((c, bold), (face, glyph, advance));
        (face, glyph, advance * size)
    }

    fn width(&mut self, text: &str, size: f32, bold: bool) -> f32 {
        text.chars().map(|c| self.glyph(c, bold, size).2).sum()
    }

    fn text(
        &mut self,
        items: &mut Vec<Item>,
        text: &str,
        (x, baseline): (f32, f32),
        size: f32,
        bold: bool,
        color: u32,
    ) -> f32 {
        let mut advance = 0.0;
        let mut run: Option<GlyphRun> = None;
        for c in text.chars() {
            if c == '\n' {
                let current = run.get_or_insert_with(|| GlyphRun {
                    face: if bold { self.bold } else { self.regular },
                    size,
                    origin: (x + advance, baseline),
                    scale_x: 1.0,
                    pdf_character_spacing: None,
                    italic: false,
                    bold_stroke: None,
                    color,
                    glyphs: Vec::new(),
                    text: String::new(),
                    ranges: Vec::new(),
                });
                current.text.push(c);
                continue;
            }
            let (face, glyph, width) = self.glyph(c, bold, size);
            if run.as_ref().is_some_and(|r| r.face != face) {
                items.push(Item::Glyphs(Box::new(run.take().unwrap())));
            }
            let current = run.get_or_insert_with(|| GlyphRun {
                face,
                size,
                origin: (x + advance, baseline),
                scale_x: 1.0,
                pdf_character_spacing: None,
                italic: false,
                bold_stroke: None,
                color,
                glyphs: Vec::new(),
                text: String::new(),
                ranges: Vec::new(),
            });
            let start = current.text.len();
            current.text.push(c);
            current.ranges.push(start..current.text.len());
            current.glyphs.push((glyph, x + advance - current.origin.0));
            advance += width;
        }
        if let Some(run) = run {
            items.push(Item::Glyphs(Box::new(run)));
        }
        advance
    }

    fn wrap(&mut self, text: &str, width: f32, size: f32, bold: bool) -> Vec<String> {
        let text = if text.contains(['\t', '\r']) {
            Cow::Owned(
                text.replace('\t', "    ")
                    .replace("\r\n", "\n")
                    .replace('\r', "\n"),
            )
        } else {
            Cow::Borrowed(text)
        };
        let mut lines = Vec::new();
        let mut paragraphs = text.split('\n').peekable();
        while let Some(paragraph) = paragraphs.next() {
            let mut line = String::new();
            let mut line_width = 0.0;
            let mut last_space: Option<usize> = None;
            for c in paragraph.chars() {
                let glyph_width = self.glyph(c, bold, size).2;
                if line_width + glyph_width > width && !line.is_empty() {
                    if let Some(at) = last_space {
                        let tail = line.split_off(at);
                        lines.push(line);
                        line = tail;
                        line_width = self.width(&line, size, bold);
                    } else {
                        lines.push(std::mem::take(&mut line));
                        line_width = 0.0;
                    }
                    if line_width + glyph_width > width && !line.is_empty() {
                        lines.push(std::mem::take(&mut line));
                        line_width = 0.0;
                    }
                    last_space = line
                        .char_indices()
                        .rfind(|(_, c)| c.is_whitespace())
                        .map(|(at, c)| at + c.len_utf8());
                }
                line.push(c);
                line_width += glyph_width;
                if c.is_whitespace() {
                    last_space = Some(line.len());
                }
            }
            if paragraphs.peek().is_some() {
                line.push('\n');
            }
            lines.push(line);
        }
        lines
    }
}

fn fill(items: &mut Vec<Item>, rect: Rect, color: u32, alpha: f32) {
    if rect.width > 0.0 && rect.height > 0.0 {
        items.push(Item::Fill {
            path: scene::rect_path(rect),
            color,
            alpha,
        });
    }
}

fn rounded(rect: Rect, radius: f32) -> Vec<PathOp> {
    let r = radius.min(rect.width / 2.0).min(rect.height / 2.0);
    let k = 0.5522848 * r;
    let (x, y, right, bottom) = (rect.x, rect.y, rect.right(), rect.bottom());
    vec![
        PathOp::Move(x + r, y),
        PathOp::Line(right - r, y),
        PathOp::Cubic(right - r + k, y, right, y + r - k, right, y + r),
        PathOp::Line(right, bottom - r),
        PathOp::Cubic(
            right,
            bottom - r + k,
            right - r + k,
            bottom,
            right - r,
            bottom,
        ),
        PathOp::Line(x + r, bottom),
        PathOp::Cubic(x + r - k, bottom, x, bottom - r + k, x, bottom - r),
        PathOp::Line(x, y + r),
        PathOp::Cubic(x, y + r - k, x + r - k, y, x + r, y),
        PathOp::Close,
    ]
}

fn pin(items: &mut Vec<Item>, x: f32, y: f32, width: f32, id: u32, typeface: &mut Typesetter<'_>) {
    let outline = Rect::new(x - width / 2.0 - 0.5, y - 7.5, width + 1.0, 15.0);
    items.push(Item::Fill {
        path: rounded(outline, 7.5),
        color: 0xffffff,
        alpha: 1.0,
    });
    let inner = Rect::new(x - width / 2.0, y - 7.0, width, 14.0);
    items.push(Item::Fill {
        path: rounded(inner, 7.0),
        color: OPEN,
        alpha: 1.0,
    });
    let label = id.to_string();
    let label_width = typeface.width(&label, 8.0, true);
    typeface.text(
        items,
        &label,
        (x - label_width / 2.0, y + 2.7),
        8.0,
        true,
        0xffffff,
    );
}

fn draw_overlays(
    pages: &mut [Page],
    pins: &[Pin],
    typeface: &mut Typesetter<'_>,
) -> Result<(), String> {
    let mut grouped: HashMap<usize, Vec<&Pin>> = HashMap::new();
    for pin in pins {
        grouped.entry(pin.page).or_default().push(pin);
    }
    for (index, page) in pages.iter_mut().enumerate() {
        let Some(pins) = grouped.get(&(index + 1)) else {
            continue;
        };
        let mut items = Vec::new();
        for p in pins {
            if let Some(r) = p.bounds {
                fill(&mut items, r, OPEN, 0.06);
                let t: f32 = 0.75;
                fill(
                    &mut items,
                    Rect::new(r.x, r.y, r.width, t.min(r.height)),
                    OPEN,
                    0.55,
                );
                fill(
                    &mut items,
                    Rect::new(r.x, (r.bottom() - t).max(r.y), r.width, t.min(r.height)),
                    OPEN,
                    0.55,
                );
                fill(
                    &mut items,
                    Rect::new(r.x, r.y, t.min(r.width), r.height),
                    OPEN,
                    0.55,
                );
                fill(
                    &mut items,
                    Rect::new((r.right() - t).max(r.x), r.y, t.min(r.width), r.height),
                    OPEN,
                    0.55,
                );
            }
        }
        for p in pins {
            pin(&mut items, p.x, p.y, p.width, p.id, typeface);
        }
        if !items.is_empty() {
            annotation_export::overlay(page, items).map_err(str::to_string)?;
        }
    }
    Ok(())
}

fn push_descriptor(out: &mut String, note: &crate::notes::Note, page_count: usize) {
    if note.page == 0 || note.page > page_count {
        out.push_str("지금 문서에 없는 쪽");
        return;
    }
    let Some(target) = note.targets.first().filter(|_| !note.area) else {
        out.push_str("영역");
        return;
    };
    let start = out.len();
    out.push('"');
    let mut count = 0;
    'words: for (index, word) in target.text.split_whitespace().enumerate() {
        for c in (index > 0).then_some(' ').into_iter().chain(word.chars()) {
            if count == 40 {
                out.push('…');
                break 'words;
            }
            out.push(c);
            count += 1;
        }
    }
    if count == 0 {
        out.truncate(start);
        out.push_str(&target.name);
    } else {
        out.push('"');
    }
}

struct List<'a, 'b> {
    pages: Vec<Page>,
    width: f32,
    height: f32,
    y: f32,
    typeface: &'a mut Typesetter<'b>,
}

impl List<'_, '_> {
    fn page(&mut self) -> &mut Page {
        self.pages.last_mut().unwrap()
    }
    fn new_page(&mut self) {
        self.pages.push(Page {
            width: self.width,
            height: self.height,
            scale: 1.0,
            items: Vec::new(),
        });
        self.y = MARGIN;
    }
    fn add_text(&mut self, text: &str, x: f32, baseline: f32, size: f32, bold: bool, color: u32) {
        let items = &mut self.pages.last_mut().unwrap().items;
        self.typeface
            .text(items, text, (x, baseline), size, bold, color);
    }
    fn continuation(&mut self, id: u32) {
        self.new_page();
        self.add_text(
            &format!("{id}번 의견 이어서"),
            MARGIN,
            self.y + 9.0,
            9.0,
            false,
            MUTED,
        );
        self.y += 25.0;
    }
    fn body(&mut self, id: u32, lines: &[String]) {
        for line in lines {
            if self.y + LINE_HEIGHT > self.height - MARGIN {
                self.continuation(id);
            }
            self.add_text(line, MARGIN + 22.0, self.y + 12.0, 11.0, false, INK);
            self.y += LINE_HEIGHT;
        }
    }
    fn replacement(&mut self, id: u32, lines: &[String]) {
        if self.y + 31.0 + LINE_HEIGHT > self.height - MARGIN {
            self.continuation(id);
        }
        self.y += 8.0;
        self.add_text("바꿀 글", MARGIN + 22.0, self.y + 9.0, 9.0, true, MUTED);
        self.y += 12.0;
        let mut index = 0;
        while index < lines.len() {
            let available = ((self.height - MARGIN - self.y - 12.0) / LINE_HEIGHT).floor() as usize;
            if available == 0 {
                self.continuation(id);
                continue;
            }
            let end = (index + available).min(lines.len());
            let height = 12.0 + (end - index) as f32 * LINE_HEIGHT;
            let rect = Rect::new(
                MARGIN + 22.0,
                self.y,
                self.width - 2.0 * MARGIN - 22.0,
                height,
            );
            self.page().items.push(Item::Fill {
                path: rounded(rect, 3.0),
                color: LINE,
                alpha: 1.0,
            });
            let inside = Rect::new(
                rect.x + 0.5,
                rect.y + 0.5,
                rect.width - 1.0,
                rect.height - 1.0,
            );
            self.page().items.push(Item::Fill {
                path: rounded(inside, 2.5),
                color: BAR,
                alpha: 1.0,
            });
            let start_y = self.y + 6.0;
            for (offset, line) in lines[index..end].iter().enumerate() {
                self.add_text(
                    line,
                    MARGIN + 30.0,
                    start_y + offset as f32 * LINE_HEIGHT + 12.0,
                    11.0,
                    false,
                    INK,
                );
            }
            self.y += height;
            index = end;
            if index < lines.len() {
                self.continuation(id);
            }
        }
    }
}

pub fn pages(
    mut body: Vec<Page>,
    notes: &[Annotation<'_>],
    file_name: &str,
    date: &str,
    fonts: &mut FontBook,
) -> Result<Vec<Page>, String> {
    let Some(first) = body.first() else {
        return Err("문서에 쪽이 없어요".into());
    };
    let (width, height) = (first.width, first.height);
    if !width.is_finite() || !height.is_finite() || width < 180.0 || height < 220.0 {
        return Err("의견 목록을 놓을 공간이 없어요".into());
    }
    let sizes: Vec<_> = body.iter().map(|p| (p.width, p.height)).collect();
    let mut typeface = Typesetter::new(fonts)?;
    let pins = annotation_export::place_pins(notes, &sizes, |id| {
        typeface.width(&id.to_string(), 8.0, true)
    })
    .map_err(str::to_string)?;
    draw_overlays(&mut body, &pins, &mut typeface)?;
    let page_count = body.len();
    let mut list = List {
        pages: Vec::new(),
        width,
        height,
        y: MARGIN,
        typeface: &mut typeface,
    };
    list.new_page();
    list.add_text("의견 목록", MARGIN, list.y + 16.0, 16.0, true, INK);
    list.y += 22.0;
    let header = format!("「{file_name}」 · 의견 {}개 · {date}", notes.len());
    for line in list
        .typeface
        .wrap(&header, width - 2.0 * MARGIN, 9.5, false)
    {
        list.add_text(&line, MARGIN, list.y + 10.0, 9.5, false, MUTED);
        list.y += 13.0;
    }
    list.y += 18.0;
    let y = list.y;
    fill(
        &mut list.page().items,
        Rect::new(MARGIN, y, width - 2.0 * MARGIN, 0.5),
        LINE,
        1.0,
    );
    list.y += 12.5;
    for (index, entry) in notes.iter().enumerate() {
        let note = entry.note;
        let comment = list
            .typeface
            .wrap(&note.comment, width - 2.0 * MARGIN - 22.0, 11.0, false);
        let label_width = list.typeface.width(&note.id.to_string(), 8.0, true);
        let pin_width = annotation_export::pin_width(note.id, label_width);
        let head_x = MARGIN + pin_width + 8.0;
        let page_label = format!("{}쪽", note.page);
        let bold_width = list.typeface.width(&page_label, 10.5, true);
        let regular_width = list.typeface.width(&page_label, 10.5, false);
        let mut head = format!("{page_label} · ");
        push_descriptor(&mut head, note, page_count);
        let head_width = width - MARGIN - head_x - (bold_width - regular_width).max(0.0);
        if head_width < 16.0 {
            return Err("의견 제목을 놓을 공간이 없어요".into());
        }
        let head_lines = list.typeface.wrap(&head, head_width, 10.5, false);
        let need = head_lines.len() as f32 * 15.0 + 6.0 + comment.len().min(2) as f32 * LINE_HEIGHT;
        if need > height - 2.0 * MARGIN {
            return Err("의견 제목을 한 쪽에 놓을 수 없어요".into());
        }
        let separator = if index > 0 { 12.5 } else { 0.0 };
        if list.y + separator + need > height - MARGIN {
            list.new_page();
        } else if index > 0 {
            let y = list.y;
            fill(
                &mut list.page().items,
                Rect::new(MARGIN, y, width - 2.0 * MARGIN, 0.5),
                LINE,
                1.0,
            );
            list.y += 12.5;
        }
        let x = MARGIN + pin_width / 2.0;
        let y = list.y + 7.0;
        pin(
            &mut list.pages.last_mut().unwrap().items,
            x,
            y,
            pin_width,
            note.id,
            list.typeface,
        );
        for (line_index, line) in head_lines.into_iter().enumerate() {
            if line_index == 0 && line.starts_with(&page_label) {
                list.add_text(&page_label, head_x, list.y + 11.0, 10.5, true, INK);
                list.add_text(
                    &line[page_label.len()..],
                    head_x + bold_width,
                    list.y + 11.0,
                    10.5,
                    false,
                    MUTED,
                );
            } else {
                list.add_text(&line, head_x, list.y + 11.0, 10.5, false, MUTED);
            }
            list.y += 15.0;
        }
        list.y += 6.0;
        list.body(note.id, &comment);
        if let Some(replacement) = note.replacement.as_ref().filter(|s| !s.is_empty()) {
            let lines = list
                .typeface
                .wrap(replacement, width - 2.0 * MARGIN - 38.0, 11.0, false);
            list.replacement(note.id, &lines);
        }
        list.y += 12.0;
    }
    let total = list.pages.len();
    for index in 0..total {
        let footer = format!("의견 목록 {} / {total}", index + 1);
        let text_width = list.typeface.width(&footer, 8.5, false);
        list.typeface.text(
            &mut list.pages[index].items,
            &footer,
            ((width - text_width) / 2.0, height - 28.0),
            8.5,
            false,
            MUTED,
        );
    }
    body.extend(list.pages);
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::{Draft, NoteBook};
    use std::path::{Path, PathBuf};

    fn fonts() -> FontBook {
        FontBook::scan(&[PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../assets/fonts/LiberationSans-Regular.ttf")])
    }

    #[test]
    fn wraps_long_words_and_preserves_spaces_and_breaks() {
        let mut book = fonts();
        let mut t = Typesetter::new(&mut book).unwrap();
        let text = format!("a {}\n\n{}", "longword".repeat(45), "x".repeat(3000));
        let lines = t.wrap(&text, 120.0, 11.0, false);
        assert_eq!(lines.concat(), text);
        assert!(
            lines
                .iter()
                .all(|line| t.width(line.trim_end_matches('\n'), 11.0, false) <= 120.01)
        );
    }

    #[test]
    fn long_comment_spans_pages_without_changing_body_or_losing_text() {
        let mut fonts = fonts();
        let mut book = NoteBook::new(Path::new("input.hwpx"));
        let text = "x".repeat(3000);
        book.add(
            Draft {
                page: 1,
                area: true,
                bounds: Rect::new(20.0, 30.0, 40.0, 50.0),
                targets: vec![],
                comment: text.clone(),
                replacement: Some("replacement".repeat(100)),
            },
            String::new(),
            0,
        )
        .unwrap();
        let notes = annotation_export::prepare(&book, b"", &[(400.0, 400.0)], false).unwrap();
        let body = Page {
            width: 400.0,
            height: 400.0,
            scale: 1.0,
            items: vec![Item::Fill {
                path: scene::rect_path(Rect::new(1.0, 2.0, 3.0, 4.0)),
                color: 0,
                alpha: 1.0,
            }],
        };
        let pages = pages(
            vec![body],
            &notes,
            "input.hwp",
            "2026년 11월 24일",
            &mut fonts,
        )
        .unwrap();
        assert!(pages.len() > 3);
        assert!(matches!(pages[0].items[0], Item::Fill { color: 0, .. }));
        assert_eq!((pages[0].width, pages[0].height), (400.0, 400.0));
        let text_runs: String = pages[1..]
            .iter()
            .flat_map(|p| p.items.iter())
            .filter_map(|item| {
                if let Item::Glyphs(run) = item {
                    Some(run.text.as_str())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(text_runs.chars().filter(|c| *c == 'x').count(), text.len());
        assert!(text_runs.contains("이어서"));
        assert!(crate::pdf::write(pages, &mut fonts).is_ok());
    }
}

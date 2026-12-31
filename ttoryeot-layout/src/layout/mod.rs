mod block;
#[cfg(test)]
mod border_tests;
#[cfg(test)]
mod decor_tests;
mod incremental;
pub use incremental::ParagraphCache;
mod index;
mod object;
mod page_border;
mod para_border;
mod record;
#[cfg(test)]
mod regressions;
mod table;
pub(crate) mod text;

use crate::components::{Kind, PageComponents};
use crate::fonts::{FaceId, FontBook, GlyphInfo};
use crate::scene::{self, Item, PathOp};
use crate::subst::Rules;
use hwp_model::{
    Blob, Border, Bullet, CharPr, ColumnDef, Document, LineSeg, Note, Numbering, ParaPr, Paragraph,
    RunItem, Section, TabPr, line_ranges,
};
use para_border::PendingParaBorder;
use record::Flags;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use text::{Atom, Lang, Style};

pub(crate) fn pt(value: f64) -> f32 {
    (value / 100.0) as f32
}

pub(crate) fn mm(value: f64) -> f32 {
    (value * 72.0 / 25.4) as f32
}

fn body_height(page: &hwp_model::Page) -> f64 {
    page.height - page.margin_top - page.header - page.margin_bottom - page.footer
}

fn body_rect(page: &hwp_model::Page) -> scene::Rect {
    scene::Rect::new(
        pt(page.margin_left + page.gutter),
        pt(page.margin_top + page.header),
        pt(page.width - page.margin_left - page.margin_right - page.gutter).max(0.0),
        pt(body_height(page)).max(0.0),
    )
}

fn default_char_pr() -> &'static CharPr {
    static VALUE: OnceLock<CharPr> = OnceLock::new();
    VALUE.get_or_init(CharPr::default)
}

fn default_para_pr() -> &'static ParaPr {
    static VALUE: OnceLock<ParaPr> = OnceLock::new();
    VALUE.get_or_init(ParaPr::default)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ColumnTrack {
    pub slots: Vec<(f32, f32)>,
    pub dividers: Vec<f32>,
}

impl ColumnTrack {
    fn resolve(
        def: Option<&ColumnDef>,
        fallback_count: usize,
        fallback_gap: f32,
        body: scene::Rect,
        odd_page: bool,
    ) -> Self {
        let count = def
            .map_or(fallback_count, |def| def.count.max(1) as usize)
            .max(1);
        if count == 1 {
            return Self {
                slots: vec![(0.0, body.width)],
                dividers: Vec::new(),
            };
        }
        let spans = def
            .and_then(|def| uneven_spans(def, count, fallback_gap, body.width))
            .unwrap_or_else(|| {
                let gap = def.map_or(fallback_gap, |def| pt(def.gap).max(0.0));
                let width = ((body.width - gap * (count - 1) as f32) / count as f32).max(0.0);
                vec![(width, gap); count]
            });
        let mut slots = Vec::with_capacity(count);
        let mut dividers = Vec::with_capacity(count - 1);
        let mut offset = 0.0;
        for (index, (width, gap)) in spans.into_iter().enumerate() {
            slots.push((offset, width));
            if index + 1 < count {
                dividers.push(body.x + offset + width + gap / 2.0);
            }
            offset += width + gap;
        }
        if def.is_some_and(|def| match def.direction.as_str() {
            "RIGHT" => true,
            "MIRROR" => !odd_page,
            _ => false,
        }) {
            slots.reverse();
        }
        Self { slots, dividers }
    }

    fn is_uneven(&self) -> bool {
        self.slots
            .windows(2)
            .any(|pair| (pair[0].1 - pair[1].1).abs() > 0.01)
    }
}

fn uneven_spans(
    def: &ColumnDef,
    count: usize,
    fallback_gap: f32,
    body_width: f32,
) -> Option<Vec<(f32, f32)>> {
    if def.same_width || def.widths.len() != count {
        return None;
    }
    let widths: f64 = def.widths.iter().sum();
    let gaps = def
        .gaps
        .get(..count - 1)
        .filter(|gaps| gaps.iter().any(|&gap| gap > 0.0));
    if let Some(gaps) = gaps {
        let total = widths + gaps.iter().sum::<f64>();
        let scale = body_width / total as f32;
        return (total > 0.0).then(|| {
            def.widths
                .iter()
                .enumerate()
                .map(|(index, &width)| {
                    let gap = gaps.get(index).copied().unwrap_or(0.0);
                    (
                        (width as f32 * scale).max(0.0),
                        (gap as f32 * scale).max(0.0),
                    )
                })
                .collect()
        });
    }
    let gap = if def.gap > 0.0 {
        pt(def.gap)
    } else {
        fallback_gap
    };
    let available = (body_width - gap * (count - 1) as f32).max(0.0);
    (widths > 0.0).then(|| {
        def.widths
            .iter()
            .map(|&width| (available * (width / widths) as f32, gap))
            .collect()
    })
}

struct ColumnZone<'a> {
    page: usize,
    def: &'a ColumnDef,
    top: f32,
    bottom: f32,
}

fn first_column_run_height(para: &Paragraph) -> f64 {
    let mut prev = -1.0;
    let mut bottom = 0.0f64;
    for seg in &para.line_segs {
        if prev >= 0.0 && seg.vertpos < prev - 0.5 {
            break;
        }
        prev = seg.vertpos;
        bottom = bottom.max(seg.vertpos + seg.vertsize);
    }
    bottom
}

struct PageOut {
    width: f32,
    height: f32,
    section: usize,
    back: Vec<Item>,
    items: Vec<Item>,
    text: Vec<String>,
    decor: usize,
}

#[derive(Clone, Copy, Default)]
struct Hiding {
    header: bool,
    footer: bool,
    page_num: bool,
}

type HeaderEvent<'a> = (&'a str, &'a [Paragraph]);
struct FootnoteSpot<'a> {
    note: &'a Note,
    column: usize,
    x: f32,
    width: f32,
}
type Decoded = (Arc<scene::ImageData>, (u32, u32));
type FoundGlyph = Option<(FaceId, GlyphInfo)>;
pub(crate) type Grid = Arc<(Vec<f64>, Vec<f64>)>;

pub struct Layout {
    pub pages: Vec<scene::Page>,
    pub paragraphs: Vec<ParagraphSpan>,
    pub text: Vec<Vec<String>>,
    pub components: Vec<PageComponents>,
}

pub struct ParagraphSpan {
    pub section: usize,
    pub paragraph: usize,
    pub first_page: usize,
    pub last_page: usize,
}

pub(crate) struct Renderer<'a> {
    doc: &'a Document,
    fonts: &'a mut FontBook,
    rules: &'static Rules,
    char_prs: HashMap<i32, &'a CharPr>,
    para_prs: HashMap<i32, &'a ParaPr>,
    tab_prs: HashMap<i32, &'a TabPr>,
    border_fills: HashMap<i32, &'a hwp_model::BorderFill>,
    numberings: HashMap<i32, &'a Numbering>,
    bullets: HashMap<i32, &'a Bullet>,
    pages: Vec<PageOut>,
    paragraph_spans: Vec<ParagraphSpan>,
    records_text: bool,
    discards_items: bool,
    rec: record::Recorder,
    page: Option<usize>,
    behind: bool,
    cell_squeeze: bool,
    object_bottom: f64,
    object_top: f64,
    floats: Vec<scene::Rect>,
    column: usize,
    column_count: usize,
    columns: ColumnTrack,
    column_def: Option<&'a ColumnDef>,
    column_fallback: (usize, f32),
    para_border: Option<PendingParaBorder<'a>>,
    text_clip_bottom: Option<f32>,
    in_body: bool,
    total_pages: Option<usize>,
    saw_early_total: bool,
    lowest_early_total: usize,
    tab_interval: f32,
    page_hide: HashMap<usize, Hiding>,
    page_num_spec: HashMap<usize, (&'a str, &'a str, &'a str)>,
    page_new_num: BTreeMap<usize, i32>,
    page_headers: HashMap<usize, Vec<HeaderEvent<'a>>>,
    page_footers: HashMap<usize, Vec<HeaderEvent<'a>>>,
    page_footnotes: BTreeMap<usize, Vec<FootnoteSpot<'a>>>,
    placed_footnotes: HashSet<usize>,
    endnotes: Vec<&'a Note>,
    collected_endnotes: HashSet<usize>,
    styles: HashMap<(i32, bool), [Option<Style>; Lang::COUNT]>,
    last_style: Option<((i32, Lang, bool), Style)>,
    glyph_fallbacks: Option<Vec<FaceId>>,
    fallback_glyphs: HashMap<(Option<FaceId>, char), FoundGlyph>,
    metafile_glyphs: HashMap<char, FoundGlyph>,
    tab_stops: HashMap<(usize, u32), Arc<text::TabStops<'a>>>,
    bins: HashMap<&'a str, &'a Blob>,
    equations: crate::equation::EquationCache,
    cell_blocks: HashMap<(usize, u64, bool), block::Block<'a>>,
    images: HashMap<String, Option<Decoded>>,
    filtered_images: HashMap<(String, scene::ImageEffect), Arc<scene::ImageData>>,
    metafiles: HashMap<String, Option<Arc<hwp_model::metafile::Metafile>>>,
    grids: HashMap<usize, Grid>,
    table_indexes: HashMap<usize, Arc<index::TableIndex>>,
    shape_sizes: HashMap<(usize, bool), (f32, f32)>,
    current_note: Option<String>,
    para_bottom: f64,
    column_zones: Vec<ColumnZone<'a>>,
    active_zone: Option<usize>,
    zone_top: f64,
    zone_bottom: f64,
    stack_shift: f64,
    stacked_bottom: Option<f64>,
    #[cfg(test)]
    shaped_atoms: usize,
}

impl<'a> Renderer<'a> {
    pub(crate) fn new(doc: &'a Document, fonts: &'a mut FontBook) -> Self {
        fn index<T>(values: &[T], id: impl Fn(&T) -> i32) -> HashMap<i32, &T> {
            let mut map = HashMap::new();
            for value in values {
                map.entry(id(value)).or_insert(value);
            }
            map
        }
        Self {
            doc,
            fonts,
            rules: Rules::builtin(),
            char_prs: index(&doc.char_prs, |value| value.id),
            para_prs: index(&doc.para_prs, |value| value.id),
            tab_prs: index(&doc.tab_prs, |value| value.id),
            border_fills: index(&doc.border_fills, |value| value.id),
            numberings: index(&doc.numberings, |value| value.id),
            bullets: index(&doc.bullets, |value| value.id),
            pages: Vec::new(),
            paragraph_spans: Vec::new(),
            records_text: false,
            discards_items: false,
            rec: record::Recorder::default(),
            page: None,
            behind: false,
            cell_squeeze: false,
            object_bottom: 0.0,
            object_top: 0.0,
            floats: Vec::new(),
            column: 0,
            column_count: 1,
            columns: ColumnTrack::default(),
            column_def: None,
            column_fallback: (1, 0.0),
            para_border: None,
            text_clip_bottom: None,
            in_body: false,
            total_pages: None,
            saw_early_total: false,
            lowest_early_total: usize::MAX,
            tab_interval: 40.0,
            page_hide: HashMap::new(),
            page_num_spec: HashMap::new(),
            page_new_num: BTreeMap::new(),
            page_headers: HashMap::new(),
            page_footers: HashMap::new(),
            page_footnotes: BTreeMap::new(),
            placed_footnotes: HashSet::new(),
            endnotes: Vec::new(),
            collected_endnotes: HashSet::new(),
            styles: HashMap::new(),
            last_style: None,
            glyph_fallbacks: None,
            fallback_glyphs: HashMap::new(),
            metafile_glyphs: HashMap::new(),
            tab_stops: HashMap::new(),
            bins: {
                let mut bins = HashMap::new();
                for blob in &doc.bins {
                    bins.entry(blob.id.as_str()).or_insert(blob);
                }
                bins
            },
            equations: Default::default(),
            cell_blocks: HashMap::new(),
            images: HashMap::new(),
            filtered_images: HashMap::new(),
            metafiles: HashMap::new(),
            grids: HashMap::new(),
            table_indexes: HashMap::new(),
            shape_sizes: HashMap::new(),
            current_note: None,
            para_bottom: 0.0,
            column_zones: Vec::new(),
            active_zone: None,
            zone_top: 0.0,
            zone_bottom: 0.0,
            stack_shift: 0.0,
            stacked_bottom: None,
            #[cfg(test)]
            shaped_atoms: 0,
        }
    }

    fn char_pr(&self, id: i32) -> &'a CharPr {
        self.char_prs.get(&id).copied().unwrap_or(default_char_pr())
    }

    fn para_pr(&self, id: i32) -> &'a ParaPr {
        self.para_prs.get(&id).copied().unwrap_or(default_para_pr())
    }

    pub(crate) fn recording_text(mut self) -> Self {
        self.records_text = true;
        self
    }

    pub(crate) fn recording_components(mut self) -> Self {
        self.rec.on = true;
        self
    }

    pub(crate) fn discarding_items(mut self) -> Self {
        self.discards_items = true;
        self
    }

    fn needs_total_pass(&self) -> bool {
        self.total_pages.is_none()
            && self.saw_early_total
            && self.lowest_early_total != self.pages.len()
    }

    pub(crate) fn layout(mut self) -> Layout {
        self.total_pages = None;
        self.saw_early_total = false;
        self.lowest_early_total = usize::MAX;
        self.layout_pass(None);
        if self.needs_total_pass() {
            self.total_pages = Some(self.pages.len());
            self.layout_pass(None);
        }
        self.finish_layout()
    }

    fn finish_layout(mut self) -> Layout {
        let sections = &self.doc.sections;
        let track_changes = self.doc.track_changes;
        let scales: Vec<f32> = self
            .pages
            .iter()
            .map(|page| {
                sections.get(page.section).map_or(1.0, |section| {
                    page_scale(track_changes, page.width, section)
                })
            })
            .collect();
        let components = self.rec.finish(&scales);
        let mut text = Vec::with_capacity(self.pages.len());
        let pages = self
            .pages
            .into_iter()
            .zip(scales)
            .map(|(page, scale)| {
                text.push(page.text);
                let items = if page.back.is_empty() {
                    page.items
                } else {
                    let mut items = page.back;
                    items.extend(page.items);
                    items
                };
                scene::Page {
                    width: page.width,
                    height: page.height,
                    scale,
                    items,
                }
            })
            .collect();
        Layout {
            pages,
            paragraphs: self.paragraph_spans,
            text,
            components,
        }
    }

    fn set_tab_interval(&mut self, section: &Section) {
        self.tab_interval = if section.tab_stop.is_finite() && section.tab_stop > 0.0 {
            pt(section.tab_stop)
        } else {
            40.0
        };
    }

    fn layout_pass(&mut self, mut cache: Option<&mut ParagraphCache>) {
        self.pages.clear();
        self.rec.reset();
        self.paragraph_spans.clear();
        self.page = None;
        self.object_bottom = 0.0;
        self.object_top = 0.0;
        self.stack_shift = 0.0;
        self.stacked_bottom = None;
        self.page_hide.clear();
        self.page_num_spec.clear();
        self.page_new_num.clear();
        self.page_headers.clear();
        self.page_footers.clear();
        self.page_footnotes.clear();
        self.placed_footnotes.clear();
        self.endnotes.clear();
        self.collected_endnotes.clear();
        self.shape_sizes.clear();
        self.column_zones.clear();
        self.active_zone = None;
        self.zone_top = 0.0;
        self.zone_bottom = 0.0;
        self.cell_blocks.clear();
        self.in_body = true;
        self.para_border = None;
        let doc = self.doc;
        for (index, section) in doc.sections.iter().enumerate() {
            self.set_tab_interval(section);
            let page = &section.page;
            let body = body_rect(page);
            let origin = (body.x, body.y);
            let fallback_count = section.columns.max(1) as usize;
            let fallback_gap = if fallback_count > 1 {
                pt(section.column_gap)
            } else {
                0.0
            };
            self.column_fallback = (fallback_count, fallback_gap);
            self.column_def = section
                .paragraphs
                .first()
                .and_then(|para| para.columns.as_ref());
            self.column = 0;
            self.new_page(section, index);
            let first_page = self.pages.len() - 1;
            self.object_bottom = 0.0;
            self.object_top = 0.0;
            self.stack_shift = 0.0;
            self.stacked_bottom = None;
            let mut last_vert = -1.0;
            self.para_bottom = 0.0;
            let mut after_flowed = false;
            for (paragraph, para) in section.paragraphs.iter().enumerate() {
                if after_flowed && !para.line_segs.is_empty() {
                    self.stacked_bottom = Some(self.para_bottom + self.stack_shift);
                }
                after_flowed = para.line_segs.is_empty();
                if paragraph > 0
                    && let Some(def) = para.columns.as_ref()
                {
                    self.flush_para_border();
                    let pp = self.para_pr(para.para_pr_id);
                    let body_h = body_height(&section.page);
                    let first_run = first_column_run_height(para);
                    let next_top = self.zone_top + self.zone_bottom;
                    let needs_page = (para.page_break || pp.page_break_before)
                        || (self.zone_bottom > 0.0
                            && (next_top + first_run > body_h + 0.5
                                || (first_run == 0.0 && next_top >= body_h - 0.5)));
                    self.column_def = Some(def);
                    self.column = 0;
                    if needs_page {
                        self.new_page(section, index);
                    } else {
                        self.zone_top = next_top;
                        self.zone_bottom = 0.0;
                        self.active_zone = None;
                        self.resolve_columns(section);
                    }
                    last_vert = -1.0;
                    self.para_bottom = 0.0;
                    self.object_bottom = 0.0;
                    self.object_top = 0.0;
                    self.stack_shift = 0.0;
                    self.stacked_bottom = None;
                }
                let start = self.pages.len() - 1;
                let drawn = self.drawn_items(start);
                if let Some(cache) = cache.as_deref_mut() {
                    self.layout_cached_paragraph(
                        cache,
                        (index, paragraph),
                        para,
                        origin,
                        section,
                        &mut last_vert,
                    );
                } else {
                    self.layout_paragraph(
                        para,
                        origin,
                        self.col_width(self.column),
                        section,
                        &mut last_vert,
                    );
                }
                let last_page = self.pages.len() - 1;
                let moved = last_page > start && self.drawn_items(start) == drawn;
                self.paragraph_spans.push(ParagraphSpan {
                    section: index,
                    paragraph,
                    first_page: start + usize::from(moved),
                    last_page,
                });
            }
            self.flush_para_border();
            if index + 1 == doc.sections.len() {
                self.layout_endnotes(origin, section, &mut last_vert);
                self.flush_para_border();
            }
            self.draw_column_lines(first_page, body);
            self.column_count = 1;
            self.column = 0;
            self.columns = ColumnTrack::default();
            self.column_def = None;
        }
        self.in_body = false;
        if self.needs_total_pass() {
            return;
        }
        self.draw_footnotes();
        self.draw_page_furniture();
    }

    fn layout_endnotes(&mut self, origin: (f32, f32), section: &'a Section, last_vert: &mut f64) {
        let mut next = 0;
        while let Some(&note) = self.endnotes.get(next) {
            next += 1;
            self.numbered(note, |renderer| {
                for para in &note.paragraphs {
                    if !para.line_segs.is_empty() {
                        renderer.stacked_bottom = Some(renderer.para_bottom + renderer.stack_shift);
                    }
                    renderer.layout_paragraph(
                        para,
                        origin,
                        renderer.col_width(renderer.column),
                        section,
                        last_vert,
                    );
                }
            });
        }
    }

    fn numbered<T>(&mut self, note: &Note, run: impl FnOnce(&mut Self) -> T) -> T {
        let saved = self.current_note.replace(text::note_number_text(note));
        let out = run(self);
        self.current_note = saved;
        out
    }

    fn page_number(&self, page: usize) -> i64 {
        self.page_new_num
            .range(..=page)
            .next_back()
            .map_or(page as i64 + 1, |(&at, &number)| {
                i64::from(number).saturating_add((page - at) as i64)
            })
    }

    fn drawn_items(&self, page: usize) -> usize {
        let page = &self.pages[page];
        page.back.len() + page.items.len() - page.decor
    }

    fn new_page(&mut self, section: &Section, index: usize) {
        self.flush_para_border();
        self.pages.push(PageOut {
            width: pt(section.page.width),
            height: pt(section.page.height),
            section: index,
            back: Vec::new(),
            items: Vec::new(),
            text: Vec::new(),
            decor: 0,
        });
        let index = self.pages.len() - 1;
        self.page = Some(index);
        self.floats.clear();
        self.zone_top = 0.0;
        self.zone_bottom = 0.0;
        self.active_zone = None;
        self.resolve_columns(section);
        let out = &self.pages[index];
        self.rec
            .new_page(index, out.width, out.height, body_rect(&section.page));
    }

    fn column_track(&self, section: &Section, page: usize) -> ColumnTrack {
        let (count, gap) = self.column_fallback;
        ColumnTrack::resolve(
            self.column_def,
            count,
            gap,
            body_rect(&section.page),
            self.page_number(page).rem_euclid(2) == 1,
        )
    }

    fn resolve_columns(&mut self, section: &Section) {
        let Some(page) = self.page else {
            return;
        };
        self.columns = self.column_track(section, page);
        self.column_count = self.columns.slots.len();
        if self.column >= self.column_count {
            self.column = 0;
        }
    }

    fn col_offset(&self, col: usize) -> f32 {
        self.columns.slots.get(col).map_or(0.0, |slot| slot.0)
    }

    fn col_width(&self, col: usize) -> f32 {
        self.columns.slots.get(col).map_or(0.0, |slot| slot.1)
    }

    fn col_dividers(&self) -> &[f32] {
        &self.columns.dividers
    }

    fn next_column(&mut self, section: &Section, same_page: bool) {
        self.flush_para_border();
        if same_page && self.column + 1 < self.column_count {
            self.column += 1;
        } else {
            let index = self.page.map_or(0, |page| self.pages[page].section);
            self.new_page(section, index);
            self.column = 0;
        }
        self.object_bottom = 0.0;
        self.object_top = 0.0;
        self.stack_shift = 0.0;
        self.stacked_bottom = None;
    }

    fn record_text(&mut self, line: String) {
        if let Some(page) = self.page.and_then(|index| self.pages.get_mut(index)) {
            page.text.push(line);
        }
    }

    fn add(&mut self, item: Item) {
        let behind = self.behind;
        if let Some(page) = self.page {
            self.rec.observe(&item);
            self.rec.paint(page, &item);
        }
        if self.discards_items {
            return;
        }
        if let Some(page) = self.page.and_then(|index| self.pages.get_mut(index)) {
            if behind {
                page.back.push(item);
            } else {
                page.items.push(item);
            }
        }
    }

    fn fill(&mut self, rect: scene::Rect, color: u32, alpha: f32) {
        if rect.width > 0.0 && rect.height > 0.0 {
            self.add(Item::Fill {
                path: scene::rect_path(rect),
                color,
                alpha,
            });
        }
    }

    fn gradient_fill(
        &mut self,
        rect: scene::Rect,
        fallback: Option<u32>,
        gradient: &hwp_model::Gradient,
    ) {
        let steps = usize::try_from(gradient.step).unwrap_or(0);
        if gradient.kind == "LINEAR" && gradient.angle == 0.0 && gradient.colors.len() >= 2 {
            self.linear_fill(rect, gradient);
            return;
        }
        if gradient.kind != "RADIAL" || steps < 2 || gradient.colors.len() < 2 {
            if let Some(color) = fallback {
                self.fill(rect, color, 1.0);
            }
            return;
        }
        if rect.width <= 0.0 || rect.height <= 0.0 {
            return;
        }
        let cx = rect.x + rect.width * gradient.center_x as f32 / 100.0;
        let cy = rect.y + rect.height * gradient.center_y as f32 / 100.0;
        let radius = [rect.x, rect.right()]
            .iter()
            .map(|x| (x - cx).abs())
            .chain([rect.y, rect.bottom()].iter().map(|y| (y - cy).abs()))
            .fold(0.0f32, f32::max);
        self.add(Item::Clip(rect));
        for ring in 0..steps {
            let r = radius * (steps - ring) as f32 / steps as f32;
            let t = (steps - 1 - ring) as f32 / (steps - 1) as f32;
            let color = gradient_color(&gradient.colors, t);
            self.add(Item::Fill {
                path: text::ellipse(scene::Rect::new(cx - r, cy - r, 2.0 * r, 2.0 * r)),
                color,
                alpha: 1.0,
            });
        }
        self.add(Item::Pop);
    }

    fn linear_fill(&mut self, rect: scene::Rect, gradient: &hwp_model::Gradient) {
        if rect.width <= 0.0 || rect.height <= 0.0 {
            return;
        }
        let stops = linear_stops(&gradient.colors, gradient.step_center as f32 / 100.0);
        let x = rect.x + rect.width / 2.0;
        self.add(Item::LinearFill {
            rect,
            from: (x, rect.y),
            to: (x, rect.bottom()),
            stops,
        });
    }

    fn line(&mut self, from: (f32, f32), to: (f32, f32), width: f32, color: u32, dash: Vec<f32>) {
        if width <= 0.0 {
            return;
        }
        self.add(Item::Stroke {
            path: vec![PathOp::Move(from.0, from.1), PathOp::Line(to.0, to.1)],
            stroke: scene::Stroke { width, color, dash },
        });
    }

    fn extend_columns(&mut self, top: f32, bottom: f32) {
        if self.column_count < 2 || !self.in_body {
            return;
        }
        let (Some(page), Some(def)) = (self.page, self.column_def) else {
            return;
        };
        if let Some(index) = self.active_zone
            && let Some(zone) = self.column_zones.get_mut(index)
            && zone.page == page
            && std::ptr::eq(zone.def, def)
        {
            zone.top = zone.top.min(top);
            zone.bottom = zone.bottom.max(bottom);
        } else {
            self.active_zone = Some(self.column_zones.len());
            self.column_zones.push(ColumnZone {
                page,
                def,
                top,
                bottom,
            });
        }
    }

    fn draw_column_lines(&mut self, first_page: usize, body: scene::Rect) {
        let (count, gap) = self.column_fallback;
        let zones: Vec<(usize, &'a ColumnDef, f32, f32)> = self
            .column_zones
            .iter()
            .filter(|zone| zone.page >= first_page && zone.def.count > 1)
            .map(|zone| (zone.page, zone.def, zone.top, zone.bottom))
            .collect();
        if zones.is_empty() {
            return;
        }
        let page = self.page;
        for (index, columns, top, bottom) in zones {
            let border = Border {
                border_type: match columns.line_type.as_str() {
                    "DOT" => "DASH".to_string(),
                    other => other.to_string(),
                },
                width: columns.line_width,
                color: columns.line_color,
            };
            let odd = self.page_number(index).rem_euclid(2) == 1;
            self.page = Some(index);
            for x in ColumnTrack::resolve(Some(columns), count, gap, body, odd).dividers {
                self.border_line(&border, (x, top), (x, bottom));
            }
        }
        self.page = page;
    }

    fn page_count(&self) -> usize {
        self.pages.len()
    }

    fn draw_page_furniture(&mut self) {
        let doc = self.doc;
        let mut current_page_num: Option<(&'a str, &'a str, &'a str)> = None;
        let mut running_headers: Vec<HeaderEvent<'a>> = Vec::new();
        let mut running_footers: Vec<HeaderEvent<'a>> = Vec::new();
        let mut running_section = None;
        let mut has_header_controls = false;
        let mut has_footer_controls = false;
        let mut nested_header_applies = None;
        let mut nested_footer_applies = None;
        for index in 0..self.pages.len() {
            let section_index = self.pages[index].section;
            let section = &doc.sections[section_index];
            if running_section != Some(section_index) {
                self.set_tab_interval(section);
                running_headers.clear();
                running_footers.clear();
                running_section = Some(section_index);
                has_header_controls =
                    section_has(section, |item| matches!(item, RunItem::Header { .. }));
                has_footer_controls =
                    section_has(section, |item| matches!(item, RunItem::Footer { .. }));
                nested_header_applies = first_applies(&section.paragraphs, true);
                nested_footer_applies = first_applies(&section.paragraphs, false);
            }
            running_headers.extend(self.page_headers.get(&index).into_iter().flatten().copied());
            running_footers.extend(self.page_footers.get(&index).into_iter().flatten().copied());
            let saved = self.page;
            self.page = Some(index);
            let number = self.page_number(index);
            if let Some(spec) = self.page_num_spec.get(&index) {
                current_page_num = Some(*spec);
            }
            let hide = self.page_hide.get(&index).copied().unwrap_or_default();
            let odd = number.rem_euclid(2) == 1;
            let pick = |defs: &[HeaderEvent<'a>]| -> Option<&'a [Paragraph]> {
                defs.iter().rev().find_map(|(kind, paragraphs)| {
                    (*kind == "BOTH" || (*kind == "ODD" && odd) || (*kind == "EVEN" && !odd))
                        .then_some(*paragraphs)
                })
            };
            let fallback = |applies: Option<&str>, paragraphs: &'a [Paragraph]| match applies {
                Some("ODD") if !odd => None,
                Some("EVEN") if odd => None,
                _ => Some(paragraphs),
            };
            let headers = if has_header_controls {
                pick(&running_headers)
            } else {
                fallback(nested_header_applies, &section.header)
            };
            let footers = if has_footer_controls {
                pick(&running_footers)
            } else {
                fallback(nested_footer_applies, &section.footer)
            };
            let page = &section.page;
            let body = body_rect(page);
            let (left, width) = (body.x, body.width);
            let body_back = self.pages[index].back.len();
            self.draw_page_border(section, odd);
            if let Some(master) = page_variant(&section.master_pages, odd, |master| &master.applies)
            {
                self.rec.begin(
                    Kind::MasterPage,
                    "바탕쪽",
                    "",
                    Flags {
                        behind: true,
                        ..Flags::default()
                    },
                );
                self.rec_extend(body);
                let items = self.pages[index].items.len();
                let block = self.measure_block(&master.paragraphs, f64::from(width) * 100.0, &[]);
                self.draw_block(&master.paragraphs, &block, (left, body.y), width, section);
                let out = &mut self.pages[index];
                out.back.extend(out.items.drain(items..));
                self.rec.end();
            }
            self.pages[index].back.rotate_left(body_back);
            if let Some(headers) = headers {
                self.rec.begin(
                    Kind::Header,
                    "머리말",
                    "",
                    Flags {
                        hidden: hide.header,
                        ..Flags::default()
                    },
                );
                self.rec_extend(scene::Rect::new(
                    left,
                    pt(page.margin_top),
                    width,
                    pt(page.header),
                ));
                if !hide.header {
                    let block = self.measure_block(headers, f64::from(width) * 100.0, &[]);
                    self.draw_block(headers, &block, (left, pt(page.margin_top)), width, section);
                }
                self.rec.end();
            }
            if let Some(footers) = footers {
                let room = pt(page.footer);
                let area_top = pt(page.height - page.margin_bottom) - room;
                self.rec.begin(
                    Kind::Footer,
                    "꼬리말",
                    "",
                    Flags {
                        hidden: hide.footer,
                        ..Flags::default()
                    },
                );
                self.rec_extend(scene::Rect::new(left, area_top, width, room));
                if !hide.footer {
                    let block = self.measure_block(footers, f64::from(width) * 100.0, &[]);
                    let content = self.footer_height(footers, &block, section, left, width);
                    let top = area_top + (room - content).max(0.0);
                    self.draw_block(footers, &block, (left, top), width, section);
                }
                self.rec.end();
            }
            if let Some(spec) = current_page_num {
                self.draw_page_number(spec, number, section, !hide.page_num);
            }
            self.page = saved;
        }
    }

    fn draw_page_number(
        &mut self,
        (pos, format, side): (&str, &str, &str),
        number: i64,
        section: &Section,
        visible: bool,
    ) {
        if pos == "NONE" {
            return;
        }
        let digits = hwp_model::num::format_number(number, format);
        let content = if side.is_empty() {
            digits
        } else {
            format!("{side} {digits} {side}")
        };
        let page = &section.page;
        let char_pr = self
            .doc
            .styles
            .iter()
            .find(|style| style.eng_name == "Page Number")
            .map_or(0, |style| style.char_pr_id);
        let height = pt(self.char_pr(char_pr).height);
        let atoms: Vec<Atom<'a>> = content.chars().map(|ch| Atom::plain(ch, char_pr)).collect();
        let line = self.shape(&atoms, None, text::Advances::Exact);
        let natural = line.width;
        let baseline = if pos.starts_with("TOP") {
            pt(page.margin_top) + height * 0.8
        } else {
            pt(page.height - page.margin_bottom) - line.descent()
        };
        let body = body_rect(page);
        let (left, width) = (body.x, body.width);
        let x = if pos.ends_with("RIGHT") {
            left + width - natural
        } else if pos.ends_with("CENTER") {
            left + (width - natural) / 2.0
        } else {
            left
        };
        self.rec.begin(
            Kind::PageNumber,
            "쪽 번호",
            &record::snippet(&content),
            Flags {
                hidden: !visible,
                ..Flags::default()
            },
        );
        self.rec_extend(scene::Rect::new(
            x,
            baseline - height * 0.8,
            natural,
            height,
        ));
        if visible {
            self.emit(&line, x, baseline, pt(page.width));
        }
        self.rec.end();
    }

    fn record_footnote(&mut self, note: &'a Note, section: &Section) {
        let Some(page) = self.page else {
            return;
        };
        if !self
            .placed_footnotes
            .insert(std::ptr::from_ref(note) as usize)
        {
            return;
        }
        let body = body_rect(&section.page);
        let spot = FootnoteSpot {
            note,
            column: self.column,
            x: body.x + self.col_offset(self.column),
            width: if self.col_width(self.column) > 0.0 {
                self.col_width(self.column)
            } else {
                body.width
            },
        };
        self.page_footnotes.entry(page).or_default().push(spot);
    }

    fn footnote_height(&mut self, note: &'a Note, width: f32) -> f32 {
        self.numbered(note, |renderer| {
            renderer
                .measure_block(&note.paragraphs, f64::from(width) * 100.0, &[])
                .bottom()
                .map_or(10.0, pt)
        })
    }

    fn footnote_reserve(&mut self, notes: &[&'a Note], section: &Section, width: f32) -> f64 {
        if notes.is_empty() {
            return 0.0;
        }
        let shape = &section.footnote_shape;
        let heights: f32 = notes
            .iter()
            .map(|note| self.footnote_height(note, width))
            .sum();
        f64::from(heights) * 100.0
            + shape.between_notes * (notes.len() - 1) as f64
            + shape.above_line
            + shape.below_line
            + f64::from(2.0 * mm(shape.line_width)) * 100.0
    }

    fn draw_footnotes(&mut self) {
        let saved = self.page;
        let doc = self.doc;
        let notes: Vec<(usize, Vec<FootnoteSpot<'a>>)> = std::mem::take(&mut self.page_footnotes)
            .into_iter()
            .collect();
        for (index, list) in &notes {
            self.page = Some(*index);
            let section = &doc.sections[self.pages[*index].section];
            self.set_tab_interval(section);
            let shape = &section.footnote_shape;
            let page = &section.page;
            let bottom = pt(page.height - page.margin_bottom - page.footer);
            let mut columns: BTreeMap<usize, Vec<&FootnoteSpot<'a>>> = BTreeMap::new();
            for spot in list {
                columns.entry(spot.column).or_default().push(spot);
            }
            for in_column in columns.into_values() {
                let &FootnoteSpot {
                    x: column_x, width, ..
                } = in_column[0];
                let heights: Vec<f32> = in_column
                    .iter()
                    .map(|spot| self.footnote_height(spot.note, spot.width))
                    .collect();
                let between = pt(shape.between_notes);
                let mut y = bottom
                    - heights.iter().sum::<f32>()
                    - between * in_column.len().saturating_sub(1) as f32;
                let length = footnote_line_length(shape.line_length, width);
                if shape.line_type != 0 && length > 0.0 {
                    let line_y = y - pt(shape.below_line) - 2.0 * mm(shape.line_width);
                    let border = Border {
                        border_type: footnote_line_kind(shape.line_type).to_string(),
                        width: shape.line_width,
                        color: shape.line_color,
                    };
                    self.border_line(&border, (column_x, line_y), (column_x + length, line_y));
                }
                for (&&FootnoteSpot { note, .. }, height) in in_column.iter().zip(&heights) {
                    self.numbered(note, |renderer| {
                        renderer.rec.begin(
                            Kind::Footnote,
                            "각주",
                            &record::snippet(&text::note_number_text(note)),
                            Flags::default(),
                        );
                        let block =
                            renderer.measure_block(&note.paragraphs, f64::from(width) * 100.0, &[]);
                        renderer.draw_block(
                            &note.paragraphs,
                            &block,
                            (column_x, y),
                            width,
                            section,
                        );
                        renderer.rec.end();
                    });
                    y += height + between;
                }
            }
        }
        self.page = saved;
    }

    fn layout_paragraph(
        &mut self,
        para: &'a Paragraph,
        origin: (f32, f32),
        avail_width: f32,
        section: &'a Section,
        last_vert: &mut f64,
    ) {
        self.recorded(para, |renderer| {
            renderer.paragraph_lines(para, origin, avail_width, section, last_vert);
        });
    }

    fn paragraph_lines(
        &mut self,
        para: &'a Paragraph,
        origin: (f32, f32),
        avail_width: f32,
        section: &'a Section,
        last_vert: &mut f64,
    ) {
        if para.line_segs.is_empty() {
            let pp = self.para_pr(para.para_pr_id);
            let forced_page = (para.page_break || pp.page_break_before) && *last_vert >= 0.0;
            let fresh = forced_page || (para.column_break && *last_vert >= 0.0);
            let start = if fresh { 0.0 } else { self.para_bottom };
            let uneven = self.column_count > 1 && self.columns.is_uneven();
            let body_height = body_height(&section.page);
            let mut zone_height = (body_height - self.zone_top).max(0.0);
            let mut page = self.page.unwrap_or(0);
            let mut column = self.column;
            let mut width = avail_width;
            if fresh {
                column = if !forced_page && column + 1 < self.column_count {
                    column + 1
                } else {
                    page += 1;
                    zone_height = body_height;
                    0
                };
                if uneven {
                    width = self
                        .column_track(section, page)
                        .slots
                        .get(column)
                        .map_or(width, |slot| slot.1);
                }
            }
            let stream = self.atoms(para);
            let mut segs =
                self.flow_atoms(para, &stream, f64::from(width) * 100.0, start + pp.prev, 0);
            let mut notes: Vec<&'a Note> = self
                .page
                .filter(|_| !fresh)
                .and_then(|page| self.page_footnotes.get(&page))
                .into_iter()
                .flatten()
                .filter(|spot| spot.column == self.column)
                .map(|spot| spot.note)
                .collect();
            let mut offset = 0.0;
            let mut index = 0;
            while let Some(seg) = segs.get(index) {
                let from = usize::try_from(seg.textpos).unwrap_or(0).min(stream.len());
                let to = segs.get(index + 1).map_or(stream.len(), |next| {
                    usize::try_from(next.textpos)
                        .unwrap_or(0)
                        .clamp(from, stream.len())
                });
                let line_notes: Vec<&'a Note> = stream[from..to]
                    .iter()
                    .filter_map(|atom| atom.note.filter(|note| !note.endnote))
                    .collect();
                let mut with_line = notes.clone();
                with_line.extend(line_notes.iter().copied());
                let reserve = self.footnote_reserve(&with_line, section, width);
                let total_segs = segs.len();
                let seg = &mut segs[index];
                seg.vertpos -= offset;
                let need = if index + 1 < total_segs {
                    seg.vertsize + seg.spacing
                } else {
                    seg.vertsize
                };
                let has_splittable_table = stream[from..to].iter().any(|atom| {
                    matches!(
                        atom.object,
                        Some(RunItem::Table(table))
                            if !atom.filler
                                && table.pos.treat_as_char
                                && table.page_break_mode != "NONE"
                                && table.rows > 1
                    )
                });
                if !has_splittable_table
                    && seg.vertpos > 0.0
                    && seg.vertpos + need > zone_height - reserve
                {
                    notes.clear();
                    let vertpos = seg.vertpos + offset;
                    column = if column + 1 < self.column_count {
                        column + 1
                    } else {
                        page += 1;
                        zone_height = body_height;
                        0
                    };
                    let next_width = if uneven {
                        self.column_track(section, page)
                            .slots
                            .get(column)
                            .map_or(width, |slot| slot.1)
                    } else {
                        width
                    };
                    if (next_width - width).abs() > 0.01 {
                        width = next_width;
                        segs.truncate(index);
                        let rest = f64::from(width) * 100.0;
                        segs.extend(self.flow_atoms(para, &stream, rest, 0.0, from));
                        offset = 0.0;
                        continue;
                    }
                    offset = vertpos;
                    seg.vertpos = 0.0;
                }
                notes.extend(line_notes);
                index += 1;
            }
            self.layout_stream(
                para,
                stream,
                &segs,
                true,
                origin,
                avail_width,
                section,
                true,
                last_vert,
                None,
            );
        } else {
            let segs = self.resolve_segs(para, f64::from(avail_width) * 100.0, 0.0);
            self.layout_lines(
                para,
                &segs,
                true,
                origin,
                avail_width,
                section,
                true,
                last_vert,
                None,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn layout_lines(
        &mut self,
        para: &'a Paragraph,
        segs: &[LineSeg],
        stored: bool,
        origin: (f32, f32),
        avail_width: f32,
        section: &'a Section,
        breakable: bool,
        last_vert: &mut f64,
        lines: Option<&BTreeSet<usize>>,
    ) {
        let stream = self.atoms(para);
        self.layout_stream(
            para,
            stream,
            segs,
            stored,
            origin,
            avail_width,
            section,
            breakable,
            last_vert,
            lines,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn layout_stream(
        &mut self,
        para: &'a Paragraph,
        stream: Vec<Atom<'a>>,
        segs: &[LineSeg],
        stored: bool,
        origin: (f32, f32),
        avail_width: f32,
        section: &'a Section,
        breakable: bool,
        last_vert: &mut f64,
        lines: Option<&BTreeSet<usize>>,
    ) {
        let pp = self.para_pr(para.para_pr_id);
        let border = self.visible_fill(pp.border_fill_id_ref);
        if border.is_none() {
            self.flush_para_border();
        }
        if segs.is_empty() {
            return;
        }
        let mut bordered_at = None;
        let ranges = line_ranges(segs, stream.len());
        let para_start = if breakable {
            self.para_bottom
        } else {
            last_vert.max(0.0)
        };
        let page = &section.page;
        let body_height = body_height(page);
        let body_bottom = origin.1 + pt(body_height);
        let has_objects = stream.iter().any(|atom| atom.object.is_some());
        let has_events = has_objects || stream.iter().any(|atom| atom.note.is_some());
        let mut anchored_seen = HashSet::new();
        let mut fragment_top: Option<f32> = None;
        let mut moved_on = false;
        let mut split_moved = false;
        let mut wrap_bottom = 0.0f64;
        let first_char_pr = stream
            .iter()
            .find(|atom| !atom.filler)
            .map(|atom| atom.char_pr)
            .or_else(|| para.runs.first().map(|run| run.char_pr_id))
            .unwrap_or(0);
        let head = if pp.heading_type == "NONE" {
            None
        } else {
            self.paragraph_head(para, pp, first_char_pr)
        };
        let tab_pr = self.tab_prs.get(&pp.tab_pr_id_ref).copied();
        let mut line_end: Option<f64> = None;
        for (li, seg) in segs.iter().enumerate() {
            if lines.is_some_and(|lines| !lines.contains(&li)) {
                continue;
            }
            let stacking = breakable && (self.stack_shift != 0.0 || self.stacked_bottom.is_some());
            let back_up = stored
                && !stacking
                && (seg.vertpos < *last_vert - 0.5
                    || (seg.vertpos + 0.5 < self.object_bottom
                        && seg.vertpos <= self.object_top + 0.5));
            let forced_page =
                li == 0 && (para.page_break || pp.page_break_before) && *last_vert >= 0.0;
            let forced_column = li == 0 && para.column_break && *last_vert >= 0.0;
            let mut moved = breakable && (back_up || forced_page || forced_column);
            if moved && back_up && li == 0 {
                let shift = self.col_offset(self.column);
                let col_avail = self.col_width(self.column);
                for index in ranges[0].clone() {
                    let atom = &stream[index];
                    let Some(item) = atom.object else {
                        continue;
                    };
                    let pos = object_pos(item);
                    if atom.filler
                        || pos.treat_as_char
                        || pos.vert_rel_to != "PARA"
                        || !takes_space(pos)
                        || anchored_seen.contains(&index)
                    {
                        continue;
                    }
                    let rect = self.floating_rect(
                        item,
                        section,
                        pp,
                        origin.0 + shift,
                        col_avail,
                        origin.1 + pt(self.zone_top + para_start),
                    );
                    if outer(rect, &object_margins(item)).bottom() > body_bottom {
                        continue;
                    }
                    let Some(rect) = self.below_floats(item, rect, body_bottom) else {
                        continue;
                    };
                    anchored_seen.insert(index);
                    self.place_float(item, rect, section, breakable);
                }
            }
            if moved {
                self.next_column(section, !forced_page && seg.flags & 1 == 0);
                fragment_top = None;
            }
            let mut stacked = false;
            if breakable && !moved {
                if li == 0
                    && let Some(bottom) = self.stacked_bottom
                {
                    self.stack_shift = bottom + pp.prev - seg.vertpos;
                    stacked = true;
                } else if stacking
                    && seg.vertpos < *last_vert - 0.5
                    && let Some(end) = line_end
                {
                    self.stack_shift = end - seg.vertpos;
                }
            }
            let line_atoms = &stream[ranges[li].clone()];
            let growth = if breakable && has_objects {
                line_atoms
                    .iter()
                    .filter_map(|atom| match atom.object {
                        Some(RunItem::Table(table)) if !atom.filler && table.pos.treat_as_char => {
                            Some(table)
                        }
                        _ => None,
                    })
                    .map(|table| self.stacked_growth(table, seg.vertsize))
                    .fold(0.0, f64::max)
            } else {
                0.0
            };
            let zone_body_height = if breakable {
                (body_height - self.zone_top).max(0.0)
            } else {
                body_height
            };
            let has_splittable_table = has_objects
                && line_atoms.iter().any(|atom| {
                    matches!(
                        atom.object,
                        Some(RunItem::Table(table))
                            if !atom.filler
                                && table.pos.treat_as_char
                                && table.page_break_mode != "NONE"
                                && table.rows > 1
                    )
                });
            if breakable
                && !has_splittable_table
                && (self.stack_shift != 0.0 || growth > 0.0)
                && seg.vertpos + self.stack_shift > 0.0
                && seg.vertpos + self.stack_shift + seg.vertsize + growth > zone_body_height
            {
                self.next_column(section, true);
                self.stack_shift = -seg.vertpos;
                fragment_top = None;
                moved = true;
            }
            let zone_y = if breakable {
                origin.1 + pt(self.zone_top)
            } else {
                origin.1
            };
            let zone_body_height = if breakable {
                (body_height - self.zone_top).max(0.0)
            } else {
                body_height
            };
            let lowered = if breakable { self.stack_shift } else { 0.0 };
            *last_vert = seg.vertpos;
            if has_events {
                self.record_page_events(line_atoms, section, breakable);
            }
            let line_top = zone_y + pt(seg.vertpos + lowered);
            if self.text_clip_bottom.is_some_and(|limit| line_top >= limit) {
                continue;
            }
            let fragment = *fragment_top.get_or_insert(if li == 0 && !moved && !stacked {
                zone_y + pt(para_start.min(seg.vertpos) + lowered)
            } else if li == 0 && moved && breakable {
                zone_y + pt((seg.vertpos - pp.prev).max(0.0) + lowered)
            } else {
                line_top
            });
            let mut line = self.shape(line_atoms, tab_pr, text::Advances::Hancom);
            let baseline = line_top
                + line
                    .align_vertically(&pp.vert_align, pt(seg.vertsize))
                    .unwrap_or(pt(seg.baseline));
            let is_first = li == 0;
            let is_last = li + 1 == segs.len();
            let (shift, col_avail) = if breakable {
                (self.col_offset(self.column), self.col_width(self.column))
            } else {
                (0.0, avail_width)
            };
            let indent = pt(text::indent(pp, is_first));
            let mut x0 = origin.0 + shift + pt(seg.horzpos) + indent;
            let mut avail = pt(seg.horzsize);
            if avail <= 1.0 {
                avail = col_avail;
            }
            avail = (avail - indent).max(0.0);
            let line_head = head.as_ref().filter(|head| is_first || head.auto_indent);
            if let Some(head) = line_head {
                x0 += head.width;
                avail = (avail - head.width).max(0.0);
            }
            let line_right = origin.0 + shift + col_avail.max(pt(seg.horzpos + seg.horzsize));
            let ends_with_break = line_atoms.last().is_some_and(|atom| atom.ch == '\n');
            let x = text::align(
                &mut line,
                pp,
                self.cell_squeeze,
                x0,
                avail,
                is_last || ends_with_break,
            );
            self.rec_extend(scene::Rect::new(
                origin.0 + shift + pt(seg.horzpos),
                line_top,
                if seg.horzsize > 1.0 {
                    pt(seg.horzsize)
                } else {
                    col_avail
                },
                pt(seg.vertsize),
            ));
            if let Some(fill) = border {
                let height = pt(seg.vertsize + growth);
                self.extend_para_border(
                    fill,
                    pp,
                    scene::Rect::new(origin.0 + shift, line_top, col_avail, height),
                    (is_first, is_last),
                    &mut bordered_at,
                );
            }
            if let Some(head) = line_head
                && is_first
            {
                self.emit(&head.line, x - head.width, baseline, line_right);
            }
            self.emit(&line, x, baseline, line_right);
            if line.tracked() {
                let page = &section.page;
                let left = pt(page.margin_left + page.gutter) - 7.5;
                let height = pt(seg.vertsize + seg.spacing);
                self.fill(
                    scene::Rect::new(left - 0.375, line_top, 0.75, height),
                    text::TRACK_COLOR,
                    1.0,
                );
            }
            let mut bumped = Vec::new();
            let mut split_floats = Vec::new();
            let mut spans_separator = false;
            let has_text = (is_first && head.is_some())
                || line_atoms.iter().any(|atom| {
                    !atom.filler
                        && atom.object.is_none()
                        && !atom.ch.is_whitespace()
                        && !text::invisible(atom.ch)
                });
            let anchored = if has_objects {
                ranges[li].clone()
            } else {
                0..0
            };
            for index in anchored {
                let atom = &stream[index];
                let Some(item) = atom.object else {
                    continue;
                };
                if !anchored_seen.insert(index) {
                    continue;
                }
                if atom.filler {
                    continue;
                }
                if !object_pos(item).treat_as_char {
                    let floated = self.place_split_floats(
                        &mut split_floats,
                        origin,
                        section,
                        para.line_segs.is_empty(),
                    );
                    moved_on |= floated;
                    split_moved |= floated;
                    let pos = object_pos(item);
                    let anchor_y = if breakable
                        && li == 0
                        && (takes_space(pos)
                            || pos.vert_offset >= 0.0
                            || seg.vertpos <= para_start + pp.prev + 0.5)
                    {
                        fragment
                    } else {
                        line_top
                    };
                    let mut rect = self.floating_rect(
                        item,
                        section,
                        pp,
                        origin.0 + shift,
                        col_avail,
                        anchor_y,
                    );
                    if !breakable && pos.vert_rel_to == "PARA" && pos.vert_offset < 0.0 {
                        rect.y -= pt(pos.vert_offset);
                    }
                    if breakable
                        && pos.vert_rel_to == "PARA"
                        && pos.flow_with_text
                        && pos.vert_offset < 0.0
                    {
                        let min_y = origin.1 + pt(self.zone_top) + pt(object_margins(item).top);
                        if rect.y < min_y {
                            rect.y = min_y;
                        }
                    }
                    let outer_rect = outer(rect, &object_margins(item));
                    if breakable
                        && pos.vert_rel_to == "PARA"
                        && !pos.allow_overlap
                        && takes_space(pos)
                        && (outer_rect.height <= pt(body_height)
                            || self.floats.iter().any(|float| overlaps(*float, outer_rect)))
                    {
                        match self.below_floats(item, rect, body_bottom) {
                            Some(below) => rect = below,
                            None => {
                                bumped.push(item);
                                continue;
                            }
                        }
                    }
                    if breakable && takes_space(pos) {
                        spans_separator |= self
                            .col_dividers()
                            .iter()
                            .any(|&separator| rect.x < separator && rect.right() > separator);
                    }
                    if breakable
                        && para.line_segs.is_empty()
                        && pos.vert_rel_to == "PARA"
                        && matches!(pos.text_wrap.as_str(), "TOP_AND_BOTTOM" | "SQUARE")
                    {
                        let below = outer(rect, &object_margins(item)).bottom() - zone_y;
                        wrap_bottom = wrap_bottom.max(f64::from(below) * 100.0);
                    }
                    if breakable && pos.vert_rel_to == "PARA" && matches!(item, RunItem::Table(_)) {
                        split_floats.push((item, rect));
                    } else {
                        self.place_float(item, rect, section, breakable);
                    }
                    continue;
                }
                let Some(placed) = line
                    .objects
                    .iter()
                    .find(|placed| std::ptr::eq(placed.item, item))
                else {
                    continue;
                };
                let (w, h) = self.object_size(item);
                let margins = object_margins(item);
                let [caption_left, caption_top, _, caption_bottom] = self.caption_space(item, w);
                let boxed = h + caption_top + caption_bottom;
                let line_bottom = line_top + pt(seg.vertsize);
                let bottom = if has_text {
                    line_bottom
                } else {
                    let outer_height = boxed + pt(margins.top + margins.bottom);
                    (baseline + outer_height * 0.15).min(line_bottom)
                };
                let top = self.inline_equation_top(item, baseline, h).unwrap_or(
                    (bottom - pt(margins.bottom) - boxed).max(line_top + pt(margins.top))
                        + caption_top,
                );
                let rect =
                    scene::Rect::new(x + placed.x + pt(margins.left) + caption_left, top, w, h);
                if breakable
                    && let Some(bottom) = self.place_split_table(
                        item,
                        rect,
                        origin,
                        section,
                        para.line_segs.is_empty(),
                    )
                {
                    self.object_bottom = bottom;
                    self.object_top = 0.0;
                    moved_on = true;
                    split_moved = true;
                } else {
                    self.place(item, rect, section);
                    self.draw_caption(item, rect, section);
                    let bottom = seg.vertpos + f64::from(boxed) * 100.0;
                    if breakable {
                        let mut taken = outer(rect, &margins);
                        let line_bottom = line_top + pt(seg.vertsize + seg.spacing);
                        taken.height = taken.height.max(line_bottom - taken.y);
                        self.floats.push(taken);
                    }
                    if breakable && bottom > self.object_bottom {
                        self.object_bottom = bottom;
                        self.object_top = seg.vertpos;
                    }
                }
            }
            let floated = self.place_split_floats(
                &mut split_floats,
                origin,
                section,
                para.line_segs.is_empty(),
            );
            moved_on |= floated;
            split_moved |= floated;
            if !bumped.is_empty() {
                self.next_column(section, true);
                for item in bumped {
                    let left = origin.0 + self.col_offset(self.column);
                    let width = self.col_width(self.column);
                    let top_y = origin.1 + pt(self.zone_top);
                    let mut rect = self.floating_rect(item, section, pp, left, width, top_y);
                    rect.y = top_y + pt(object_margins(item).top);
                    let rect = match self.below_floats(item, rect, body_bottom) {
                        Some(rect) => rect,
                        None => {
                            self.next_column(section, true);
                            let left = origin.0 + self.col_offset(self.column);
                            let width = self.col_width(self.column);
                            let top_y = origin.1 + pt(self.zone_top);
                            let mut rect =
                                self.floating_rect(item, section, pp, left, width, top_y);
                            rect.y = top_y + pt(object_margins(item).top);
                            self.below_floats(item, rect, body_bottom).unwrap_or(rect)
                        }
                    };
                    if let Some(bottom) = self.place_split_table(
                        item,
                        rect,
                        origin,
                        section,
                        para.line_segs.is_empty(),
                    ) {
                        self.object_bottom = bottom;
                        split_moved = true;
                    } else {
                        self.place_float(item, rect, section, breakable);
                    }
                }
                moved_on = true;
            }
            if !split_moved {
                self.stack_shift += growth;
            }
            line_end = Some(seg.vertpos + lowered + seg.vertsize + growth + seg.spacing);
            if breakable && !moved_on {
                self.zone_bottom = self
                    .zone_bottom
                    .max(seg.vertpos + lowered + seg.vertsize + growth + seg.spacing);
                if !spans_separator || has_text {
                    let bottom = if seg.vertpos + lowered + seg.vertsize + growth > zone_body_height
                    {
                        line_top
                    } else {
                        line_top + pt(seg.vertsize + growth)
                    };
                    self.extend_columns(line_top, bottom);
                }
            }
            if moved_on {
                *last_vert = -1.0;
                fragment_top = None;
                moved_on = false;
            }
        }
        if breakable && let Some(last) = segs.last() {
            self.para_bottom = last.vertpos + last.vertsize + last.spacing + pp.next;
            if split_moved {
                self.para_bottom = self.object_bottom + pp.next;
            } else if para.line_segs.is_empty() {
                self.para_bottom = self.para_bottom.max(wrap_bottom);
            }
            self.stacked_bottom =
                (self.stack_shift != 0.0).then_some(self.para_bottom + self.stack_shift);
            self.zone_bottom = self.zone_bottom.max(self.para_bottom + self.stack_shift);
        }
    }

    fn footer_height(
        &mut self,
        paragraphs: &'a [Paragraph],
        block: &block::Block<'a>,
        section: &'a Section,
        left: f32,
        width: f32,
    ) -> f32 {
        let mut height = 0.0f32;
        for (para, resolved) in paragraphs.iter().zip(&block.paragraphs) {
            let pp = self.para_pr(para.para_pr_id);
            let Some(first) = resolved.segs.first() else {
                continue;
            };
            for seg in resolved.segs.iter() {
                height = height.max(pt(seg.vertpos + seg.vertsize));
            }
            let para_top = pt(resolved.start.min(first.vertpos));
            for item in para.runs.iter().flat_map(|run| &run.items) {
                let pos = object_pos(item);
                if pos.treat_as_char || matches!(pos.vert_rel_to.as_str(), "PAGE" | "PAPER") {
                    continue;
                }
                let rect = self.floating_rect(item, section, pp, left, width, para_top);
                height = height.max(rect.y + rect.height + pt(object_margins(item).bottom));
            }
        }
        height
    }

    fn place_split_floats(
        &mut self,
        pending: &mut Vec<(&'a RunItem, scene::Rect)>,
        origin: (f32, f32),
        section: &'a Section,
        reflow: bool,
    ) -> bool {
        let mut moved = false;
        for (item, rect) in pending.drain(..) {
            let before = (self.page, self.column);
            if let Some(bottom) = self.place_split_table(item, rect, origin, section, reflow) {
                self.object_bottom = bottom;
                self.object_top = 0.0;
                moved |= (self.page, self.column) != before;
            } else {
                self.place_float(item, rect, section, true);
            }
        }
        moved
    }

    fn place_float(
        &mut self,
        item: &'a RunItem,
        rect: scene::Rect,
        section: &'a Section,
        breakable: bool,
    ) {
        let pos = object_pos(item);
        let behind = self.behind;
        self.behind = pos.text_wrap == "BEHIND_TEXT";
        self.place(item, rect, section);
        self.draw_caption(item, rect, section);
        self.behind = behind;
        if breakable && takes_space(pos) {
            self.floats.push(outer(rect, &object_margins(item)));
        }
    }

    fn below_floats(
        &self,
        item: &RunItem,
        mut rect: scene::Rect,
        body_bottom: f32,
    ) -> Option<scene::Rect> {
        let margins = object_margins(item);
        let height = match item {
            RunItem::Table(table) if table.height > 0.0 => pt(table.height),
            _ => rect.height,
        };
        let mut floats = self.floats.clone();
        loop {
            let bounds = outer(rect, &margins);
            let mut lowest: Option<f32> = None;
            floats.retain(|float| {
                let hit = overlaps(*float, bounds);
                if hit {
                    lowest = Some(lowest.map_or(float.bottom(), |low| low.max(float.bottom())));
                }
                !hit
            });
            let Some(bottom) = lowest else {
                return Some(rect);
            };
            rect.y = bottom + pt(margins.top);
            if rect.y + height + pt(margins.bottom) > body_bottom {
                return None;
            }
        }
    }

    fn floating_rect(
        &mut self,
        item: &'a RunItem,
        section: &Section,
        pp: &ParaPr,
        column_left: f32,
        column_width: f32,
        fragment_top: f32,
    ) -> scene::Rect {
        let (w, h) = self.object_size(item);
        let pos = object_pos(item);
        let margins = object_margins(item);
        let page = &section.page;
        let body_left = pt(page.margin_left + page.gutter);
        let body_width = pt(page.width - page.margin_left - page.margin_right - page.gutter);
        let oy = match pos.vert_rel_to.as_str() {
            "PAGE" => pt(page.margin_top + page.header) + pt(pos.vert_offset),
            "PAPER" => {
                let remaining = pt(page.height - margins.top - margins.bottom) - h;
                match pos.vert_align.as_str() {
                    "CENTER" => remaining / 2.0 + pt(pos.vert_offset),
                    "BOTTOM" => remaining - pt(pos.vert_offset),
                    _ => pt(pos.vert_offset),
                }
            }
            _ => fragment_top + pt(pos.vert_offset),
        };
        let (mut ox, base_width) = match pos.horz_rel_to.as_str() {
            "PAGE" => (body_left, body_width),
            "PAPER" => (0.0, pt(page.width)),
            "PARA" => (
                column_left + pt(pp.margin_left),
                (column_width - pt(pp.margin_left + pp.margin_right)).max(0.0),
            ),
            _ => (column_left, column_width),
        };
        let outer_width = w + pt(margins.left + margins.right);
        match pos.horz_align.as_str() {
            "CENTER" => ox += (base_width - outer_width) / 2.0 + pt(pos.horz_offset),
            "RIGHT" => ox += base_width - outer_width - pt(pos.horz_offset),
            _ => ox += pt(pos.horz_offset),
        }
        scene::Rect::new(ox + pt(margins.left), oy + pt(margins.top), w, h)
    }

    fn record_page_events(&mut self, atoms: &[Atom<'a>], section: &Section, breakable: bool) {
        let Some(page) = self.page else {
            return;
        };
        for atom in atoms {
            if self.in_body
                && let Some(note) = atom.note
            {
                if !note.endnote {
                    self.record_footnote(note, section);
                } else if self
                    .collected_endnotes
                    .insert(std::ptr::from_ref(note) as usize)
                {
                    self.endnotes.push(note);
                }
            }
            let Some(item) = atom.object else {
                continue;
            };
            match item {
                RunItem::Header {
                    paragraphs,
                    applies,
                } if self.in_body && breakable => {
                    self.page_headers
                        .entry(page)
                        .or_default()
                        .push((applies.as_str(), paragraphs.as_slice()));
                }
                RunItem::Footer {
                    paragraphs,
                    applies,
                } if self.in_body && breakable => {
                    self.page_footers
                        .entry(page)
                        .or_default()
                        .push((applies.as_str(), paragraphs.as_slice()));
                }
                RunItem::PageHiding {
                    header,
                    footer,
                    page_num,
                } => {
                    let state = self.page_hide.entry(page).or_default();
                    state.header |= *header;
                    state.footer |= *footer;
                    state.page_num |= *page_num;
                }
                RunItem::NewNum(number) => {
                    self.page_new_num.insert(page, *number);
                }
                RunItem::PageNum { pos, format, side } => {
                    self.page_num_spec
                        .insert(page, (pos.as_str(), format.as_str(), side.as_str()));
                }
                _ => {}
            }
        }
    }
}

fn footnote_line_kind(line_type: i32) -> &'static str {
    usize::try_from(line_type)
        .ok()
        .filter(|index| *index > 0)
        .and_then(|index| hwp_model::normalize::SHAPE_LINE_TYPES.get(index))
        .copied()
        .unwrap_or("SOLID")
}

fn footnote_line_length(raw: f64, width: f32) -> f32 {
    let millimetres = |value: f64| mm(value).min(width);
    if raw == -2.0 {
        millimetres(20.0)
    } else if raw == -3.0 {
        width / 3.0
    } else if raw == -4.0 {
        width
    } else if raw < 0.0 {
        millimetres(50.0)
    } else if raw > 0.0 {
        pt(raw).min(width)
    } else {
        0.0
    }
}

fn linear_stops(colors: &[u32], center: f32) -> Vec<(f32, u32)> {
    let center = center.clamp(0.0, 1.0);
    let spans = colors.len().saturating_sub(1).max(1) as f32;
    let above = colors
        .iter()
        .enumerate()
        .rev()
        .map(|(index, &color)| (center * (1.0 - index as f32 / spans), color));
    let below = colors
        .iter()
        .enumerate()
        .skip(1)
        .map(|(index, &color)| (center + (1.0 - center) * index as f32 / spans, color));
    above.chain(below).collect()
}

fn gradient_color(colors: &[u32], t: f32) -> u32 {
    let spans = colors.len().saturating_sub(1);
    if spans == 0 {
        return colors.first().copied().unwrap_or(0);
    }
    let at = t.clamp(0.0, 1.0) * spans as f32;
    let index = (at.floor() as usize).min(spans - 1);
    let local = at - index as f32;
    let (from, to) = (colors[index], colors[index + 1]);
    [16, 8, 0].iter().fold(0, |out, shift| {
        let a = ((from >> shift) & 0xFF) as f32;
        let b = ((to >> shift) & 0xFF) as f32;
        out | (((a + (b - a) * local + 1e-3).floor() as u32) << shift)
    })
}

fn page_scale(track_changes: bool, width: f32, section: &Section) -> f32 {
    if track_changes {
        track_change_scale(width, pt(section.page.margin_right))
    } else {
        1.0
    }
}

fn track_change_scale(width: f32, margin_right: f32) -> f32 {
    const BALLOON: f32 = 232.1;
    let room = width - margin_right + BALLOON;
    if width > 0.0 && room > width {
        width / room
    } else {
        1.0
    }
}

fn page_variant<T>(variants: &[T], odd: bool, kind: impl Fn(&T) -> &str) -> Option<&T> {
    let parity = if odd { "ODD" } else { "EVEN" };
    variants
        .iter()
        .rev()
        .find(|entry| kind(entry) == parity)
        .or_else(|| variants.iter().find(|entry| kind(entry) == "BOTH"))
}

fn section_has(section: &Section, test: impl Fn(&RunItem) -> bool) -> bool {
    section
        .paragraphs
        .iter()
        .flat_map(|para| &para.runs)
        .flat_map(|run| &run.items)
        .any(test)
}

fn first_applies(paragraphs: &[Paragraph], header: bool) -> Option<&str> {
    paragraphs
        .iter()
        .flat_map(|para| &para.runs)
        .flat_map(|run| &run.items)
        .find_map(|item| item_applies(item, header))
}

fn item_applies(item: &RunItem, header: bool) -> Option<&str> {
    match item {
        RunItem::Header {
            paragraphs,
            applies,
        } if header && !paragraphs.is_empty() => Some(applies),
        RunItem::Footer {
            paragraphs,
            applies,
        } if !header && !paragraphs.is_empty() => Some(applies),
        RunItem::Table(table) => table
            .cells
            .iter()
            .find_map(|cell| first_applies(&cell.paragraphs, header)),
        RunItem::Shape(shape) => first_applies(&shape.paragraphs, header).or_else(|| {
            shape
                .children
                .iter()
                .find_map(|child| item_applies(&child.item, header))
        }),
        RunItem::Note(note) => first_applies(&note.paragraphs, header),
        _ => None,
    }
}

pub(crate) fn object_pos(item: &RunItem) -> &hwp_model::Pos {
    static DEFAULT: OnceLock<hwp_model::Pos> = OnceLock::new();
    match item {
        RunItem::Table(table) => &table.pos,
        RunItem::Picture(picture) => &picture.pos,
        RunItem::Shape(shape) => &shape.pos,
        _ => DEFAULT.get_or_init(hwp_model::Pos::default),
    }
}

fn takes_space(pos: &hwp_model::Pos) -> bool {
    matches!(pos.text_wrap.as_str(), "SQUARE" | "TOP_AND_BOTTOM")
}

fn outer(rect: scene::Rect, margins: &hwp_model::Margins) -> scene::Rect {
    scene::Rect::new(
        rect.x - pt(margins.left),
        rect.y - pt(margins.top),
        rect.width + pt(margins.left + margins.right),
        rect.height + pt(margins.top + margins.bottom),
    )
}

fn overlaps(a: scene::Rect, b: scene::Rect) -> bool {
    a.x < b.right() - 0.01
        && b.x < a.right() - 0.01
        && a.y < b.bottom() - 0.01
        && b.y < a.bottom() - 0.01
}

pub(crate) fn object_margins(item: &RunItem) -> hwp_model::Margins {
    match item {
        RunItem::Table(table) => table.out_margins.clone(),
        RunItem::Picture(picture) => picture.out_margins.clone(),
        RunItem::Shape(shape) => shape.out_margins.clone(),
        _ => hwp_model::Margins::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::{gradient_color, linear_stops, track_change_scale};
    use crate::fonts::FontBook;
    use hwp_model::{Document, Note, Paragraph, Run, RunItem, Section};

    #[test]
    fn track_change_scale_matches_hwp_exports() {
        for (width, margin_right, expected) in [
            (595.28, 85.04, 0.80171),
            (595.28, 28.34, 0.74506),
            (595.28, 56.69, 0.7726),
            (841.89, 85.04, 0.85152),
        ] {
            let scale = track_change_scale(width, margin_right);
            assert!(
                (scale - expected).abs() < 0.0015,
                "{width} {margin_right}: {scale}"
            );
        }
    }

    #[test]
    fn footnote_on_a_page_with_non_finite_margins_is_drawn() {
        let note = Note {
            paragraphs: vec![Paragraph {
                runs: vec![Run {
                    items: vec![RunItem::Text("note".into())],
                    ..Run::default()
                }],
                ..Paragraph::default()
            }],
            ..Note::default()
        };
        for margin in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut section = Section {
                paragraphs: vec![Paragraph {
                    runs: vec![Run {
                        items: vec![RunItem::Note(note.clone())],
                        ..Run::default()
                    }],
                    ..Paragraph::default()
                }],
                ..Section::default()
            };
            section.page.margin_left = margin;
            section.page.margin_top = margin;
            let doc = Document {
                sections: vec![section],
                ..Document::default()
            };
            let text = crate::render_with_text(&doc, &mut FontBook::default()).text;
            let drawn: String = text.iter().flatten().map(String::as_str).collect();
            assert!(drawn.contains("note"), "{margin}: {drawn}");
        }
    }

    #[test]
    fn linear_gradient_folds_around_its_center() {
        assert_eq!(
            linear_stops(&[0xFFFFFF, 0xC1D5ED], 0.5),
            vec![(0.0, 0xC1D5ED), (0.5, 0xFFFFFF), (1.0, 0xC1D5ED)]
        );
    }

    #[test]
    fn gradient_steps_match_hwp_radial_rings() {
        let colors = [0x0074A5, 0x72A8BD];
        assert_eq!(gradient_color(&colors, 0.0), 0x0074A5);
        assert_eq!(gradient_color(&colors, 1.0 / 49.0), 0x0275A5);
        assert_eq!(gradient_color(&colors, 48.0 / 49.0), 0x6FA6BC);
        assert_eq!(gradient_color(&colors, 1.0), 0x72A8BD);
    }
}

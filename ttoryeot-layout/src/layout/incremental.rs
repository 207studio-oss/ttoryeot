use super::{Renderer, record::ParagraphNodes};
use crate::{components::PageComponents, fonts::FontBook, scene};
use hwp_model::{
    BlobKind, BorderFill, Bullet, CharPr, Document, FontFace, Numbering, Page, ParaPr, Paragraph,
    RunItem, Section, TabPr,
};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy, PartialEq)]
struct Flow {
    page: usize,
    column: usize,
    column_count: usize,
    slot: (f32, f32),
    last_vert: f64,
    para_bottom: f64,
    stack_shift: f64,
    stacked_bottom: Option<f64>,
    object_top: f64,
    object_bottom: f64,
    zone_top: f64,
    zone_bottom: f64,
    column_extent: Option<(f32, f32)>,
    tab_interval: f32,
}

struct Entry {
    paragraph: Paragraph,
    incoming: Flow,
    outgoing: Flow,
    items: Vec<scene::Item>,
    nodes: ParagraphNodes,
}

#[derive(PartialEq)]
struct Geometry {
    page: Page,
    columns: i32,
    column_gap: f64,
    tab_stop: f64,
    outline_numbering_id: Option<i32>,
}

struct Inputs {
    fonts: u64,
    wchar_positions: bool,
    track_markup_hidden: bool,
    font_faces: BTreeMap<String, Vec<FontFace>>,
    char_prs: Vec<CharPr>,
    para_prs: Vec<ParaPr>,
    tab_prs: Vec<TabPr>,
    border_fills: Vec<BorderFill>,
    numberings: Vec<Numbering>,
    bullets: Vec<Bullet>,
    sections: Vec<Geometry>,
}

impl Inputs {
    fn of(doc: &Document, fonts: &FontBook) -> Self {
        Self {
            fonts: fonts.generation(),
            wchar_positions: doc.wchar_positions,
            track_markup_hidden: doc.track_markup_hidden,
            font_faces: doc.font_faces.clone(),
            char_prs: doc.char_prs.clone(),
            para_prs: doc.para_prs.clone(),
            tab_prs: doc.tab_prs.clone(),
            border_fills: doc.border_fills.clone(),
            numberings: doc.numberings.clone(),
            bullets: doc.bullets.clone(),
            sections: doc
                .sections
                .iter()
                .map(|section| Geometry {
                    page: section.page.clone(),
                    columns: section.columns,
                    column_gap: section.column_gap,
                    tab_stop: section.tab_stop,
                    outline_numbering_id: section.outline_numbering_id,
                })
                .collect(),
        }
    }

    fn extended_by_doc(&self, doc: &Document, fonts: &FontBook) -> bool {
        self.fonts == fonts.generation()
            && self.wchar_positions == doc.wchar_positions
            && self.track_markup_hidden == doc.track_markup_hidden
            && self.font_faces.len() == doc.font_faces.len()
            && self.font_faces.iter().zip(&doc.font_faces).all(
                |((lang, faces), (next_lang, next_faces))| {
                    lang == next_lang && next_faces.starts_with(faces)
                },
            )
            && doc.char_prs.starts_with(&self.char_prs)
            && doc.para_prs.starts_with(&self.para_prs)
            && doc.tab_prs.starts_with(&self.tab_prs)
            && doc.border_fills.starts_with(&self.border_fills)
            && doc.numberings.starts_with(&self.numberings)
            && doc.bullets.starts_with(&self.bullets)
            && self.sections.len() <= doc.sections.len()
            && self
                .sections
                .iter()
                .zip(&doc.sections)
                .all(|(held, section)| {
                    held.page == section.page
                        && held.columns == section.columns
                        && held.column_gap == section.column_gap
                        && held.tab_stop == section.tab_stop
                        && held.outline_numbering_id == section.outline_numbering_id
                })
    }

    fn same_size(&self, doc: &Document) -> bool {
        self.font_faces
            .values()
            .map(Vec::len)
            .eq(doc.font_faces.values().map(Vec::len))
            && self.char_prs.len() == doc.char_prs.len()
            && self.para_prs.len() == doc.para_prs.len()
            && self.tab_prs.len() == doc.tab_prs.len()
            && self.border_fills.len() == doc.border_fills.len()
            && self.numberings.len() == doc.numberings.len()
            && self.bullets.len() == doc.bullets.len()
            && self.sections.len() == doc.sections.len()
    }
}

#[derive(Default)]
pub struct ParagraphCache {
    inputs: Option<Inputs>,
    paragraphs: HashMap<(usize, usize), Entry>,
}

impl ParagraphCache {
    pub fn render(
        &mut self,
        doc: &Document,
        fonts: &mut FontBook,
    ) -> (Vec<scene::Page>, Vec<PageComponents>) {
        if doc.bins.iter().any(|blob| blob.kind == BlobKind::Font) {
            return crate::render_with_components(doc, fonts);
        }
        fonts.attach_document(doc);
        let extended = self
            .inputs
            .as_ref()
            .is_some_and(|held| held.extended_by_doc(doc, fonts));
        if !extended {
            self.paragraphs.clear();
        }
        if !extended
            || self
                .inputs
                .as_ref()
                .is_some_and(|held| !held.same_size(doc))
        {
            self.inputs = Some(Inputs::of(doc, fonts));
        }
        let mut renderer = Renderer::new(doc, fonts).recording_components();
        renderer.layout_pass(Some(self));
        if renderer.needs_total_pass() {
            renderer.total_pages = Some(renderer.pages.len());
            renderer.layout_pass(Some(self));
        }
        let layout = renderer.finish_layout();
        (layout.pages, layout.components)
    }
}

impl Renderer<'_> {
    fn flow(&self, page: usize, last_vert: f64) -> Flow {
        Flow {
            page,
            column: self.column,
            column_count: self.column_count,
            slot: (self.col_offset(self.column), self.col_width(self.column)),
            last_vert,
            para_bottom: self.para_bottom,
            stack_shift: self.stack_shift,
            stacked_bottom: self.stacked_bottom,
            object_top: self.object_top,
            object_bottom: self.object_bottom,
            zone_top: self.zone_top,
            zone_bottom: self.zone_bottom,
            column_extent: self
                .active_zone
                .and_then(|index| self.column_zones.get(index))
                .filter(|zone| zone.page == page)
                .map(|zone| (zone.top, zone.bottom)),
            tab_interval: self.tab_interval,
        }
    }

    fn replay_flow(&mut self, flow: Flow, last_vert: &mut f64) {
        *last_vert = flow.last_vert;
        self.para_bottom = flow.para_bottom;
        self.stack_shift = flow.stack_shift;
        self.stacked_bottom = flow.stacked_bottom;
        self.zone_top = flow.zone_top;
        self.zone_bottom = flow.zone_bottom;
        self.tab_interval = flow.tab_interval;
        if let Some((top, bottom)) = flow.column_extent {
            self.extend_columns(top, bottom);
        }
    }
}

impl<'a> Renderer<'a> {
    pub(super) fn layout_cached_paragraph(
        &mut self,
        cache: &mut ParagraphCache,
        position: (usize, usize),
        para: &'a Paragraph,
        origin: (f32, f32),
        section: &'a Section,
        last_vert: &mut f64,
    ) {
        let page = self.pages.len() - 1;
        let eligible = self.floats.is_empty()
            && !self.page_footnotes.contains_key(&page)
            && para
                .runs
                .iter()
                .flat_map(|run| &run.items)
                .all(|item| matches!(item, RunItem::Text(_) | RunItem::LineBreak))
            && self
                .visible_fill(self.para_pr(para.para_pr_id).border_fill_id_ref)
                .is_none();
        if !eligible {
            self.layout_paragraph(
                para,
                origin,
                self.col_width(self.column),
                section,
                last_vert,
            );
            return;
        }
        self.flush_para_border();
        let incoming = self.flow(page, *last_vert);
        if let Some(entry) = cache.paragraphs.get(&position)
            && entry.incoming == incoming
            && &entry.paragraph == para
        {
            self.pages[page].items.extend(entry.items.iter().cloned());
            self.rec.replay_paragraph(page, &entry.nodes);
            self.replay_flow(entry.outgoing, last_vert);
            return;
        }
        let items = self.pages[page].items.len();
        let nodes = self.rec.paragraph_checkpoint(page);
        self.layout_paragraph(
            para,
            origin,
            self.col_width(self.column),
            section,
            last_vert,
        );
        if self.page == Some(page) && self.column == incoming.column {
            cache.paragraphs.insert(
                position,
                Entry {
                    paragraph: para.clone(),
                    incoming,
                    outgoing: self.flow(page, *last_vert),
                    items: self.pages[page].items[items..].to_vec(),
                    nodes: self.rec.paragraph_nodes(page, nodes),
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ParagraphCache;
    use crate::fonts::FontBook;
    use crate::scene::Item;
    use hwp_model::{CharPr, Document, Paragraph, Run, RunItem, Section};

    const FONT: &str = "../assets/fonts/LiberationSans-Regular.ttf";

    fn replayed(cache: &mut ParagraphCache, doc: &Document, fonts: &mut FontBook) -> bool {
        for entry in cache.paragraphs.values_mut() {
            entry.items.push(Item::Pop);
        }
        cache.render(doc, fonts).0[0]
            .items
            .iter()
            .any(|item| matches!(item, Item::Pop))
    }

    #[test]
    fn cache_survives_appended_properties_only() {
        let mut doc = Document {
            char_prs: vec![CharPr::default()],
            sections: vec![Section {
                paragraphs: vec![Paragraph {
                    runs: vec![Run {
                        items: vec![RunItem::Text("cached line".into())],
                        ..Run::default()
                    }],
                    ..Paragraph::default()
                }],
                ..Section::default()
            }],
            ..Document::default()
        };
        let mut fonts = FontBook::scan(&[FONT.into()]);
        let mut cache = ParagraphCache::default();
        cache.render(&doc, &mut fonts);
        assert!(replayed(&mut cache, &doc, &mut fonts));
        doc.char_prs.push(CharPr {
            id: 1,
            ..CharPr::default()
        });
        assert!(replayed(&mut cache, &doc, &mut fonts));
        doc.char_prs[0].height = 2400.0;
        assert!(!replayed(&mut cache, &doc, &mut fonts));
        doc.char_prs[1].bold = true;
        assert!(!replayed(&mut cache, &doc, &mut fonts));
        doc.sections[0].page.margin_left += 1000.0;
        assert!(!replayed(&mut cache, &doc, &mut fonts));
        fonts.add_bytes("added.ttf".into(), std::fs::read(FONT).unwrap());
        assert!(!replayed(&mut cache, &doc, &mut fonts));
        assert!(replayed(&mut cache, &doc, &mut fonts));
        assert!(!replayed(&mut cache, &doc, &mut FontBook::scan(&[])));
    }
}

#![forbid(unsafe_code)]

pub mod components;
mod equation;
mod layout;
pub mod scene;

use fonts::FontBook;
use hwp_model::Document;
pub use layout::{Layout, ParagraphCache, ParagraphSpan, text::lang_of};
pub use ttoryeot_fonts::{fonts, profile, subst};

pub fn render(doc: &Document, fonts: &mut FontBook) -> Vec<scene::Page> {
    fonts.attach_document(doc);
    layout::Renderer::new(doc, fonts).layout().pages
}

pub fn render_with_components(
    doc: &Document,
    fonts: &mut FontBook,
) -> (Vec<scene::Page>, Vec<components::PageComponents>) {
    fonts.attach_document(doc);
    let layout = layout::Renderer::new(doc, fonts)
        .recording_components()
        .layout();
    (layout.pages, layout.components)
}

pub fn render_components_only(
    doc: &Document,
    fonts: &mut FontBook,
    max_pages: Option<usize>,
) -> Result<Vec<components::PageComponents>, usize> {
    fonts.attach_document(doc);
    let layout = layout::Renderer::new(doc, fonts)
        .recording_components()
        .discarding_items()
        .layout();
    let pages = layout.pages.len();
    if max_pages.is_some_and(|max| pages > max) {
        return Err(pages);
    }
    Ok(layout.components)
}

pub fn render_with_text(doc: &Document, fonts: &mut FontBook) -> Layout {
    fonts.attach_document(doc);
    layout::Renderer::new(doc, fonts).recording_text().layout()
}

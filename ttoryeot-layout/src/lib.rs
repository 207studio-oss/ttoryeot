#![forbid(unsafe_code)]

pub mod components;
mod equation;
pub mod fonts;
mod hft;
mod layout;
pub mod profile;
pub mod scene;
pub mod subst;

use fonts::FontBook;
use hwp_model::Document;
pub use layout::{Layout, ParagraphCache, ParagraphSpan, text::lang_of};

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

pub fn render_with_text(doc: &Document, fonts: &mut FontBook) -> Layout {
    fonts.attach_document(doc);
    layout::Renderer::new(doc, fonts).recording_text().layout()
}

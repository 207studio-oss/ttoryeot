#![forbid(unsafe_code)]

pub mod components;
mod equation;
pub mod fonts;
mod hft;
mod layout;
pub mod scene;
pub mod subst;

pub use layout::text::lang_of;
pub use layout::{Layout, ParagraphSpan, Renderer};

use fonts::FontBook;
use hwp_model::Document;

pub fn render(doc: &Document, fonts: &mut FontBook) -> Vec<scene::Page> {
    Renderer::new(doc, fonts).layout().pages
}

pub fn render_with_components(
    doc: &Document,
    fonts: &mut FontBook,
) -> (Vec<scene::Page>, Vec<components::PageComponents>) {
    let layout = Renderer::new(doc, fonts).recording_components().layout();
    (layout.pages, layout.components)
}

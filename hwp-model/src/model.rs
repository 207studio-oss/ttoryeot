mod body;
mod columns;
mod page_border_fill;
mod props;
mod ranges;
mod shape;

pub use body::*;
pub use columns::*;
pub use page_border_fill::*;
pub use props::*;
pub use ranges::*;
pub use shape::*;

use serde::Serialize;
use std::collections::BTreeMap;

pub use crate::geometry::{HwpUnit, Point, Rect, Transform};

fn fix(value: &mut HwpUnit, fallback: HwpUnit) {
    if !value.is_finite() {
        *value = fallback;
    }
}

fn fix_map(values: &mut BTreeMap<String, HwpUnit>, fallback: HwpUnit) {
    for value in values.values_mut() {
        fix(value, fallback);
    }
}

fn fix_point(point: &mut Point) {
    fix(&mut point[0], 0.0);
    fix(&mut point[1], 0.0);
}

fn fix_rect(rect: &mut Rect) {
    for point in rect.iter_mut() {
        fix_point(point);
    }
}

fn rect_is_finite(rect: &Rect) -> bool {
    rect.iter().flatten().all(|value| value.is_finite())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlobKind {
    Picture,
    Font,
}

pub fn is_font_file(name: &str) -> bool {
    let extension = name.rsplit_once('.').map(|(_, extension)| extension);
    matches!(
        extension.map(str::to_ascii_lowercase).as_deref(),
        Some("ttf" | "otf" | "ttc" | "otc")
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blob {
    pub id: String,
    pub kind: BlobKind,
    pub data: std::sync::Arc<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub font_faces: BTreeMap<String, Vec<FontFace>>,
    pub char_prs: Vec<CharPr>,
    pub para_prs: Vec<ParaPr>,
    pub tab_prs: Vec<TabPr>,
    pub border_fills: Vec<BorderFill>,
    pub numberings: Vec<Numbering>,
    pub bullets: Vec<Bullet>,
    pub styles: Vec<Style>,
    pub sections: Vec<Section>,
    pub memo_shapes: Vec<MemoShape>,
    pub wchar_positions: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub track_changes: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub track_markup_hidden: bool,
    #[serde(skip)]
    pub bins: Vec<Blob>,
}

impl Document {
    pub fn sanitize_non_finite(&mut self) {
        for value in &mut self.char_prs {
            value.fix_non_finite();
        }
        for value in &mut self.para_prs {
            value.fix_non_finite();
        }
        for value in &mut self.tab_prs {
            value.fix_non_finite();
        }
        for value in &mut self.border_fills {
            value.fix_non_finite();
        }
        for value in &mut self.numberings {
            value.fix_non_finite();
        }
        for value in &mut self.bullets {
            value.fix_non_finite();
        }
        for value in &mut self.memo_shapes {
            value.fix_non_finite();
        }
        for value in &mut self.sections {
            value.fix_non_finite();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_font_file;

    #[test]
    fn font_extensions_are_case_insensitive_and_cover_otf_ttc_otc() {
        for name in [
            "BinData/font.ttf",
            "BinData/font.TTF",
            "BinData/font.otf",
            "BinData/font.OTF",
            "BinData/font.ttc",
            "BinData/font.TTC",
            "BinData/font.otc",
            "BinData/font.OTC",
        ] {
            assert!(is_font_file(name), "{name}");
        }
        for name in ["BinData/font.png", "BinData/font.ttf.bak", "BinData/font"] {
            assert!(!is_font_file(name), "{name}");
        }
    }
}

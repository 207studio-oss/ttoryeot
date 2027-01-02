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

pub type HwpUnit = f64;
pub type Point = [HwpUnit; 2];
pub type Rect = [Point; 2];
pub type Transform = [HwpUnit; 6];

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
    pub fn font_face(&self, lang: &str, id: i32) -> Option<&FontFace> {
        let find = |lang: &str| {
            let faces = self.font_faces.get(lang)?;
            faces
                .iter()
                .find(|face| face.id == id)
                .or_else(|| faces.get(usize::try_from(id).ok()?))
        };
        find(lang).or_else(|| find("hangul"))
    }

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
    use super::{
        is_font_file, Border, BorderFill, Document, FontFace, Gradient, MasterPage, Paragraph,
        Picture, Run, RunItem, Section,
    };

    #[test]
    fn font_faces_resolve_by_id_then_index_then_hangul() {
        let face = |id, name: &str| FontFace {
            id,
            ..FontFace::new(name)
        };
        let document = Document {
            font_faces: [
                ("hangul".to_string(), vec![face(3, "h3"), face(9, "h9")]),
                ("latin".to_string(), vec![face(7, "l7"), face(0, "l0")]),
            ]
            .into(),
            ..Document::default()
        };
        let name = |lang, id| document.font_face(lang, id).map(|face| face.name.as_str());
        assert_eq!(name("latin", 0), Some("l0"));
        assert_eq!(name("latin", 1), Some("l0"));
        assert_eq!(name("latin", 9), Some("h9"));
        assert_eq!(name("hanja", 1), Some("h9"));
        assert_eq!(name("latin", -1), None);
    }

    #[test]
    fn infinite_picture_outline_width_is_sanitized_on_a_master_page() {
        let picture = Picture {
            outline: Some(Border {
                width: f64::INFINITY,
                ..Border::default()
            }),
            ..Picture::default()
        };
        let mut document = Document {
            sections: vec![Section {
                master_pages: vec![MasterPage {
                    applies: "BOTH".into(),
                    paragraphs: vec![Paragraph {
                        runs: vec![Run {
                            items: vec![RunItem::Picture(Box::new(picture))],
                            ..Run::default()
                        }],
                        ..Paragraph::default()
                    }],
                }],
                ..Section::default()
            }],
            ..Document::default()
        };
        document.sanitize_non_finite();
        let item = &document.sections[0].master_pages[0].paragraphs[0].runs[0].items[0];
        let RunItem::Picture(picture) = item else {
            panic!("picture")
        };
        assert!(picture.outline.as_ref().unwrap().width.is_finite());
    }

    #[test]
    fn gradation_serializes_as_color_position_pairs() {
        let fill = BorderFill {
            gradation: Some(Gradient {
                kind: "LINEAR".into(),
                angle: 0.0,
                center_x: 0.0,
                center_y: 0.0,
                step: 0,
                step_center: 50,
                colors: vec![1, 2],
                positions: vec![25.0],
            }),
            ..BorderFill::default()
        };
        let json = serde_json::to_value(&fill).unwrap();
        assert_eq!(json["gradient"], serde_json::json!([[1, 25.0], [2, 0.0]]));
        assert!(json.get("gradation").is_none());
        let json = serde_json::to_value(BorderFill::default()).unwrap();
        assert_eq!(json.get("gradient"), Some(&serde_json::Value::Null));
    }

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

use crate::fonts::{FaceId, FontBook, Ink};
use crate::scene::{GlyphRun, Item, PathOp, Rect, Stroke};
use crate::subst::Rules;
use hwp_model::Equation;
use hwp_model::FontFace;
use std::collections::HashMap;
pub(crate) use ttoryeot_equation::baseline_fraction;
use ttoryeot_equation::{Face, FaceKind, Frame, Metrics, typeset};

type EquationKey = (String, String, u64, u64, u32);

#[derive(Default)]
pub(crate) struct EquationCache {
    frames: HashMap<EquationKey, Option<(Faces, Frame)>>,
}

impl EquationCache {
    fn ensure(&mut self, fonts: &mut FontBook, equation: &Equation) -> Option<&(Faces, Frame)> {
        let key = (
            equation.script.clone(),
            equation.font.clone(),
            equation.size.to_bits(),
            equation.baseline.to_bits(),
            equation.color,
        );
        self.frames
            .entry(key)
            .or_insert_with(|| {
                let faces = Faces::resolve(fonts, Rules::builtin(), &equation.font)?;
                let size = crate::layout::pt(equation.size).max(1.0);
                let mut painter = Painter::new(fonts, faces);
                let frame = typeset(equation, size, faces.pua, &mut painter)?;
                Some((faces, frame))
            })
            .as_ref()
    }

    pub(crate) fn measure(
        &mut self,
        fonts: &mut FontBook,
        equation: &Equation,
    ) -> Option<(f32, f32)> {
        let (_, frame) = self.ensure(fonts, equation)?;
        Some((frame.width.max(1.0), (frame.asc + frame.desc).max(1.0)))
    }

    pub(crate) fn baseline_ratio(&mut self, fonts: &mut FontBook, equation: &Equation) -> f32 {
        if equation.baseline > 0.0 && equation.baseline <= 100.0 {
            return baseline_fraction(equation);
        }
        if let Some((_, frame)) = self.ensure(fonts, equation) {
            let total = frame.asc + frame.desc;
            if total > 0.01 {
                return (frame.asc / total).clamp(0.1, 0.95);
            }
        }
        baseline_fraction(equation)
    }

    pub(crate) fn items(
        &mut self,
        fonts: &mut FontBook,
        equation: &Equation,
        rect: Rect,
    ) -> Vec<Item> {
        let ratio = self.baseline_ratio(fonts, equation);
        let Some((faces, frame)) = self.ensure(fonts, equation) else {
            return Vec::new();
        };
        Painter::new(fonts, *faces).ops(frame, rect, ratio, equation.color)
    }
}

#[derive(Clone, Copy)]
struct Faces {
    pua: bool,
    math: (FaceId, bool),
    math_bold: (FaceId, bool),
    italic: Option<(FaceId, bool)>,
    italic_bold: Option<(FaceId, bool)>,
    text: (FaceId, bool),
    text_bold: (FaceId, bool),
}

impl Faces {
    fn resolve(fonts: &FontBook, rules: &Rules, name: &str) -> Option<Self> {
        let pick = |names: &[&str], bold: bool| -> Option<(FaceId, bool)> {
            names
                .iter()
                .find_map(|candidate| fonts.find(candidate, bold))
        };
        let anything = || fonts.any_face().map(|id| (id, false));
        let equation = (!name.is_empty())
            .then(|| fonts.find(name, false))
            .flatten()
            .or_else(|| fonts.find("HyhwpEQ", false));
        let text_face = |bold: bool| {
            rules
                .resolve(
                    fonts,
                    &FontFace::new("한컴바탕".to_string()),
                    "hangul",
                    bold,
                )
                .or_else(|| {
                    pick(
                        &[
                            "Batang",
                            "바탕",
                            "NanumMyeongjo",
                            "AppleMyungjo",
                            "Liberation Serif",
                        ],
                        bold,
                    )
                })
                .or_else(anything)
        };
        let math = equation
            .or_else(|| {
                pick(
                    &[
                        "Times New Roman",
                        "Times",
                        "Liberation Serif",
                        "Nimbus Roman",
                    ],
                    false,
                )
            })
            .or_else(|| text_face(false))?;
        let math_bold = equation
            .map(|(id, _)| (id, false))
            .or_else(|| {
                pick(
                    &[
                        "Times New Roman Bold",
                        "Liberation Serif Bold",
                        "Nimbus Roman Bold",
                    ],
                    true,
                )
            })
            .unwrap_or(math);
        let italic = equation.or_else(|| {
            pick(
                &[
                    "Times New Roman Italic",
                    "Liberation Serif Italic",
                    "Nimbus Roman Italic",
                ],
                false,
            )
        });
        let italic_bold = equation.or_else(|| {
            pick(
                &[
                    "Times New Roman Bold Italic",
                    "Liberation Serif Bold Italic",
                    "Nimbus Roman Bold Italic",
                ],
                false,
            )
        });
        let text = text_face(false).unwrap_or(math);
        let text_bold = text_face(true).unwrap_or(text);
        Some(Self {
            math,
            math_bold,
            italic,
            italic_bold,
            text,
            text_bold,
            pua: equation.is_some(),
        })
    }

    fn of(&self, face: Face) -> (FaceId, bool, bool) {
        let (slot, synthetic) = match (face.kind, face.bold) {
            (FaceKind::Math, false) => (self.math, false),
            (FaceKind::Math, true) => (self.math_bold, false),
            (FaceKind::Italic, false) => match self.italic {
                Some(slot) => (slot, false),
                None => (self.math, true),
            },
            (FaceKind::Italic, true) => match self.italic_bold {
                Some(slot) => (slot, false),
                None => match self.italic {
                    Some(slot) => (slot, true),
                    None => (self.math_bold, true),
                },
            },
            (FaceKind::Text, false) => (self.text, false),
            (FaceKind::Text, true) => (self.text_bold, false),
        };
        (slot.0, slot.1, synthetic)
    }
}

struct Painter<'a> {
    fonts: &'a mut FontBook,
    faces: Faces,

    fallbacks: Vec<FaceId>,
}

fn is_stale(frame: &Frame, rect: Rect) -> bool {
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return true;
    }
    let height_ratio = (frame.asc + frame.desc) / rect.height;
    let width_ratio = frame.width / rect.width;
    height_ratio > 1.2 || height_ratio < 0.7 || width_ratio > 1.45 || width_ratio < 0.55
}

impl<'a> Painter<'a> {
    fn new(fonts: &'a mut FontBook, faces: Faces) -> Self {
        let rules = Rules::builtin();
        let fallbacks = rules
            .fallback_glyph
            .iter()
            .chain(&rules.fallback_serif)
            .chain(&rules.fallback_gothic)
            .filter_map(|name| fonts.find(name, false).map(|(id, _)| id))
            .collect();

        Self {
            fonts,
            faces,
            fallbacks,
        }
    }

    fn select(&mut self, text: &str, face: Face) -> (FaceId, bool, bool) {
        let (id, bold, synthetic) = self.faces.of(face);
        if text
            .chars()
            .all(|character| self.fonts.glyph(id, character).is_some())
        {
            return (id, bold, synthetic);
        }
        for fallback in &self.fallbacks {
            let fallback = *fallback;
            if text
                .chars()
                .all(|character| self.fonts.glyph(fallback, character).is_some())
            {
                return (fallback, false, false);
            }
        }
        (id, bold, synthetic)
    }

    fn ops(&mut self, frame: &Frame, rect: Rect, scale_y_baseline: f32, color: u32) -> Vec<Item> {
        let stale = is_stale(frame, rect);
        let (scale, left, base) = if stale {
            (1.0, rect.x, rect.y + frame.asc)
        } else {
            let scale = if rect.width > 0.0 {
                (rect.width / frame.width).clamp(0.8, 1.25)
            } else {
                1.0
            };
            (
                scale,
                rect.x + ((rect.width - frame.width * scale) / 2.0).max(0.0),
                rect.y + rect.height * scale_y_baseline,
            )
        };
        let mut items = Vec::new();
        for run in &frame.runs {
            if run.text.is_empty() {
                continue;
            }
            let (face, real_bold, synthetic_italic) = self.select(&run.text, run.face);
            let mut glyphs = Vec::new();
            let mut text = String::new();
            let mut ranges = Vec::new();
            let mut x = 0.0f32;
            for character in run.text.chars() {
                let Some(info) = self.fonts.glyph(face, character) else {
                    continue;
                };
                let start = text.len();
                text.push(character);
                ranges.push(start..text.len());
                glyphs.push((info.glyph, x));
                x += info.advance * run.size;
            }
            if glyphs.is_empty() {
                continue;
            }
            let baseline = base + run.y;
            let stroke = (run.face.bold && !real_bold).then_some(run.size * 0.02);
            if (run.vs - 1.0).abs() > 1e-4 {
                items.push(Item::Transform([
                    1.0,
                    0.0,
                    0.0,
                    run.vs,
                    0.0,
                    baseline * (1.0 - run.vs),
                ]));
            }
            items.push(Item::Glyphs(Box::new(GlyphRun {
                face,
                size: run.size,
                origin: (left + run.x * scale, baseline),
                scale_x: scale,
                pdf_character_spacing: None,
                italic: synthetic_italic,
                bold_stroke: stroke,
                color,
                glyphs,
                text,
                ranges,
            })));
            if (run.vs - 1.0).abs() > 1e-4 {
                items.push(Item::Pop);
            }
        }
        for rule in &frame.rules {
            if rule.width <= 0.0 || rule.height <= 0.0 {
                continue;
            }
            let area = Rect::new(
                left + rule.x * scale,
                base + rule.y,
                rule.width * scale,
                rule.height,
            );
            items.push(Item::FillRect {
                rect: area,
                color,
                alpha: 1.0,
            });
        }
        for seg in &frame.segs {
            let a = (left + seg.a.0 * scale, base + seg.a.1);
            let b = (left + seg.b.0 * scale, base + seg.b.1);
            items.push(Item::Stroke {
                path: vec![PathOp::Move(a.0, a.1), PathOp::Line(b.0, b.1)],
                stroke: Box::new(Stroke {
                    width: seg.width,
                    color,
                    dash: Vec::new(),
                }),
            });
        }
        items
    }
}

impl Metrics for Painter<'_> {
    fn width(&mut self, text: &str, face: Face, size: f32) -> f32 {
        let (id, _, _) = self.select(text, face);
        let mut width = 0.0;
        for character in text.chars() {
            if let Some(info) = self.fonts.glyph(id, character) {
                width += info.advance;
            }
        }
        width * size
    }

    fn ink(&mut self, text: &str, face: Face, size: f32) -> Ink {
        let (id, _, _) = self.select(text, face);
        let ink = self.fonts.ink(id, text);
        Ink {
            min_x: ink.min_x * size,
            max_x: ink.max_x * size,
            min_y: ink.min_y * size,
            max_y: ink.max_y * size,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Faces, Painter};
    use crate::fonts::FontBook;
    use ttoryeot_equation::{Face, FaceKind, Metrics};

    #[test]
    fn measures_with_the_face_that_paints() {
        let mut fonts = FontBook::scan(&["../assets/fonts/LiberationSans-Regular.ttf".into()]);
        let real = fonts.any_face().expect("Liberation Sans");
        let missing = (real + 1, false);
        let mut painter = Painter {
            fonts: &mut fonts,
            faces: Faces {
                pua: false,
                math: missing,
                math_bold: missing,
                italic: None,
                italic_bold: None,
                text: missing,
                text_bold: missing,
            },
            fallbacks: vec![real],
        };
        let face = Face {
            kind: FaceKind::Math,
            bold: false,
        };
        assert!(painter.width("x", face, 10.0) > 0.0);
        let ink = painter.ink("x", face, 10.0);
        assert!(ink.max_x > ink.min_x);
    }
}

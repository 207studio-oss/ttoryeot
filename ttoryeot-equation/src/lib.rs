#![forbid(unsafe_code)]

mod layout;
mod script;

use hwp_model::Equation;
pub use layout::{Frame, Rule, Run, Seg};
pub use script::{Face, FaceKind};
use script::{Glyphs, Parser, tokenize};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ink {
    pub min_x: f32,
    pub max_x: f32,
    pub min_y: f32,
    pub max_y: f32,
}

impl Ink {
    pub fn width(&self) -> f32 {
        self.max_x - self.min_x
    }

    pub fn height(&self) -> f32 {
        self.max_y - self.min_y
    }

    pub fn mid_y(&self) -> f32 {
        (self.min_y + self.max_y) / 2.0
    }
}

pub trait Metrics {
    fn width(&mut self, text: &str, face: Face, size: f32) -> f32;
    fn ink(&mut self, text: &str, face: Face, size: f32) -> Ink;
}

pub fn baseline_fraction(equation: &Equation) -> f32 {
    if equation.baseline > 0.0 && equation.baseline <= 100.0 {
        equation.baseline as f32 / 100.0
    } else {
        0.85
    }
}

pub fn typeset(
    equation: &Equation,
    size: f32,
    pua: bool,
    metrics: &mut impl Metrics,
) -> Option<Frame> {
    let glyphs = Glyphs::new(pua);
    let nodes = Parser::new(tokenize(&equation.script), glyphs).parse_all()?;
    let frame = layout::Layout { metrics, glyphs }.seq(&nodes, size);
    (frame.width > 0.01).then_some(frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Counting {
        widths: usize,
    }

    impl Metrics for Counting {
        fn width(&mut self, text: &str, face: Face, size: f32) -> f32 {
            self.widths += 1;
            let advance = if face.kind == FaceKind::Text {
                1.0
            } else {
                0.5
            };
            text.chars().count() as f32 * advance * size
        }

        fn ink(&mut self, _text: &str, _face: Face, size: f32) -> Ink {
            Ink {
                min_x: 0.0,
                max_x: 0.5 * size,
                min_y: -0.2 * size,
                max_y: 0.7 * size,
            }
        }
    }

    fn set(script: &str, pua: bool, metrics: &mut Counting) -> Frame {
        let equation = Equation {
            script: script.to_string(),
            ..Equation::default()
        };
        typeset(&equation, 10.0, pua, metrics).unwrap()
    }

    #[test]
    fn grid_work_follows_cells_and_columns_not_their_product() {
        let script = format!("x{}{}y", "&".repeat(128_000), "#".repeat(128_000));
        let mut metrics = Counting::default();
        let frame = set(&script, false, &mut metrics);
        assert_eq!(metrics.widths, 2);
        assert_eq!(frame.runs.len(), 2);
    }

    #[test]
    fn grid_columns_start_after_the_widest_cell_before_them() {
        let frame = set("matrix{a & bb & c # ddd}", false, &mut Counting::default());
        let starts: Vec<f32> = frame.runs.iter().map(|run| run.x).collect();
        assert_eq!(starts, vec![5.0, 23.0, 41.0, 0.0]);
    }

    #[test]
    fn greek_variants_have_distinct_unicode_glyphs() {
        for (script, expected) in [("phi - varphi", "φ−ϕ"), ("epsilon - varepsilon", "ε−ϵ")]
        {
            let frame = set(script, false, &mut Counting::default());
            let drawn: String = frame.runs.iter().map(|run| run.text.as_str()).collect();
            assert_eq!(drawn, expected, "{script}");
        }
    }

    #[test]
    fn fraction_scripts_have_vertical_clearance() {
        let frame = set("x^{a over b}_{c over d}", false, &mut Counting::default());
        let b = frame.runs.iter().find(|run| run.text == "b").unwrap();
        let c = frame.runs.iter().find(|run| run.text == "c").unwrap();
        let sup_bottom = b.y + 0.2 * b.size;
        let sub_top = c.y - 0.8 * c.size;
        assert!(sup_bottom < sub_top, "{sup_bottom} >= {sub_top}");
    }

    #[test]
    fn named_fences_draw_their_glyphs() {
        for script in ["lfloor x rfloor", "left lfloor x right rfloor"] {
            let frame = set(script, false, &mut Counting::default());
            let drawn: Vec<&str> = frame.runs.iter().map(|run| run.text.as_str()).collect();
            assert_eq!(drawn, vec!["⌊", "x", "⌋"], "{script}");
        }
    }

    #[test]
    fn named_and_typed_symbols_set_alike() {
        for pua in [false, true] {
            for (name, glyph) in script::SYMBOLS {
                let typed = set(&format!("a {glyph} b"), pua, &mut Counting::default());
                let named = set(&format!("a {name} b"), pua, &mut Counting::default());
                assert_eq!(typed.width, named.width, "{name} {glyph} pua={pua}");
            }
        }
    }
}

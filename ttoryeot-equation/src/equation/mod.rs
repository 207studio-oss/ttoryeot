mod layout;
mod script;

use hwp_model::Equation;
use hwp_model::geometry::{Ink, pt};
use layout::Layout;
use script::{Glyphs, Parser, tokenize};

pub use layout::{Frame, Rule, Run, Seg};
pub use script::{Face, FaceKind};

pub trait Metrics {
    fn advance(&mut self, text: &str, face: Face) -> f32;
    fn ink(&mut self, text: &str, face: Face) -> Ink;
}

pub fn layout(equation: &Equation, pua: bool, metrics: &mut dyn Metrics) -> Option<Frame> {
    let size = pt(equation.size).max(1.0);
    let glyphs = Glyphs::new(pua);
    let tokens = tokenize(&equation.script);
    let nodes = Parser::new(tokens, glyphs).parse_all()?;
    let frame = Layout { metrics, glyphs }.seq(&nodes, size);
    if frame.width <= 0.01 {
        return None;
    }
    Some(frame)
}

pub type HwpUnit = f64;
pub type Point = [HwpUnit; 2];
pub type Rect = [Point; 2];
pub type Transform = [HwpUnit; 6];

pub fn pt(value: f64) -> f32 {
    (value / 100.0) as f32
}

pub fn mm(value: f64) -> f32 {
    (value * 72.0 / 25.4) as f32
}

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

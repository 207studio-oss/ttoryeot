use crate::fonts::FaceId;
use std::ops::Range;
use std::sync::Arc;

#[derive(Clone)]
pub struct Page {
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub items: Vec<Item>,
}

impl Page {
    pub fn content_scale(&self) -> f32 {
        if self.scale.is_finite() && self.scale > 0.0 {
            self.scale
        } else {
            1.0
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }
}

#[derive(Clone, Copy, Debug)]
pub enum PathOp {
    Move(f32, f32),
    Line(f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

#[derive(Clone, Debug)]
pub struct Stroke {
    pub width: f32,
    pub color: u32,
    pub dash: Vec<f32>,
}

#[derive(Clone)]
pub struct GlyphRun {
    pub face: FaceId,
    pub size: f32,
    pub origin: (f32, f32),
    pub scale_x: f32,
    pub pdf_character_spacing: Option<f32>,
    pub italic: bool,
    pub bold_stroke: Option<f32>,
    pub color: u32,
    pub glyphs: Vec<(u32, f32)>,
    pub text: String,
    pub ranges: Vec<Range<usize>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ImageEffect {
    #[default]
    None,
    GrayScale,
    BlackWhite,
}

impl ImageEffect {
    pub fn from_name(name: &str) -> Self {
        match name {
            "GRAY_SCALE" => Self::GrayScale,
            "BLACK_WHITE" => Self::BlackWhite,
            _ => Self::None,
        }
    }

    pub fn apply_rgb(self, rgb: u32) -> u32 {
        match self {
            Self::None => rgb,
            Self::GrayScale | Self::BlackWhite => {
                let r = (rgb >> 16) & 0xFF;
                let g = (rgb >> 8) & 0xFF;
                let b = rgb & 0xFF;
                let mut y = (77 * r + 150 * g + 29 * b + 128) >> 8;
                if self == Self::BlackWhite {
                    y = if y >= 128 { 255 } else { 0 };
                }
                (y << 16) | (y << 8) | y
            }
        }
    }
}

#[derive(Clone)]
pub enum ImageData {
    Png(Arc<Vec<u8>>),
    Jpeg(Arc<Vec<u8>>),
    Gif(Arc<Vec<u8>>),
    Webp(Arc<Vec<u8>>),
    Bmp(Arc<Vec<u8>>),
    Filtered {
        source: Arc<ImageData>,
        effect: ImageEffect,
    },
}

#[derive(Clone)]
pub struct LinearFill {
    pub rect: Rect,
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub stops: Vec<(f32, u32)>,
}

#[derive(Clone)]
pub enum Item {
    Glyphs(Box<GlyphRun>),
    FillRect {
        rect: Rect,
        color: u32,
        alpha: f32,
    },
    Fill {
        path: Vec<PathOp>,
        color: u32,
        alpha: f32,
    },
    FillEvenOdd {
        path: Vec<PathOp>,
        color: u32,
        alpha: f32,
    },
    Stroke {
        path: Vec<PathOp>,
        stroke: Box<Stroke>,
    },
    LinearFill(Box<LinearFill>),
    Image {
        data: Arc<ImageData>,
        rect: Rect,
    },
    Clip(Rect),
    Transform([f32; 6]),
    Pop,
}

pub fn rect_path(rect: Rect) -> Vec<PathOp> {
    vec![
        PathOp::Move(rect.x, rect.y),
        PathOp::Line(rect.right(), rect.y),
        PathOp::Line(rect.right(), rect.bottom()),
        PathOp::Line(rect.x, rect.bottom()),
        PathOp::Close,
    ]
}

#[cfg(test)]
mod tests {
    use super::{Item, Page};

    #[test]
    fn scene_item_is_compact() {
        assert!(
            std::mem::size_of::<Item>() <= 40,
            "scene::Item size regressed to {} bytes",
            std::mem::size_of::<Item>()
        );
    }

    #[test]
    fn content_scale_is_finite_and_positive() {
        for (scale, expected) in [
            (0.8, 0.8),
            (0.0, 1.0),
            (-2.0, 1.0),
            (f32::NAN, 1.0),
            (f32::INFINITY, 1.0),
        ] {
            let page = Page {
                width: 1.0,
                height: 1.0,
                scale,
                items: Vec::new(),
            };
            assert_eq!(page.content_scale(), expected, "{scale}");
        }
    }
}

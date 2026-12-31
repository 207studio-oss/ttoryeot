use crate::model::{Point, Rect, Transform};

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

#[derive(Clone, Copy)]
pub struct Affine {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub tx: f64,
    pub ty: f64,
}

impl Affine {
    pub const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    pub fn concatenating(self, other: Self) -> Self {
        Self {
            a: self.a * other.a + self.b * other.c,
            b: self.a * other.b + self.b * other.d,
            c: self.c * other.a + self.d * other.c,
            d: self.c * other.b + self.d * other.d,
            tx: self.tx * other.a + self.ty * other.c + other.tx,
            ty: self.tx * other.b + self.ty * other.d + other.ty,
        }
    }

    pub fn apply(self, point: Point) -> Point {
        [
            self.a * point[0] + self.c * point[1] + self.tx,
            self.b * point[0] + self.d * point[1] + self.ty,
        ]
    }

    pub fn is_usable(self) -> bool {
        [self.a, self.b, self.c, self.d, self.tx, self.ty]
            .iter()
            .all(|value| value.is_finite() && value.abs() < 1e9)
    }

    pub fn to_model(self) -> Transform {
        [self.a, self.b, self.c, self.d, self.tx, self.ty]
    }

    pub fn turns_axes(self) -> bool {
        self.b != 0.0 || self.c != 0.0 || self.a < 0.0 || self.d < 0.0
    }
}

#[derive(Clone, Copy)]
pub enum MatrixStep {
    Translation(Affine),
    Scale(Affine),
    Rotation(Affine),
}

pub fn compose_matrix(steps: impl IntoIterator<Item = MatrixStep>) -> Option<Affine> {
    let mut transform: Option<Affine> = None;
    let mut scale: Option<Affine> = None;
    for step in steps {
        match step {
            MatrixStep::Translation(matrix) => transform = Some(matrix),
            MatrixStep::Scale(matrix) => scale = Some(matrix),
            MatrixStep::Rotation(rotation) => {
                if let (Some(base), Some(scale)) = (transform, scale) {
                    transform = Some(scale.concatenating(rotation).concatenating(base));
                }
                scale = None;
            }
        }
    }
    transform.filter(|matrix| matrix.is_usable())
}

pub fn transformed_frame(width: f64, height: f64, matrix: Affine) -> Rect {
    let corners =
        [[0.0, 0.0], [width, 0.0], [0.0, height], [width, height]].map(|point| matrix.apply(point));
    let min_x = corners
        .iter()
        .map(|point| point[0])
        .fold(f64::INFINITY, f64::min);
    let min_y = corners
        .iter()
        .map(|point| point[1])
        .fold(f64::INFINITY, f64::min);
    let max_x = corners
        .iter()
        .map(|point| point[0])
        .fold(f64::NEG_INFINITY, f64::max);
    let max_y = corners
        .iter()
        .map(|point| point[1])
        .fold(f64::NEG_INFINITY, f64::max);
    [[min_x, min_y], [max_x - min_x, max_y - min_y]]
}

pub fn layout_extent(declared: f64, current: f64, resize: Option<(f64, f64)>) -> f64 {
    if !current.is_finite() || current <= 0.0 {
        return declared;
    }
    if declared > 0.0 {
        if let Some((original, extent)) = resize {
            if original > 0.0
                && extent > 0.0
                && (extent - original).abs() >= 1.0
                && (extent - declared).abs() < (extent - current).abs()
            {
                return declared;
            }
        }
    }
    current
}

#[cfg(test)]
mod tests {
    use super::{compose_matrix, layout_extent, Affine, MatrixStep};

    #[test]
    fn composes_scale_and_rotation_pairs_onto_the_translation() {
        let translation = Affine {
            tx: 10.0,
            ty: 20.0,
            ..Affine::IDENTITY
        };
        let scale = Affine {
            a: 2.0,
            d: 3.0,
            ..Affine::IDENTITY
        };
        let quarter_turn = Affine {
            a: 0.0,
            b: 1.0,
            c: -1.0,
            d: 0.0,
            ..Affine::IDENTITY
        };
        let composed = compose_matrix([
            MatrixStep::Translation(translation),
            MatrixStep::Scale(scale),
            MatrixStep::Rotation(quarter_turn),
            MatrixStep::Rotation(quarter_turn),
        ])
        .unwrap();
        assert_eq!(composed.apply([1.0, 1.0]), [7.0, 22.0]);
        assert!(compose_matrix([MatrixStep::Scale(scale)]).is_none());
        let unusable = Affine {
            tx: f64::INFINITY,
            ..Affine::IDENTITY
        };
        assert!(compose_matrix([MatrixStep::Translation(unusable)]).is_none());
    }

    #[test]
    fn distinguishes_final_resize_from_auto_growth() {
        assert_eq!(
            layout_extent(27562.0, 15588.0, Some((15588.0, 27564.18))),
            27562.0
        );
        assert_eq!(
            layout_extent(1500.0, 2100.0, Some((1500.0, 1500.0))),
            2100.0
        );
        assert_eq!(
            layout_extent(1500.0, 2100.0, Some((1000.0, 2100.4))),
            2100.0
        );
    }
}

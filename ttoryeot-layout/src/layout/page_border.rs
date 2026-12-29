use super::{Renderer, body_rect, page_variant, pt};
use crate::scene::Rect;
use hwp_model::{Border, Page, PageBorderFill, Section};

fn visible(side: &Border) -> bool {
    side.width > 0.0 && !matches!(side.border_type.as_str(), "" | "NONE")
}

fn page_rects(page: &Page, spec: &PageBorderFill) -> Option<(Rect, Rect)> {
    let paper = Rect::new(0.0, 0.0, pt(page.width), pt(page.height));
    if !paper.width.is_finite()
        || !paper.height.is_finite()
        || paper.width <= 0.0
        || paper.height <= 0.0
    {
        return None;
    }
    let offsets = &spec.offsets;
    let (left, top, right, bottom) = if spec.text_border == "PAPER" {
        (
            pt(offsets.left),
            pt(offsets.top),
            pt(page.width - offsets.right),
            pt(page.height - offsets.bottom),
        )
    } else {
        let header = if spec.header_inside { 0.0 } else { page.header };
        let footer = if spec.footer_inside { 0.0 } else { page.footer };
        (
            pt(page.margin_left + page.gutter) - pt(offsets.left),
            pt(page.margin_top + header) - pt(offsets.top),
            pt(page.width - page.margin_right) + pt(offsets.right),
            pt(page.height - page.margin_bottom - footer) + pt(offsets.bottom),
        )
    };
    let left = left.clamp(0.0, paper.width);
    let top = top.clamp(0.0, paper.height);
    let right = right.clamp(0.0, paper.width);
    let bottom = bottom.clamp(0.0, paper.height);
    if !(left < right && top < bottom) {
        return None;
    }
    let border = Rect::new(left, top, right - left, bottom - top);
    let area = match spec.fill_area.as_str() {
        "PAGE" => {
            let body = body_rect(page);
            Rect::new(
                body.x,
                pt(page.margin_top),
                body.width,
                pt(page.height - page.margin_top - page.margin_bottom).max(0.0),
            )
        }
        "BORDER" => border,
        _ => paper,
    };
    Some((border, area))
}

impl Renderer<'_> {
    pub(super) fn draw_page_border(&mut self, section: &Section, odd: bool) {
        let Some(spec) = page_variant(&section.page_border_fills, odd, |spec| &spec.kind) else {
            return;
        };
        let Some(&fill) = self.border_fills.get(&spec.border_fill_id) else {
            return;
        };
        if fill.fill_color.is_none()
            && fill.gradation.is_none()
            && ![&fill.top, &fill.bottom, &fill.left, &fill.right]
                .into_iter()
                .any(visible)
        {
            return;
        }
        let Some((border, area)) = page_rects(&section.page, spec) else {
            return;
        };
        let behind = self.behind;
        self.behind = true;
        if let Some(gradient) = &fill.gradation {
            self.gradient_fill(area, fill.fill_color, gradient);
        } else if let Some(color) = fill.fill_color {
            self.fill(area, color, 1.0);
        }
        let (l, t, r, b) = (border.x, border.y, border.right(), border.bottom());
        for (side, from, to) in [
            (&fill.top, (l, t), (r, t)),
            (&fill.bottom, (l, b), (r, b)),
            (&fill.left, (l, t), (l, b)),
            (&fill.right, (r, t), (r, b)),
        ] {
            if visible(side) {
                self.border_line(side, from, to);
            }
        }
        self.behind = behind;
    }
}

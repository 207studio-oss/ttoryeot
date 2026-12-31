use super::object::page_frame_items;
use super::{Renderer, body_rect, pt};
use crate::scene::Rect;
use hwp_model::{Border, BorderFill, Page, PageBorderFill, Section};

pub(super) fn visible(side: &Border) -> bool {
    side.width > 0.0 && !matches!(side.border_type.as_str(), "" | "NONE")
}

fn has_visible_fill(fill: &BorderFill) -> bool {
    fill.fill_color.is_some()
        || fill.gradation.is_some()
        || fill.image_fill.is_some()
        || [&fill.top, &fill.bottom, &fill.left, &fill.right]
            .into_iter()
            .any(visible)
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
        let parity = if odd { "ODD" } else { "EVEN" };
        let fills = &self.border_fills;
        let Some((spec, fill)) = section
            .page_border_fills
            .iter()
            .rev()
            .filter(|spec| spec.kind == parity)
            .find_map(|spec| {
                let fill = *fills.get(&spec.border_fill_id)?;
                has_visible_fill(fill).then_some((spec, fill))
            })
            .or_else(|| {
                section
                    .page_border_fills
                    .iter()
                    .filter(|spec| spec.kind == "BOTH")
                    .find_map(|spec| {
                        let fill = *fills.get(&spec.border_fill_id)?;
                        has_visible_fill(fill).then_some((spec, fill))
                    })
            })
        else {
            return;
        };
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
        if let Some(image) = &fill.image_fill {
            self.image_fill(image, area);
        }
        let mut items = Vec::new();
        let sides = [&fill.top, &fill.bottom, &fill.left, &fill.right];
        page_frame_items(
            sides.map(|side| visible(side).then_some(side)),
            border,
            &mut items,
        );
        for item in items {
            self.add(item);
        }
        self.behind = behind;
    }
}

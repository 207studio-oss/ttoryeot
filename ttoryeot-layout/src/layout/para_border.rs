use super::object::{Edge, LineGrid, frame_items};
use super::page_border::visible;
use super::{Renderer, pt};
use crate::scene::Rect;
use hwp_model::{BorderFill, ParaPr};

pub(super) struct PendingParaBorder<'a> {
    page: usize,
    behind: bool,
    insert_at: usize,
    border_fill_id: i32,
    fill: &'a BorderFill,
    connect: bool,
    ignore_margin: bool,
    rect: Rect,
    draw_top: bool,
    draw_bottom: bool,
}

fn fragment_rect(pp: &ParaPr, line: Rect) -> Rect {
    let offsets = &pp.border_offsets;
    let (margin_left, margin_right) = if pp.ignore_margin {
        (0.0, 0.0)
    } else {
        (pt(pp.margin_left), pt(pp.margin_right))
    };
    let left = line.x + margin_left - pt(offsets.left).max(0.0);
    let right = line.right() - margin_right + pt(offsets.right).max(0.0);
    let top = line.y - pt(offsets.top).max(0.0);
    let bottom = line.bottom() + pt(offsets.bottom).max(0.0);
    Rect::new(left, top, (right - left).max(0.0), (bottom - top).max(0.0))
}

impl<'a> Renderer<'a> {
    pub(super) fn visible_fill(&self, id: i32) -> Option<&'a BorderFill> {
        if id == 0 {
            return None;
        }
        self.border_fills.get(&id).copied().filter(|fill| {
            fill.fill_color.is_some()
                || fill.gradation.is_some()
                || [&fill.left, &fill.right, &fill.top, &fill.bottom]
                    .into_iter()
                    .any(visible)
        })
    }

    pub(super) fn box_fill(&mut self, fill: &BorderFill, rect: Rect, edges: (Edge, Edge)) {
        match &fill.gradation {
            Some(gradient) => self.gradient_fill(rect, fill.fill_color, gradient),
            None => {
                if let Some(color) = fill.fill_color {
                    self.fill(rect, color, 1.0);
                }
            }
        }
        let mut items = Vec::new();
        frame_items(
            fill,
            rect,
            LineGrid::Scaled,
            edges,
            [[false; 2]; 2],
            [[false; 2]; 2],
            [None; 2],
            [[None; 2]; 2],
            &mut items,
        );
        for item in items {
            self.add(item);
        }
    }

    pub(super) fn extend_para_border(
        &mut self,
        fill: &'a BorderFill,
        pp: &ParaPr,
        line: Rect,
        (first_line, last_line): (bool, bool),
        opened_at: &mut Option<(usize, usize)>,
    ) {
        let Some(page) = self.page else {
            return;
        };
        let rect = fragment_rect(pp, line);
        let here = (page, self.column);
        let continues = *opened_at == Some(here);
        let behind = self.behind;
        let joined = self.para_border.as_mut().filter(|pending| {
            continues
                || (opened_at.is_none()
                    && pending.connect
                    && pp.connect
                    && pending.page == page
                    && pending.behind == behind
                    && pending.border_fill_id == pp.border_fill_id_ref
                    && pending.ignore_margin == pp.ignore_margin
                    && (pending.rect.x - rect.x).abs() < 0.05
                    && (pending.rect.width - rect.width).abs() < 0.05
                    && rect.y >= pending.rect.y - 0.5)
        });
        *opened_at = Some(here);
        if let Some(pending) = joined {
            let bottom = pending.rect.bottom().max(rect.bottom());
            pending.rect.height = bottom - pending.rect.y;
            pending.draw_bottom = last_line;
            return;
        }
        self.flush_para_border();
        let out = &self.pages[page];
        self.para_border = Some(PendingParaBorder {
            page,
            behind,
            insert_at: if behind {
                out.back.len()
            } else {
                out.items.len()
            },
            border_fill_id: pp.border_fill_id_ref,
            fill,
            connect: pp.connect,
            ignore_margin: pp.ignore_margin,
            rect,
            draw_top: first_line,
            draw_bottom: last_line,
        });
    }

    pub(super) fn flush_para_border(&mut self) {
        let Some(pending) = self.para_border.take() else {
            return;
        };
        let saved = (self.page, self.behind);
        self.page = Some(pending.page);
        self.behind = pending.behind;
        let len = |renderer: &Self| {
            let out = &renderer.pages[pending.page];
            if pending.behind {
                out.back.len()
            } else {
                out.items.len()
            }
        };
        let start = len(self);
        let edge = |drawn: bool| if drawn { Edge::Drawn } else { Edge::Hidden };
        self.box_fill(
            pending.fill,
            pending.rect,
            (edge(pending.draw_top), edge(pending.draw_bottom)),
        );
        let added = len(self) - start;
        let out = &mut self.pages[pending.page];
        out.decor += added;
        let items = if pending.behind {
            &mut out.back
        } else {
            &mut out.items
        };
        let at = pending.insert_at.min(start);
        items[at..].rotate_right(added);
        (self.page, self.behind) = saved;
    }

    pub(super) fn isolated_borders(&mut self, draw: impl FnOnce(&mut Self)) {
        let outer = self.para_border.take();
        draw(self);
        self.flush_para_border();
        self.para_border = outer;
    }
}

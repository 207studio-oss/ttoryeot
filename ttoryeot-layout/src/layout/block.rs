use super::record::{self, Flags};
use super::{Renderer, object_margins, object_pos};
use crate::components::Kind;
use hwp_model::{LineSeg, Paragraph, Section};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) type Lines = BTreeMap<usize, BTreeSet<usize>>;

#[derive(Clone, Copy)]
pub(super) struct FragmentLimits {
    pub first: f64,
    pub rest: f64,
    pub after_last: f64,
}

#[derive(Clone)]
pub(crate) struct BlockParagraph<'a> {
    pub start: f64,
    pub segs: Cow<'a, [LineSeg]>,
}

#[derive(Clone)]
pub(crate) struct Block<'a> {
    pub paragraphs: Vec<BlockParagraph<'a>>,
}

impl<'a> Block<'a> {
    pub fn stored(paragraphs: &'a [Paragraph]) -> Self {
        Self {
            paragraphs: paragraphs
                .iter()
                .map(|para| BlockParagraph {
                    start: 0.0,
                    segs: Cow::Borrowed(para.line_segs.as_slice()),
                })
                .collect(),
        }
    }

    pub fn bottom(&self) -> Option<f64> {
        self.paragraphs
            .iter()
            .flat_map(|para| para.segs.iter())
            .map(|seg| seg.vertpos + seg.vertsize)
            .reduce(f64::max)
    }

    pub(super) fn fragments(
        &mut self,
        source: &[Paragraph],
        limits: Option<FragmentLimits>,
    ) -> Vec<Lines> {
        let mut out = vec![Lines::new()];
        let mut stored_last: Option<(usize, f64, f64)> = None;
        let mut shift = 0.0;
        for (pi, (para, resolved)) in source.iter().zip(&mut self.paragraphs).enumerate() {
            for li in 0..resolved.segs.len() {
                let stored = para
                    .line_segs
                    .get(li)
                    .map(|seg| (seg.vertpos, seg.horzpos, seg.flags));
                let seg = &resolved.segs[li];
                let (top, size) = (seg.vertpos, seg.vertsize);
                let same_line_split = stored.zip(stored_last).is_some_and(
                    |((at, horz, flags), (last_pi, last_at, last_horz))| {
                        pi == last_pi
                            && (at - last_at).abs() <= 0.5
                            && (horz > last_horz + 0.5 || flags & 0x10000 != 0)
                            && flags & 1 == 0
                    },
                );
                if !same_line_split
                    && stored.is_some_and(|(at, _, _)| {
                        stored_last.is_some_and(|(_, last, _)| at <= last + 0.5)
                    })
                {
                    out.push(Lines::new());
                    shift = 0.0;
                } else if let Some(limits) = limits {
                    let mut limit = if out.len() == 1 {
                        limits.first
                    } else {
                        limits.rest
                    };
                    if pi + 1 == source.len() && li + 1 == resolved.segs.len() {
                        limit -= limits.after_last;
                    }
                    if top - shift + size > limit
                        && out.last().is_some_and(|lines| !lines.is_empty())
                    {
                        out.push(Lines::new());
                        shift = top;
                    }
                }
                if shift != 0.0 {
                    resolved.segs.to_mut()[li].vertpos -= shift;
                }
                if let Some(lines) = out.last_mut() {
                    lines.entry(pi).or_default().insert(li);
                }
                if let Some((at, horz, _)) = stored {
                    stored_last = Some((pi, at, horz));
                }
            }
        }
        out
    }
}

const MARGIN_BLIND_ALLOWANCE: f64 = 50.0;

fn margin_blind_width(para: &Paragraph) -> Option<f64> {
    let first = para.line_segs.first()?;
    para.runs
        .iter()
        .flat_map(|run| &run.items)
        .find_map(|item| {
            let pos = object_pos(item);
            let margins = object_margins(item);
            let blind = !pos.treat_as_char
                && pos.text_wrap == "SQUARE"
                && pos.horz_align == "LEFT"
                && pos.horz_offset > 0.0
                && margins.left > 0.0
                && first.horzpos == 0.0
                && first.horzsize == pos.horz_offset;
            blind.then_some(pos.horz_offset - margins.left)
        })
}

impl<'a> Renderer<'a> {
    pub(super) fn resolve_segs(
        &mut self,
        para: &'a Paragraph,
        width: f64,
        start: f64,
    ) -> Cow<'a, [LineSeg]> {
        if para.line_segs.is_empty() {
            return Cow::Owned(self.flow_segs(para, width, start));
        }
        let Some(blind) = margin_blind_width(para) else {
            return Cow::Borrowed(para.line_segs.as_slice());
        };
        let pp = self.para_pr(para.para_pr_id);
        let flowed = self.flow_segs(
            para,
            blind + MARGIN_BLIND_ALLOWANCE + pp.margin_left + pp.margin_right,
            para.line_segs[0].vertpos,
        );
        Cow::Owned(
            flowed
                .into_iter()
                .enumerate()
                .map(|(index, seg)| match para.line_segs.get(index) {
                    Some(stored) => LineSeg {
                        textpos: seg.textpos,
                        ..stored.clone()
                    },
                    None => seg,
                })
                .collect(),
        )
    }

    pub(super) fn measure_block(
        &mut self,
        paragraphs: &'a [Paragraph],
        width: f64,
        offsets: &[f64],
    ) -> Block<'a> {
        let mut cursor = 0.0f64;
        let paragraphs = paragraphs
            .iter()
            .enumerate()
            .map(|(index, para)| {
                let pp = self.para_pr(para.para_pr_id);
                let start = cursor.max(0.0) + pp.prev;
                let mut segs = self.resolve_segs(para, width, start);
                let offset = offsets.get(index).copied().unwrap_or(0.0);
                if offset != 0.0 && !para.line_segs.is_empty() {
                    for seg in segs.to_mut() {
                        seg.vertpos += offset;
                    }
                }
                if let Some(last) = segs.last() {
                    cursor = last.vertpos + last.vertsize + last.spacing + pp.next;
                }
                BlockParagraph { start, segs }
            })
            .collect();
        Block { paragraphs }
    }

    pub(super) fn recorded(&mut self, para: &'a Paragraph, lay: impl FnOnce(&mut Self)) {
        if !self.rec.on {
            lay(self);
            return;
        }
        let text = record::paragraph_text(para);
        self.rec
            .begin(Kind::Paragraph, "문단", &text, Flags::default());
        self.rec
            .set_content(record::paragraph_content(para), para.origin);
        lay(self);
        self.rec.markers(&record::controls(para));
        self.rec.end();
    }

    pub(super) fn draw_resolved(
        &mut self,
        para: &'a Paragraph,
        segs: &[LineSeg],
        origin: (f32, f32),
        width: f32,
        section: &'a Section,
        lines: Option<&BTreeSet<usize>>,
    ) {
        self.recorded(para, |renderer| {
            renderer.layout_lines(
                para, segs, false, origin, width, section, false, &mut -1.0, lines,
            );
        });
    }

    pub(super) fn draw_block(
        &mut self,
        paragraphs: &'a [Paragraph],
        block: &Block<'a>,
        origin: (f32, f32),
        width: f32,
        section: &'a Section,
    ) {
        self.isolated_borders(|renderer| {
            for (para, resolved) in paragraphs.iter().zip(&block.paragraphs) {
                renderer.draw_resolved(para, &resolved.segs, origin, width, section, None);
            }
        });
    }
}

use hwp_model::geometry::{compose_matrix, layout_extent, transformed_frame, Affine, MatrixStep};
use hwp_model::model::{
    Arc, Connector, ConnectorPoint, Margins, Paragraph, Point, Pos, Rect, RunItem, Shape,
    ShapeChild,
};

#[path = "shape_fill.rs"]
mod fill;

use super::dom::Node;
use super::header::color;
use super::section::{parse_caption, parse_margins, parse_picture, parse_pos};

const CHILD_WEIGHT: usize = size_of::<ShapeChild>() + size_of::<RunItem>();

fn affine(node: &Node) -> Affine {
    Affine {
        a: node.num("e1").unwrap_or(1.0),
        b: node.num("e4").unwrap_or(0.0),
        c: node.num("e2").unwrap_or(0.0),
        d: node.num("e5").unwrap_or(1.0),
        tx: node.num("e3").unwrap_or(0.0),
        ty: node.num("e6").unwrap_or(0.0),
    }
}

pub(super) trait ShapeContext {
    fn paragraph(&mut self, node: &Node) -> Option<Paragraph>;
    fn charge(&mut self, weight: usize) -> bool;
    fn enter(&mut self) -> bool;
    fn leave(&mut self);
}

pub(super) fn parse_shape<C>(node: &Node, context: &mut C) -> Shape
where
    C: ShapeContext,
{
    if !context.enter() {
        return Shape::default();
    }
    let shape = parse_shape_inner(node, context);
    context.leave();
    shape
}

pub(super) fn blank_shape(kind: &str, pos: Pos, out_margins: Margins) -> Shape {
    Shape {
        kind: kind.to_string(),
        width: 0.0,
        height: 0.0,
        pos,
        out_margins,
        line_color: 0,
        line_width: 0.12,
        line_type: String::new(),
        arrow_start: None,
        arrow_end: None,
        fill_color: None,
        fill_alpha: 1.0,
        gradient: None,
        image_fill: None,
        round_ratio: 0.0,
        z_order: 0,
        paragraphs: Vec::new(),
        text_margins: Margins::default(),
        text_vert_align: String::new(),
        points: Vec::new(),
        connector: None,
        segment_types: Vec::new(),
        arc: None,
        rotation: 0.0,
        equation: None,
        children: Vec::new(),
        caption: None,
    }
}

fn parse_shape_inner<C>(node: &Node, context: &mut C) -> Shape
where
    C: ShapeContext,
{
    let [size, current, original, info, pos, out_margin, line, rotation, draw_text, caption] = node
        .first_each([
            "sz",
            "curSz",
            "orgSz",
            "renderingInfo",
            "pos",
            "outMargin",
            "lineShape",
            "rotationInfo",
            "drawText",
            "caption",
        ]);
    let kind = match node.name.as_str() {
        "ole" | "chart" => "ole",
        "connectLine" => "line",
        name => name,
    };
    let mut shape = blank_shape(kind, parse_pos(size, pos), parse_margins(out_margin));
    shape.z_order = crate::narrow(node.int("zOrder").unwrap_or(0));
    if let Some(size) = size {
        shape.width = size.num("width").unwrap_or(0.0);
        shape.height = size.num("height").unwrap_or(0.0);
    }
    let matrix = info.and_then(matrix_of);
    if let Some(current) = current {
        let frame = matrix.zip(original).map(|(matrix, original)| {
            let w = original.num("width").unwrap_or(0.0);
            let h = original.num("height").unwrap_or(0.0);
            ([w, h], transformed_frame(w, h, matrix)[1])
        });
        shape.width = layout_extent(
            shape.width,
            current.num("width").unwrap_or(0.0),
            frame.map(|(original, final_size)| (original[0], final_size[0])),
        );
        shape.height = layout_extent(
            shape.height,
            current.num("height").unwrap_or(0.0),
            frame.map(|(original, final_size)| (original[1], final_size[1])),
        );
    }
    if let Some(text_wrap) = node.attr("textWrap") {
        shape.pos.text_wrap = text_wrap.to_string();
    }
    if let Some(line) = line {
        shape.line_color = color(line.attr("color")).unwrap_or(0);
        shape.line_width = line
            .num("width")
            .map(|value| value / 7200.0 * 25.4)
            .unwrap_or(0.12);
        shape
            .line_type
            .push_str(line.attr("style").unwrap_or("SOLID"));
        shape.arrow_start = fill::arrow(line, "headStyle", "headSz", "headfill");
        shape.arrow_end = fill::arrow(line, "tailStyle", "tailSz", "tailfill");
    } else {
        shape.line_type.push_str("SOLID");
    }
    if node.name == "rect" {
        shape.round_ratio = node.num("ratio").unwrap_or(0.0).clamp(0.0, 50.0);
    }
    fill::read(node, &mut shape);
    if let Some(rotation) = rotation {
        shape.rotation = rotation.num("angle").unwrap_or(0.0);
    }
    if let Some((draw_text, list)) = draw_text.and_then(|text| Some((text, text.first("subList")?)))
    {
        shape.text_margins = parse_margins(draw_text.first("textMargin"));
        shape
            .text_vert_align
            .push_str(list.attr("vertAlign").unwrap_or("TOP"));
        shape.paragraphs = list
            .all("p")
            .filter_map(|paragraph| context.paragraph(paragraph))
            .collect();
    } else {
        shape.text_vert_align.push_str("TOP");
    }
    shape.caption = parse_caption(caption, &mut |paragraph| context.paragraph(paragraph));

    let matrix = matrix.unwrap_or(Affine::IDENTITY);
    let point =
        |node: &Node| matrix.apply([node.num("x").unwrap_or(0.0), node.num("y").unwrap_or(0.0)]);
    let parts: Vec<&Node> = node
        .children
        .iter()
        .filter(|child| matches!(child.name.as_str(), "startPt" | "endPt" | "pt"))
        .collect();
    match node.name.as_str() {
        "line" | "connectLine" => {
            let start = parts.iter().copied().find(|part| part.name == "startPt");
            let end = parts.iter().copied().find(|part| part.name == "endPt");
            if let (Some(start), Some(end)) = (start, end) {
                shape.points = vec![point(start), point(end)];
            }
            if node.name == "connectLine" {
                let attr =
                    |endpoint: Option<&Node>, key: &str| endpoint?.attr(key)?.parse::<u32>().ok();
                shape.connector = Some(Connector {
                    kind: node.attr("type").unwrap_or("STRAIGHT_NOARROW").to_string(),
                    start_subject_id: attr(start, "subjectIDRef"),
                    start_subject_idx: attr(start, "subjectIdx"),
                    end_subject_id: attr(end, "subjectIDRef"),
                    end_subject_idx: attr(end, "subjectIdx"),
                    control_points: node
                        .first("controlPoints")
                        .into_iter()
                        .flat_map(|n| n.all("point"))
                        .map(|p| ConnectorPoint {
                            point: point(p),
                            point_type: p
                                .int("type")
                                .and_then(|v| u16::try_from(v).ok())
                                .unwrap_or(0),
                        })
                        .collect(),
                });
            }
        }
        "polygon" => {
            shape.points = parts
                .iter()
                .copied()
                .filter(|part| part.name == "pt")
                .map(point)
                .collect();
        }
        "curve" => {
            let segments: Vec<&Node> = node
                .children
                .iter()
                .filter(|child| child.name == "seg")
                .collect();
            if let Some(first) = segments.first() {
                shape.points = std::iter::once([
                    first.num("x1").unwrap_or(0.0),
                    first.num("y1").unwrap_or(0.0),
                ])
                .chain(segments.iter().map(|segment| {
                    [
                        segment.num("x2").unwrap_or(0.0),
                        segment.num("y2").unwrap_or(0.0),
                    ]
                }))
                .map(|point| matrix.apply(point))
                .collect();
                shape.segment_types = segments
                    .iter()
                    .map(|segment| segment.attr("type").unwrap_or("LINE").to_string())
                    .collect();
            }
        }
        "arc" => {
            if let [Some(center), Some(axis1), Some(axis2)] =
                node.first_each(["center", "ax1", "ax2"])
            {
                shape.arc = Some(Arc {
                    kind: node.attr("type").unwrap_or("NORMAL").to_string(),
                    center: point(center),
                    axis1: point(axis1),
                    axis2: point(axis2),
                });
            }
        }
        _ => {}
    }
    if node.name == "container" {
        shape.line_type.clear();
        shape.line_type.push_str("NONE");
        shape.children = container_children(node, context, [0.0, 0.0]);
    }
    shape
}

fn container_children<C>(node: &Node, context: &mut C, origin: Point) -> Vec<ShapeChild>
where
    C: ShapeContext,
{
    let mut children = Vec::new();
    for child in &node.children {
        match child.name.as_str() {
            "container" => {
                let offset = child.first("offset");
                let inner = [
                    origin[0] + offset.map_or(0.0, |node| node.num("x").unwrap_or(0.0)),
                    origin[1] + offset.map_or(0.0, |node| node.num("y").unwrap_or(0.0)),
                ];
                if !context.enter() {
                    continue;
                }
                children.extend(container_children(child, context, inner));
                context.leave();
            }
            "pic" => {
                let Some(frame) =
                    child_frame(child, origin).filter(|_| context.charge(CHILD_WEIGHT))
                else {
                    continue;
                };
                let mut picture =
                    parse_picture(child, &mut |paragraph| context.paragraph(paragraph));
                if let Some((matrix, size)) = turning_matrix(child) {
                    picture.width = size[0];
                    picture.height = size[1];
                    children.push(ShapeChild {
                        item: Box::new(RunItem::Picture(Box::new(picture))),
                        frame,
                        transform: Some(matrix.to_model()),
                    });
                    continue;
                }
                picture.width = frame[1][0];
                picture.height = frame[1][1];
                children.push(ShapeChild {
                    item: Box::new(RunItem::Picture(Box::new(picture))),
                    frame,
                    transform: None,
                });
            }
            "rect" | "ellipse" | "textart" | "ole" | "chart" => {
                let Some(frame) =
                    child_frame(child, origin).filter(|_| context.charge(CHILD_WEIGHT))
                else {
                    continue;
                };
                let mut shape = parse_shape(child, context);
                if let Some((matrix, size)) = turning_matrix(child) {
                    shape.width = size[0];
                    shape.height = size[1];
                    children.push(ShapeChild {
                        item: Box::new(RunItem::Shape(Box::new(shape))),
                        frame,
                        transform: Some(matrix.to_model()),
                    });
                    continue;
                }
                shape.width = frame[1][0];
                shape.height = frame[1][1];
                children.push(ShapeChild {
                    item: Box::new(RunItem::Shape(Box::new(shape))),
                    frame,
                    transform: None,
                });
            }
            "line" | "connectLine" | "polygon" | "curve" | "arc" => {
                let Some(frame) =
                    child_frame(child, origin).filter(|_| context.charge(CHILD_WEIGHT))
                else {
                    continue;
                };
                let mut shape = parse_shape(child, context);
                shape.width = frame[1][0];
                shape.height = frame[1][1];
                if rendering_matrix(child).is_some() {
                    shape.localize_path(frame[0]);
                }
                children.push(ShapeChild {
                    item: Box::new(RunItem::Shape(Box::new(shape))),
                    frame,
                    transform: None,
                });
            }
            _ => {}
        }
    }
    children
}

fn turning_matrix(node: &Node) -> Option<(Affine, Point)> {
    let matrix = rendering_matrix(node)?;
    let original = node.first("orgSz")?;
    let size = [
        original.num("width").unwrap_or(0.0),
        original.num("height").unwrap_or(0.0),
    ];
    if !matrix.turns_axes() || size[0] <= 0.0 || size[1] <= 0.0 {
        return None;
    }
    if ![matrix.a, matrix.b, matrix.c, matrix.d, matrix.tx, matrix.ty]
        .iter()
        .all(|value| value.is_finite())
    {
        return None;
    }
    Some((matrix, size))
}

fn child_frame(node: &Node, origin: Point) -> Option<Rect> {
    let frame = match (rendering_matrix(node), node.first("orgSz")) {
        (Some(matrix), Some(original)) => transformed_frame(
            original.num("width").unwrap_or(0.0),
            original.num("height").unwrap_or(0.0),
            matrix,
        ),
        _ => {
            let offset = node.first("offset");
            let extent = |axis| {
                ["curSz", "sz", "orgSz"]
                    .iter()
                    .find_map(|name| node.first(name)?.num(axis).filter(|v| *v > 0.0))
                    .unwrap_or(0.0)
            };
            [
                [
                    origin[0] + offset.map_or(0.0, |node| node.num("x").unwrap_or(0.0)),
                    origin[1] + offset.map_or(0.0, |node| node.num("y").unwrap_or(0.0)),
                ],
                [extent("width"), extent("height")],
            ]
        }
    };
    if frame.iter().flatten().all(|value| value.is_finite()) {
        Some(frame)
    } else {
        None
    }
}

fn rendering_matrix(node: &Node) -> Option<Affine> {
    matrix_of(node.first("renderingInfo")?)
}

fn matrix_of(info: &Node) -> Option<Affine> {
    compose_matrix(
        info.children
            .iter()
            .filter_map(|child| match child.name.as_str() {
                "transMatrix" => Some(MatrixStep::Translation(affine(child))),
                "scaMatrix" => Some(MatrixStep::Scale(affine(child))),
                "rotMatrix" => Some(MatrixStep::Rotation(affine(child))),
                _ => None,
            }),
    )
}

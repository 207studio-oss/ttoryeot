use super::{color, enum_name, id, num, upper};
use crate::dom::Node;
use hwp_model::geometry::{compose_matrix, transformed_frame, Affine, MatrixStep};
use hwp_model::model::{
    Arc, Arrow, Border, Caption, Connector, ConnectorPoint, Equation, ImageFill, Margins,
    Paragraph, Picture, Point, Pos, Rect, RunItem, Shape, ShapeChild,
};
use hwp_model::normalize::equation_size;

fn affine(node: &Node) -> Affine {
    Affine {
        a: num(node, "E1", 1.0),
        b: num(node, "E4", 0.0),
        c: num(node, "E2", 0.0),
        d: num(node, "E5", 1.0),
        tx: num(node, "E3", 0.0),
        ty: num(node, "E6", 0.0),
    }
}

pub(super) trait ShapeContext {
    fn paragraphs(&mut self, list: &Node, depth: usize) -> Vec<Paragraph>;
    fn max_depth(&self) -> usize;
    fn warn(&mut self, name: &str);
}

pub(super) fn parse_margins(node: Option<&Node>) -> Margins {
    node.map(|node| Margins {
        left: num(node, "Left", 0.0),
        right: num(node, "Right", 0.0),
        top: num(node, "Top", 0.0),
        bottom: num(node, "Bottom", 0.0),
    })
    .unwrap_or_default()
}

pub(super) fn parse_pos(shape_object: Option<&Node>) -> Pos {
    let mut pos = Pos::default();
    let Some(shape) = shape_object else {
        return pos;
    };
    if let Some(size) = shape.first("SIZE") {
        pos.width_rel_to = enum_name(size, "WidthRelTo", "Absolute");
        pos.height_rel_to = enum_name(size, "HeightRelTo", "Absolute");
    }
    if shape.attr("TextWrap").is_some() {
        pos.text_wrap = enum_name(shape, "TextWrap", "Square");
    }
    let Some(node) = shape.first("POSITION") else {
        return pos;
    };
    pos.treat_as_char = node.bool("TreatAsChar");
    pos.vert_rel_to = enum_name(node, "VertRelTo", "Para");
    pos.horz_rel_to = enum_name(node, "HorzRelTo", "Column");
    pos.vert_align = enum_name(node, "VertAlign", "Top");
    pos.horz_align = enum_name(node, "HorzAlign", "Left");
    pos.vert_offset = num(node, "VertOffset", 0.0);
    pos.horz_offset = num(node, "HorzOffset", 0.0);
    pos.flow_with_text = node.bool("FlowWithText");
    pos.allow_overlap = node.bool("AllowOverlap");
    pos.affect_l_spacing = node.bool("AffectLSpacing");
    if node.attr("TextWrap").is_some() {
        pos.text_wrap = enum_name(node, "TextWrap", "Square");
    }
    pos
}

pub(super) fn parse_caption<C: ShapeContext>(
    node: Option<&Node>,
    depth: usize,
    context: &mut C,
) -> Option<Caption> {
    let node = node?;
    let paragraphs = node
        .first("PARALIST")
        .map(|list| context.paragraphs(list, depth))
        .unwrap_or_default();
    Some(Caption {
        side: enum_name(node, "Side", "Left"),
        gap: num(node, "Gap", 850.0),
        width: num(node, "Width", 0.0),
        full_size: node.bool("FullSize"),
        paragraphs,
    })
}

pub(super) fn parse_picture<C: ShapeContext>(
    node: &Node,
    depth: usize,
    context: &mut C,
) -> Picture {
    let mut picture = Picture::default();
    let shape = node.first("SHAPEOBJECT");
    if let Some(size) = shape.and_then(|s| s.first("SIZE")) {
        picture.width = num(size, "Width", 0.0);
        picture.height = num(size, "Height", 0.0);
    }
    let component = shape_component(node);
    if picture.width <= 0.0 || picture.height <= 0.0 {
        if let Some(comp) = component {
            let cw = num(comp, "CurWidth", 0.0);
            let ch = num(comp, "CurHeight", 0.0);
            if picture.width <= 0.0 && cw > 0.0 {
                picture.width = cw;
            }
            if picture.height <= 0.0 && ch > 0.0 {
                picture.height = ch;
            }
        }
    }
    picture.pos = parse_pos(shape);
    picture.out_margins = parse_margins(shape.and_then(|s| s.first("OUTSIDEMARGIN")));
    picture.z_order = shape.map_or(0, |s| id(s, "ZOrder"));
    if let Some(image) = node.first("IMAGE") {
        picture.binary_id = image.attr("BinItem").unwrap_or("").to_string();
        let effect = enum_name(image, "Effect", "RealPic");
        if effect != "REAL_PIC" {
            picture.effect = effect;
        }
    }
    if let Some(comp) = component {
        picture.flip_h = comp.bool("HorzFlip");
        picture.flip_v = comp.bool("VertFlip");
        if let Some(rot) = comp.first("ROTATIONINFO") {
            picture.rotation = num(rot, "Angle", 0.0);
        }
    }
    if let Some(clip) = node.first("IMAGECLIP") {
        let left = num(clip, "Left", 0.0);
        let top = num(clip, "Top", 0.0);
        let right = num(clip, "Right", 0.0);
        let bottom = num(clip, "Bottom", 0.0);
        if right > left && bottom > top {
            picture.clip = Some([[left, top], [right - left, bottom - top]]);
        }
    }
    if let Some(dim) = node.first("IMAGEDIM") {
        picture.orig_width = num(dim, "Width", 0.0);
        picture.orig_height = num(dim, "Height", 0.0);
    }
    picture.caption = parse_caption(shape.and_then(|s| s.first("CAPTION")), depth, context);
    if let Some(line) = node.first("LINESHAPE") {
        let style = enum_name(line, "Style", "Solid");
        if style != "NONE" {
            let width = num(line, "Width", 0.0) / 7200.0 * 25.4;
            picture.outline = Some(Border {
                border_type: style,
                width: width.max(0.1),
                color: color(line.attr("Color")).unwrap_or(0),
            });
        }
    }
    picture
}

pub(super) fn parse_equation<C: ShapeContext>(node: &Node, depth: usize, context: &mut C) -> Shape {
    let shape_obj = node.first("SHAPEOBJECT");
    let mut shape = Shape {
        kind: "equation".to_string(),
        line_type: "NONE".to_string(),
        ..Shape::default()
    };
    if let Some(size) = shape_obj.and_then(|s| s.first("SIZE")) {
        shape.width = num(size, "Width", 0.0);
        shape.height = num(size, "Height", 0.0);
    }
    shape.pos = parse_pos(shape_obj);
    shape.out_margins = parse_margins(shape_obj.and_then(|s| s.first("OUTSIDEMARGIN")));
    shape.z_order = shape_obj.map_or(0, |s| id(s, "ZOrder"));
    shape.caption = parse_caption(shape_obj.and_then(|s| s.first("CAPTION")), depth, context);
    let mut equation = Equation {
        script: node.first("SCRIPT").map(Node::all_text).unwrap_or_default(),
        ..Equation::default()
    };
    if let Some(size) = equation_size(num(node, "BaseUnit", 0.0)) {
        equation.size = size;
    }
    equation.color = color(node.attr("TextColor")).unwrap_or(0);
    if node.attr("BaseLine").is_some() {
        equation.baseline = num(node, "BaseLine", equation.baseline);
    }
    equation.font = node.attr("Font").unwrap_or("").to_string();
    shape.equation = Some(equation);
    shape
}

pub(super) fn parse_shape<C: ShapeContext>(node: &Node, depth: usize, context: &mut C) -> Shape {
    if depth > context.max_depth() {
        context.warn("shape depth limit");
        return Shape::default();
    }
    let kind = match node.name.as_str() {
        "RECTANGLE" => "rect",
        "ELLIPSE" => "ellipse",
        "LINE" | "CONNECTLINE" => "line",
        "POLYGON" => "polygon",
        "CURVE" => "curve",
        "ARC" => "arc",
        "CONTAINER" => "container",
        _ => "rect",
    };
    let mut shape = Shape {
        kind: kind.to_string(),
        ..Shape::default()
    };
    let shape_obj = node.first("SHAPEOBJECT");
    if let Some(size) = shape_obj.and_then(|s| s.first("SIZE")) {
        shape.width = num(size, "Width", 0.0);
        shape.height = num(size, "Height", 0.0);
    }
    let drawing = node.first("DRAWINGOBJECT");
    let component = shape_component(node);
    if let Some(comp) = component {
        if shape.width <= 0.0 {
            let cw = num(comp, "CurWidth", 0.0);
            if cw > 0.0 {
                shape.width = cw;
            }
        }
        if shape.height <= 0.0 {
            let ch = num(comp, "CurHeight", 0.0);
            if ch > 0.0 {
                shape.height = ch;
            }
        }
        if let Some(rot) = comp.first("ROTATIONINFO") {
            shape.rotation = num(rot, "Angle", 0.0);
        }
    }
    shape.pos = parse_pos(shape_obj);
    shape.out_margins = parse_margins(shape_obj.and_then(|s| s.first("OUTSIDEMARGIN")));
    shape.z_order = shape_obj.map_or(0, |s| id(s, "ZOrder"));
    let line_node = drawing
        .and_then(|d| d.first("LINESHAPE"))
        .or_else(|| node.first("LINESHAPE"));
    if let Some(line) = line_node {
        shape.line_color = color(line.attr("Color")).unwrap_or(0);
        shape.line_width = line
            .num("Width")
            .filter(|v| v.is_finite() && *v >= 0.0 && *v <= 10_000_000.0)
            .map(|value| value / 7200.0 * 25.4)
            .unwrap_or(0.12);
        shape.line_type = enum_name(line, "Style", "Solid");
        shape.arrow_start = parse_arrow(line, "HeadStyle", "HeadSize", "HeadFill");
        shape.arrow_end = parse_arrow(line, "TailStyle", "TailSize", "TailFill");
    }
    let brush_node = drawing
        .and_then(|d| d.first("FILLBRUSH"))
        .or_else(|| node.first("FILLBRUSH"));
    if let Some(brush) = brush_node {
        if let Some(win) = brush.first("WINDOWBRUSH") {
            shape.fill_color = color(win.attr("FaceColor"));
            shape.fill_alpha = 1.0 - num(win, "Alpha", 0.0).clamp(0.0, 255.0) / 255.0;
        }
        if let Some(grad) = brush.first("GRADATION") {
            shape.gradient = Some(super::header::gradation_of(grad));
        }
        if let Some(image_brush) = brush.first("IMAGEBRUSH") {
            if let Some(img) = image_brush.first("IMAGE") {
                if let Some(bin_id) = img.attr("BinItem").filter(|s| !s.is_empty()) {
                    shape.image_fill = Some(ImageFill {
                        mode: enum_name(image_brush, "Mode", "Tile"),
                        binary_id: bin_id.to_string(),
                        bright: id(img, "Bright"),
                        contrast: id(img, "Contrast"),
                        effect: enum_name(img, "Effect", "RealPic"),
                    });
                }
            }
        }
    }
    let draw_text = drawing
        .and_then(|d| d.first("DRAWTEXT"))
        .or_else(|| node.first("DRAWTEXT"));
    if let Some(dt) = draw_text {
        shape.text_margins = parse_margins(dt.first("TEXTMARGIN"));
        if let Some(list) = dt.first("PARALIST") {
            shape.text_vert_align = upper(list, "VertAlign", "Top");
            shape.paragraphs = context.paragraphs(list, depth + 1);
        }
    }
    shape.caption = parse_caption(
        shape_obj.and_then(|s| s.first("CAPTION")),
        depth + 1,
        context,
    );

    let matrix = rendering_matrix(node).unwrap_or(Affine::IDENTITY);
    match node.name.as_str() {
        "LINE" | "CONNECTLINE" => {
            let start = matrix.apply([num(node, "StartX", 0.0), num(node, "StartY", 0.0)]);
            let end = matrix.apply([num(node, "EndX", 0.0), num(node, "EndY", 0.0)]);
            shape.points = vec![start, end];
            if node.name == "CONNECTLINE" {
                let kind = node.attr("Type").unwrap_or("0");
                let attr = |key| node.attr(key)?.parse::<u32>().ok();
                shape.connector = Some(Connector {
                    kind: kind
                        .parse()
                        .map(Connector::kind_from_code)
                        .unwrap_or_else(|_| enum_name(node, "Type", "")),
                    start_subject_id: attr("StartSubjectID"),
                    start_subject_idx: attr("StartSubjectIndex"),
                    end_subject_id: attr("EndSubjectID"),
                    end_subject_idx: attr("EndSubjectIndex"),
                    control_points: node
                        .all("CONTROLPOINT")
                        .map(|p| ConnectorPoint {
                            point: matrix.apply([num(p, "X", 0.0), num(p, "Y", 0.0)]),
                            point_type: p
                                .int("Type")
                                .and_then(|v| u16::try_from(v).ok())
                                .unwrap_or(0),
                        })
                        .collect(),
                });
            }
        }
        "RECTANGLE" => shape.round_ratio = num(node, "Ratio", 0.0).clamp(0.0, 50.0),
        "POLYGON" => {
            shape.points = node
                .children
                .iter()
                .filter(|child| child.name == "POINT")
                .map(|pt| matrix.apply([num(pt, "X", 0.0), num(pt, "Y", 0.0)]))
                .collect();
        }
        "CURVE" => {
            let segments: Vec<&Node> = node
                .children
                .iter()
                .filter(|child| child.name == "SEGMENT")
                .collect();
            if let Some(first) = segments.first() {
                shape.points = std::iter::once([num(first, "X1", 0.0), num(first, "Y1", 0.0)])
                    .chain(
                        segments
                            .iter()
                            .map(|seg| [num(seg, "X2", 0.0), num(seg, "Y2", 0.0)]),
                    )
                    .map(|pt| matrix.apply(pt))
                    .collect();
                shape.segment_types = segments
                    .iter()
                    .map(|seg| enum_name(seg, "Type", "Curve"))
                    .collect();
            }
        }
        "ARC" => {
            shape.arc = Some(Arc {
                kind: enum_name(node, "Type", "Normal"),
                center: matrix.apply([num(node, "CenterX", 0.0), num(node, "CenterY", 0.0)]),
                axis1: matrix.apply([num(node, "Axis1X", 0.0), num(node, "Axis1Y", 0.0)]),
                axis2: matrix.apply([num(node, "Axis2X", 0.0), num(node, "Axis2Y", 0.0)]),
            });
        }
        "CONTAINER" => {
            shape.line_type = "NONE".to_string();
            shape.children = container_children(node, depth + 1, context, [0.0, 0.0]);
        }
        _ => {}
    }
    shape
}

fn container_children<C: ShapeContext>(
    node: &Node,
    depth: usize,
    context: &mut C,
    origin: Point,
) -> Vec<ShapeChild> {
    if depth > context.max_depth() {
        context.warn("shape depth limit");
        return Vec::new();
    }
    let mut children = Vec::new();
    for child in &node.children {
        match child.name.as_str() {
            "CONTAINER" => {
                let comp = shape_component(child);
                let inner = [
                    origin[0] + comp.map_or(0.0, |c| num(c, "XPos", 0.0)),
                    origin[1] + comp.map_or(0.0, |c| num(c, "YPos", 0.0)),
                ];
                children.extend(container_children(child, depth + 1, context, inner));
            }
            "PICTURE" => {
                let Some(frame) = child_frame(child, origin) else {
                    continue;
                };
                let mut picture = parse_picture(child, depth + 1, context);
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
            "RECTANGLE" | "ELLIPSE" => {
                let Some(frame) = child_frame(child, origin) else {
                    continue;
                };
                let mut shape = parse_shape(child, depth + 1, context);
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
            "LINE" | "CONNECTLINE" | "POLYGON" | "CURVE" | "ARC" => {
                let Some(frame) = child_frame(child, origin) else {
                    continue;
                };
                let mut shape = parse_shape(child, depth + 1, context);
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
            "#text" | "SHAPEOBJECT" | "SHAPECOMPONENT" | "DRAWINGOBJECT" | "LINESHAPE"
            | "FILLBRUSH" => {}
            name => context.warn(name),
        }
    }
    children
}

fn shape_component(node: &Node) -> Option<&Node> {
    node.first("SHAPECOMPONENT").or_else(|| {
        node.first("DRAWINGOBJECT")
            .and_then(|d| d.first("SHAPECOMPONENT"))
    })
}

fn rendering_matrix(node: &Node) -> Option<Affine> {
    let info = shape_component(node)?.first("RENDERINGINFO")?;
    compose_matrix(
        info.children
            .iter()
            .filter_map(|child| match child.name.as_str() {
                "TRANSMATRIX" => Some(MatrixStep::Translation(affine(child))),
                "SCAMATRIX" => Some(MatrixStep::Scale(affine(child))),
                "ROTMATRIX" => Some(MatrixStep::Rotation(affine(child))),
                _ => None,
            }),
    )
}

fn turning_matrix(node: &Node) -> Option<(Affine, Point)> {
    let matrix = rendering_matrix(node)?;
    let comp = shape_component(node)?;
    let size = [num(comp, "OriWidth", 0.0), num(comp, "OriHeight", 0.0)];
    if !matrix.turns_axes() || size[0] <= 0.0 || size[1] <= 0.0 {
        return None;
    }
    Some((matrix, size))
}

fn child_frame(node: &Node, origin: Point) -> Option<Rect> {
    let comp = shape_component(node);
    let frame = match (rendering_matrix(node), comp) {
        (Some(matrix), Some(comp))
            if num(comp, "OriWidth", 0.0) > 0.0 || num(comp, "OriHeight", 0.0) > 0.0 =>
        {
            transformed_frame(
                num(comp, "OriWidth", 0.0),
                num(comp, "OriHeight", 0.0),
                matrix,
            )
        }
        _ => {
            let x = origin[0] + comp.map_or(0.0, |c| num(c, "XPos", 0.0));
            let y = origin[1] + comp.map_or(0.0, |c| num(c, "YPos", 0.0));
            let w = comp
                .map(|c| num(c, "CurWidth", 0.0))
                .filter(|w| *w > 0.0)
                .or_else(|| {
                    node.first("SHAPEOBJECT")
                        .and_then(|s| s.first("SIZE"))
                        .map(|s| num(s, "Width", 0.0))
                })
                .filter(|v| *v > 0.0)
                .or_else(|| comp.and_then(|c| c.num("OriWidth")))
                .unwrap_or(0.0);
            let h = comp
                .map(|c| num(c, "CurHeight", 0.0))
                .filter(|h| *h > 0.0)
                .or_else(|| {
                    node.first("SHAPEOBJECT")
                        .and_then(|s| s.first("SIZE"))
                        .map(|s| num(s, "Height", 0.0))
                })
                .filter(|v| *v > 0.0)
                .or_else(|| comp.and_then(|c| c.num("OriHeight")))
                .unwrap_or(0.0);
            [[x, y], [w, h]]
        }
    };
    if frame.iter().flatten().all(|value| value.is_finite()) {
        Some(frame)
    } else {
        None
    }
}

fn parse_arrow(line: &Node, style: &str, size: &str, fill: &str) -> Option<Arrow> {
    let kind = enum_name(line, style, "Normal");
    (kind != "NORMAL" && !kind.is_empty()).then(|| Arrow {
        fill: line
            .attr(fill)
            .map_or_else(|| !kind.starts_with("EMPTY_"), |_| line.bool(fill)),
        style: kind,
        size: enum_name(line, size, "MediumMedium"),
    })
}

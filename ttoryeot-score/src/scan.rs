use std::collections::HashSet;

use crate::structure::{Box2, Glyph, Outline, Raw, Structure};
use hayro::hayro_interpret::Paint;
use hayro::kurbo::{PathSeg, Shape};

use hayro::hayro_interpret::font::GlyphRun;
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, SoftMask, interpret_page,
};
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{BezPath, Rect};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};

pub const DPI: f32 = 72.0;
const HAYRO_UNITS_PER_EM: f64 = 1000.0;
const MAX_PIXELS: u64 = 100_000_000;

pub struct Page {
    pub width: usize,
    pub height: usize,
    pub gray: Vec<u8>,
    pub text: String,
    pub glyphs: usize,
    pub unicode_glyphs: usize,
    pub structure: Structure,
}

impl Page {
    pub fn blank(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            gray: vec![u8::MAX; width * height],
            text: String::new(),
            glyphs: 0,
            unicode_glyphs: 0,
            structure: Structure::default(),
        }
    }
}

pub fn scan(bytes: Vec<u8>) -> Result<Vec<Page>, String> {
    let pdf = Pdf::new(bytes).map_err(|error| format!("pdf: {error:?}"))?;
    let interpreter = InterpreterSettings::default();
    let cache = RenderCache::new();
    let scale = DPI / 72.0;
    let pixmap_settings = PixmapSettings {
        x_scale: scale,
        y_scale: scale,
        bg_color: WHITE,
    };
    let mut pages = Vec::new();
    for page in pdf.pages().iter() {
        check_raster_size(page.render_dimensions(), scale)?;
        let pixmap = hayro::render(
            page,
            &cache,
            &interpreter,
            &RenderSettings::default(),
            &pixmap_settings,
        );
        let gray = pixmap
            .data_as_u8_slice()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|[red, green, blue, _]| luminance(*red, *green, *blue))
            .collect();
        let mut text = TextDevice::default();
        let interpreter_cache = InterpreterCache::new();
        let mut context = Context::new(
            page.initial_transform(true).to_kurbo(),
            Rect::new(0.0, 0.0, f64::from(u16::MAX), f64::from(u16::MAX)),
            &interpreter_cache,
            page.xref(),
            interpreter.clone(),
        );
        interpret_page(page, &mut context, &mut text);
        pages.push(Page {
            width: usize::from(pixmap.width()),
            height: usize::from(pixmap.height()),
            gray,
            text: text.text,
            glyphs: text.glyphs,
            unicode_glyphs: text.unicode_glyphs,
            structure: text.raw.structure(),
        });
    }
    Ok(pages)
}

fn check_raster_size((width, height): (f32, f32), scale: f32) -> Result<(), String> {
    let (width, height) = (width * scale, height * scale);
    let side = 1.0..f32::from(u16::MAX) + 1.0;
    if side.contains(&width) && side.contains(&height) && width as u64 * height as u64 <= MAX_PIXELS
    {
        Ok(())
    } else {
        Err(format!("pdf: page raster {width}x{height} is out of range"))
    }
}

fn luminance(red: u8, green: u8, blue: u8) -> u8 {
    let value = 0.299 * f32::from(red) + 0.587 * f32::from(green) + 0.114 * f32::from(blue);
    value.round().clamp(0.0, 255.0) as u8
}

#[derive(Default)]
struct TextDevice {
    text: String,
    glyphs: usize,
    unicode_glyphs: usize,
    placed: HashSet<(String, [i64; 2])>,
    raw: Raw,
    clips: Vec<Rect>,
}

fn inked(paint: &Paint<'_>) -> bool {
    match paint {
        Paint::Color(color) => {
            let [red, green, blue, alpha] = color.to_rgba().to_rgba8();
            alpha > 0 && luminance(red, green, blue) < crate::metric::INK_BELOW
        }
        Paint::Pattern(_) => true,
    }
}

fn bounds(rect: Rect) -> Box2 {
    Box2 {
        x0: rect.x0,
        y0: rect.y0,
        x1: rect.x1,
        y1: rect.y1,
    }
}

fn outline_glyph(path: &BezPath, transform: &hayro::kurbo::Affine) -> bool {
    const GLYPH_SCALE: f64 = 0.1;
    const GLYPH_EXTENT: f64 = 100.0;
    let scale = transform.determinant().abs().sqrt();
    if scale >= GLYPH_SCALE {
        return false;
    }
    let size = (*transform * path.clone()).bounding_box();
    if size.width() > GLYPH_EXTENT || size.height() > GLYPH_EXTENT {
        return false;
    }
    matches!(
        path.elements().last(),
        Some(hayro::kurbo::PathEl::ClosePath)
    )
}

const SAME_PLACE: f64 = 0.01;

const GLYPH_MASK_EXTENT: f64 = 36.0;

impl<'a> Device<'a> for TextDevice {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, mode: &DrawMode) {
        let outline = outline_glyph(path, &props.transform);
        if !outline && !inked(&props.paint) {
            return;
        }
        let path = props.transform * path.clone();
        if outline {
            if matches!(mode, DrawMode::Fill(_) | DrawMode::FillAndStroke(..)) {
                self.raw.outline_glyphs.push(Outline {
                    ink: bounds(path.bounding_box()),
                    origin: props.transform.translation().x,
                });
            }
            return;
        }
        match mode {
            DrawMode::Stroke(_) => {
                for segment in path.segments() {
                    if let PathSeg::Line(line) = segment {
                        self.raw.add_rule(bounds(line.bounding_box()));
                    }
                }
            }
            DrawMode::Fill(_) | DrawMode::FillAndStroke(..) => {
                self.raw.add_rule(bounds(path.bounding_box()))
            }
            DrawMode::Invisible => {}
        }
    }
    fn push_clip_path(&mut self, clip: &ClipPath) {
        let bounds = clip.path.bounding_box();
        let inner = self
            .clips
            .last()
            .map_or(bounds, |outer| outer.intersect(bounds));
        self.clips.push(inner);
    }
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for glyph in run.glyphs() {
            let unicode = glyph.as_unicode().map(|unicode| match unicode {
                BfString::Char(character) => character.to_string(),
                BfString::String(text) => text,
            });
            if let Some(text) = &unicode {
                let origin = (props.transform * glyph.transform()).translation();
                let place = [origin.x, origin.y].map(|value| (value / SAME_PLACE).round() as i64);
                if !self.placed.insert((text.clone(), place)) {
                    continue;
                }
                let full = props.transform * glyph.transform();
                let [_, _, c, d, _, _] = full.as_coeffs();
                self.raw.glyphs.push(Glyph {
                    text: text.clone(),
                    x: origin.x,
                    y: origin.y,
                    size: c.hypot(d) * HAYRO_UNITS_PER_EM,
                });
            }
            self.glyphs += 1;
            if let Some(text) = unicode {
                self.unicode_glyphs += 1;
                self.text.push_str(&text);
            }
        }
    }
    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        let unit = Rect::new(
            0.0,
            0.0,
            f64::from(image.width()),
            f64::from(image.height()),
        )
        .to_path(0.1);
        let place = (props.transform * unit).bounding_box();
        let place = self
            .clips
            .last()
            .map_or(place, |clip| clip.intersect(place));
        if place.area() <= 0.0 {
            return;
        }
        if matches!(image, Image::Stencil(_)) && place.height() <= GLYPH_MASK_EXTENT {
            return;
        }
        self.raw.images.push(bounds(place));
    }
    fn pop_clip(&mut self) {
        self.clips.pop();
    }
    fn pop_transparency_group(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pdf(content: &str) -> Vec<u8> {
        sized_pdf("0 0 100 100", content)
    }

    fn sized_pdf(media_box: &str, content: &str) -> Vec<u8> {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [{media_box}] \
                 /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>"
            ),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
            format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            ),
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n{object}\nendobj\n", index + 1).as_bytes());
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
        for offset in offsets {
            out.extend(format!("{offset:010} 00000 n \n").as_bytes());
        }
        out.extend(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    #[test]
    fn oversized_or_degenerate_page_is_an_error() {
        for media_box in ["0 0 20000 20000", "0 0 70000 10"] {
            let error = scan(sized_pdf(media_box, "")).err();
            assert!(
                error.as_ref().is_some_and(|error| error.contains("range")),
                "{media_box}: {error:?}"
            );
        }
        assert_eq!(scan(sized_pdf("0 0 1 3000", "")).unwrap()[0].height, 3000);
    }

    #[test]
    fn fill_and_stroke_text_counts_once() {
        let pages = scan(pdf("BT /F1 12 Tf 10 50 Td 2 Tr (AB) Tj ET")).expect("scan");
        assert_eq!(pages[0].text, "AB");
        assert_eq!(pages[0].glyphs, 2);
    }

    #[test]
    fn same_letter_elsewhere_still_counts() {
        let pages = scan(pdf(
            "BT /F1 12 Tf 10 50 Td (A) Tj ET BT /F1 12 Tf 10 30 Td (A) Tj ET",
        ))
        .expect("scan");
        assert_eq!(pages[0].text, "AA");
    }

    #[test]
    fn outline_glyph_strokes_are_not_rules() {
        let pages = scan(pdf("0 0 0 RG 0 0 0 rg q 0.01 0 0 0.01 10 50 cm \
             100 0 m 900 0 l 900 60 l 100 60 l h 100 500 m 900 500 l 900 560 l 100 560 l h B Q"))
        .expect("scan");
        let structure = &pages[0].structure;
        assert!(
            structure.horizontal.is_empty(),
            "{:?}",
            structure.horizontal
        );
        assert_eq!(structure.outline_glyphs.len(), 1);
    }

    #[test]
    fn white_outline_glyph_is_still_a_glyph() {
        let pages = scan(pdf("1 1 1 RG 1 1 1 rg q 0.01 0 0 0.01 10 50 cm \
             100 0 m 900 0 l 900 600 l 100 600 l h B Q"))
        .expect("scan");
        assert_eq!(pages[0].structure.outline_glyphs.len(), 1);
    }

    #[test]
    fn image_box_covers_the_whole_image() {
        let pages = scan(pdf(
            "q 20 0 0 10 30 40 cm BI /W 2 /H 2 /BPC 8 /CS /G ID \x00\x00\x00\x00 EI Q",
        ))
        .expect("scan");
        let image = &pages[0].structure.images[0];
        assert!((image.x1 - image.x0 - 20.0).abs() < 0.01, "{image:?}");
        assert!((image.y1 - image.y0 - 10.0).abs() < 0.01, "{image:?}");
    }

    #[test]
    fn glyph_size_stencil_mask_is_not_an_image() {
        let pages = scan(pdf(
            "q 0 0 0 rg 17 0 0 19 30 40 cm BI /W 2 /H 2 /BPC 1 /IM true ID \x00\x00 EI Q",
        ))
        .expect("scan");
        assert!(pages[0].structure.images.is_empty());
    }

    #[test]
    fn structure_reads_lines_rules_and_size() {
        let pages = scan(pdf(
            "BT /F1 12 Tf 10 50 Td (AB) Tj ET BT /F1 12 Tf 40 50.5 Td (C) Tj ET 0 0 0 RG 1 w 5 20 m 95 20 l S",
        ))
        .expect("scan");
        let structure = &pages[0].structure;
        assert_eq!(structure.lines.len(), 1);
        assert_eq!(
            structure.lines[0].text, "ABC",
            "12pt 글자의 0.5pt 어긋남은 같은 줄"
        );
        assert!(
            (structure.lines[0].y - 50.0).abs() < 0.01,
            "{}",
            structure.lines[0].y
        );
        assert_eq!(structure.horizontal.len(), 1);
        assert!((structure.horizontal[0].at - 80.0).abs() < 0.01);
    }
}

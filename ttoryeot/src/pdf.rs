use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::hash::{Hash, Hasher};
use std::io::Cursor;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::fonts::FontBook;
use crate::image_header::{self, Expanded};
use crate::scene::{GlyphRun, ImageData, Item, Page, PathOp, Rect, Stroke};
use hwp_core::{BlobKind, Warning, WarningKind};
use image::codecs::bmp::BmpDecoder;
use image::{ColorType, DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use krilla::Document;
use krilla::color::rgb;
use krilla::geom::{Path, PathBuilder, Point, Size, Transform};
use krilla::image::{BitsPerComponent, CustomImage, Image, ImageColorspace};
use krilla::num::NormalizedF32;
use krilla::page::PageSettings;
use krilla::paint::{
    Fill, FillRule, LineCap, LinearGradient, SpreadMethod, Stop, Stroke as PdfStroke, StrokeDash,
};
use krilla::surface::Surface;
use krilla::text::{GlyphId, KrillaGlyph};

pub fn write(pages: Vec<Page>, fonts: &mut FontBook) -> Result<Vec<u8>, String> {
    write_with_title(pages, fonts, None)
}

pub fn write_with_title(
    pages: Vec<Page>,
    fonts: &mut FontBook,
    title: Option<&str>,
) -> Result<Vec<u8>, String> {
    write_with_warnings(pages, fonts, title, &mut Vec::new())
}

pub(crate) fn warn_invalid_headers(document: &hwp_core::Document, warnings: &mut Vec<Warning>) {
    for blob in &document.bins {
        if blob.kind == BlobKind::Picture
            && blob.data.starts_with(b"BM")
            && BmpDecoder::new(Cursor::new(blob.data.as_slice())).is_err()
        {
            warnings.push(Warning::new(
                WarningKind::UnsupportedObject,
                None,
                format!("{}: BMP 그림의 헤더를 읽을 수 없습니다", blob.id),
            ));
        }
    }
}

pub(crate) fn write_with_warnings(
    pages: Vec<Page>,
    fonts: &mut FontBook,
    title: Option<&str>,
    warnings: &mut Vec<Warning>,
) -> Result<Vec<u8>, String> {
    let mut document = Document::new();
    if let Some(title) = title {
        document.set_metadata(
            krilla::metadata::Metadata::new()
                .title(title.to_string())
                .producer("또렷".to_string()),
        );
    }
    let mut images = Images::default();
    let last_use: HashMap<*const ImageData, usize> = pages
        .iter()
        .enumerate()
        .flat_map(|(index, page)| {
            page.items.iter().filter_map(move |item| match item {
                Item::Image { data, .. } => Some((Arc::as_ptr(data), index)),
                _ => None,
            })
        })
        .collect();
    for (index, page) in pages.into_iter().enumerate() {
        let settings =
            PageSettings::from_wh(page.width.max(1.0), page.height.max(1.0)).ok_or("page size")?;
        let mut pdf_page = document.start_page_with(settings);
        let mut surface = pdf_page.surface();
        let scale = page.content_scale();
        let mut pushed = 0_usize;
        if scale != 1.0 {
            surface.push_transform(&Transform::from_scale(scale, scale));
            pushed += 1;
        }
        let drawn = page.items.iter().try_for_each(|item| {
            draw(&mut surface, item, fonts, &mut images, warnings)?;
            match item {
                Item::Clip(_) | Item::Transform(_) => pushed += 1,
                Item::Pop => pushed -= 1,
                _ => {}
            }
            Ok::<(), String>(())
        });
        (0..pushed).for_each(|_| surface.pop());
        surface.finish();
        pdf_page.finish();
        drawn?;
        images.drawn.retain(|data, _| last_use[data] > index);
    }
    document.finish().map_err(|error| format!("pdf: {error:?}"))
}

fn color(value: u32) -> rgb::Color {
    rgb::Color::new(
        ((value >> 16) & 0xFF) as u8,
        ((value >> 8) & 0xFF) as u8,
        (value & 0xFF) as u8,
    )
}

fn fill(value: u32, alpha: f32) -> Fill {
    Fill {
        paint: color(value).into(),
        opacity: NormalizedF32::new(alpha.clamp(0.0, 1.0)).unwrap_or(NormalizedF32::ONE),
        rule: FillRule::NonZero,
    }
}

fn stroke(stroke: &Stroke) -> PdfStroke {
    PdfStroke {
        paint: color(stroke.color).into(),
        width: stroke.width.max(0.01),
        line_cap: LineCap::Butt,
        dash: (!stroke.dash.is_empty()).then(|| StrokeDash {
            array: stroke.dash.clone(),
            offset: 0.0,
        }),
        ..PdfStroke::default()
    }
}

fn path(ops: &[PathOp]) -> Option<Path> {
    let mut builder = PathBuilder::new();
    for op in ops {
        match *op {
            PathOp::Move(x, y) => builder.move_to(x, y),
            PathOp::Line(x, y) => builder.line_to(x, y),
            PathOp::Cubic(x1, y1, x2, y2, x, y) => builder.cubic_to(x1, y1, x2, y2, x, y),
            PathOp::Close => builder.close(),
        }
    }
    builder.finish()
}

fn rect(rect: Rect) -> Option<Path> {
    let mut builder = PathBuilder::new();
    builder.push_rect(krilla::geom::Rect::from_xywh(
        rect.x,
        rect.y,
        rect.width.max(0.0),
        rect.height.max(0.0),
    )?);
    builder.finish()
}

#[derive(Default)]
struct Images {
    drawn: HashMap<*const ImageData, Option<Image>>,
    kept: HashMap<*const u8, BitmapCharge>,
    budget: BitmapBudget,
}

impl Images {
    fn admit(&mut self, source: &[u8], expanded: Option<Expanded>) -> Result<bool, String> {
        let Some(expanded) = expanded else {
            return Ok(false);
        };
        if !expanded.retained {
            if expanded.bytes > LIVE_BITMAP_BYTES {
                return Err(over_image_limit());
            }
        } else if let Entry::Vacant(entry) = self.kept.entry(source.as_ptr()) {
            entry.insert(self.budget.charge(expanded.bytes)?);
        }
        Ok(true)
    }

    fn open(&mut self, data: &ImageData) -> Result<Option<Image>, String> {
        Ok(match data {
            ImageData::Png(bytes) => self
                .admit(bytes, image_header::png(bytes))?
                .then(|| Image::from_png(bytes.clone().into(), true).ok())
                .flatten(),
            ImageData::Jpeg(bytes) => Image::from_jpeg(bytes.clone().into(), true).ok(),
            ImageData::Gif(bytes) => self
                .admit(bytes, image_header::gif(bytes))?
                .then(|| Image::from_gif(bytes.clone().into(), true).ok())
                .flatten(),
            ImageData::Webp(bytes) => self
                .admit(bytes, image_header::webp(bytes))?
                .then(|| Image::from_webp(bytes.clone().into(), true).ok())
                .flatten(),
            ImageData::Bmp(bytes) => Bitmap::decode(bytes, &self.budget)?
                .and_then(|bitmap| Image::from_custom(bitmap, false).ok()),
        })
    }
}

fn over_image_limit() -> String {
    "그림을 푼 크기가 한도(512 MiB)를 넘습니다".into()
}

fn draw(
    surface: &mut Surface,
    item: &Item,
    fonts: &mut FontBook,
    images: &mut Images,
    warnings: &mut Vec<Warning>,
) -> Result<(), String> {
    match item {
        Item::Glyphs(run) => glyphs(surface, run, fonts)?,
        Item::Fill {
            path: ops,
            color,
            alpha,
        } => {
            if let Some(path) = path(ops) {
                surface.set_stroke(None);
                surface.set_fill(Some(fill(*color, *alpha)));
                surface.draw_path(&path);
            }
        }
        Item::Stroke {
            path: ops,
            stroke: s,
        } => {
            if let Some(path) = path(ops) {
                surface.set_fill(None);
                surface.set_stroke(Some(stroke(s)));
                surface.draw_path(&path);
                surface.set_stroke(None);
            }
        }
        Item::Image { data, rect: area } => {
            let key = Arc::as_ptr(data);
            let decoded = match images.drawn.get(&key) {
                Some(decoded) => decoded.clone(),
                None => {
                    let decoded = images.open(data)?;
                    if decoded.is_none() {
                        let format = match data.as_ref() {
                            ImageData::Png(_) => "PNG",
                            ImageData::Jpeg(_) => "JPEG",
                            ImageData::Gif(_) => "GIF",
                            ImageData::Webp(_) => "WebP",
                            ImageData::Bmp(_) => "BMP",
                        };
                        warnings.push(Warning::new(
                            WarningKind::UnsupportedObject,
                            None,
                            format!("{format} 그림을 변환할 수 없어 PDF에서 제외했습니다"),
                        ));
                    }
                    images.drawn.insert(key, decoded.clone());
                    decoded
                }
            };
            let Some(image) = decoded else {
                return Ok(());
            };
            let Some(size) = Size::from_wh(area.width.max(0.01), area.height.max(0.01)) else {
                return Ok(());
            };
            surface.push_transform(&Transform::from_translate(area.x, area.y));
            surface.draw_image(image, size);
            surface.pop();
        }
        Item::LinearFill {
            rect: area,
            from,
            to,
            stops,
        } => {
            if let Some(path) = rect(*area) {
                let gradient = LinearGradient {
                    x1: from.0,
                    y1: from.1,
                    x2: to.0,
                    y2: to.1,
                    transform: Transform::identity(),
                    spread_method: SpreadMethod::Pad,
                    stops: stops
                        .iter()
                        .map(|(offset, value)| Stop {
                            offset: NormalizedF32::new(offset.clamp(0.0, 1.0))
                                .unwrap_or(NormalizedF32::ZERO),
                            color: color(*value).into(),
                            opacity: NormalizedF32::ONE,
                        })
                        .collect(),
                    anti_alias: false,
                };
                surface.set_stroke(None);
                surface.set_fill(Some(Fill {
                    paint: gradient.into(),
                    opacity: NormalizedF32::ONE,
                    rule: FillRule::NonZero,
                }));
                surface.draw_path(&path);
            }
        }
        Item::Clip(area) => match rect(*area) {
            Some(path) => surface.push_clip_path(&path, &FillRule::NonZero),
            None => surface.push_transform(&Transform::identity()),
        },
        Item::Transform([a, b, c, d, e, f]) => {
            surface.push_transform(&Transform::from_row(*a, *b, *c, *d, *e, *f));
        }
        Item::Pop => surface.pop(),
    }
    Ok(())
}

const LIVE_BITMAP_BYTES: u64 = 512 << 20;

#[derive(Default)]
struct BitmapBudget(Arc<AtomicU64>);

impl BitmapBudget {
    fn charge(&self, bytes: u64) -> Result<BitmapCharge, String> {
        let live = self.0.fetch_add(bytes, Ordering::Relaxed);
        let charge = BitmapCharge {
            live: self.0.clone(),
            bytes,
        };
        if live.saturating_add(bytes) > LIVE_BITMAP_BYTES {
            return Err(over_image_limit());
        }
        Ok(charge)
    }
}

struct BitmapCharge {
    live: Arc<AtomicU64>,
    bytes: u64,
}

impl Drop for BitmapCharge {
    fn drop(&mut self) {
        self.live.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

#[derive(Clone)]
struct Bitmap(Arc<BitmapPixels>);

struct BitmapPixels {
    source: Arc<Vec<u8>>,
    size: (u32, u32),
    color: Vec<u8>,
    alpha: Option<Vec<u8>>,
    _charge: BitmapCharge,
}

impl Bitmap {
    fn decode(source: &Arc<Vec<u8>>, budget: &BitmapBudget) -> Result<Option<Self>, String> {
        let Ok(header) = BmpDecoder::new(Cursor::new(source.as_slice())) else {
            return Ok(None);
        };
        let size = header.dimensions();
        let bytes_per_pixel = match header.color_type() {
            ColorType::Rgb8 => 3,
            ColorType::L8 => 1 + 3,
            _ => 4 + 3 + 1,
        };
        let charge = budget
            .charge((u64::from(size.0) * u64::from(size.1)).saturating_mul(bytes_per_pixel))?;
        let mut limits = Limits::default();
        limits.max_image_width = Some(size.0);
        limits.max_image_height = Some(size.1);
        limits.max_alloc = Some(LIVE_BITMAP_BYTES);
        let mut reader = ImageReader::with_format(Cursor::new(source.as_slice()), ImageFormat::Bmp);
        reader.limits(limits);
        let Ok(decoded) = reader.decode() else {
            return Ok(None);
        };
        let (color, alpha) = match decoded {
            DynamicImage::ImageRgba8(rgba) => {
                let color = rgba.pixels().flat_map(|p| [p[0], p[1], p[2]]).collect();
                let alpha: Vec<u8> = rgba.pixels().map(|p| p[3]).collect();
                (color, alpha.iter().any(|&a| a != 255).then_some(alpha))
            }
            other => (other.into_rgb8().into_raw(), None),
        };
        Ok(Some(Self(Arc::new(BitmapPixels {
            source: source.clone(),
            size,
            color,
            alpha,
            _charge: charge,
        }))))
    }
}

impl Hash for Bitmap {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.source.hash(state);
    }
}

impl CustomImage for Bitmap {
    fn color_channel(&self) -> &[u8] {
        &self.0.color
    }

    fn alpha_channel(&self) -> Option<&[u8]> {
        self.0.alpha.as_deref()
    }

    fn bits_per_component(&self) -> BitsPerComponent {
        BitsPerComponent::Eight
    }

    fn size(&self) -> (u32, u32) {
        self.0.size
    }

    fn icc_profile(&self) -> Option<&[u8]> {
        None
    }

    fn color_space(&self) -> ImageColorspace {
        ImageColorspace::Rgb
    }
}

fn glyphs(surface: &mut Surface, run: &GlyphRun, fonts: &mut FontBook) -> Result<(), String> {
    if run.glyphs.is_empty() || run.size <= 0.0 {
        return Ok(());
    }
    if fonts.embedding(run.face).is_none() {
        return Err(format!(
            "page uses font face {} that is no longer indexed; write the previous document's pages before rendering another",
            run.face
        ));
    }
    let (font, glyph_ids) = if let Some(font) = fonts.pdf_font(run.face) {
        (font, run.glyphs.iter().map(|(glyph, _)| *glyph).collect())
    } else {
        let (face, font) = substitute(fonts, run).ok_or_else(|| {
            format!(
                "font face {} cannot be loaded and has no substitute",
                run.face
            )
        })?;
        (font, substitute_glyphs(fonts, run, face))
    };
    let scale = run.scale_x.max(0.05);
    let skew = if run.italic { -0.22 } else { 0.0 };
    surface.push_transform(&Transform::from_row(
        scale,
        0.0,
        skew,
        1.0,
        run.origin.0,
        run.origin.1,
    ));
    let bold = run.bold_stroke.map(|width| PdfStroke {
        paint: color(run.color).into(),
        width,
        ..PdfStroke::default()
    });
    surface.set_stroke(bold);
    draw_text(surface, run, scale, font, &glyph_ids);
    surface.set_stroke(None);
    surface.pop();
    Ok(())
}

fn substitute(fonts: &mut FontBook, run: &GlyphRun) -> Option<(usize, krilla::text::Font)> {
    let (face, _) = fonts.fallback(run.face, run.bold_stroke.is_some())?;
    let font = fonts.pdf_font(face)?;
    Some((face, font))
}

fn substitute_glyphs(fonts: &mut FontBook, run: &GlyphRun, face: usize) -> Vec<u32> {
    run.glyphs
        .iter()
        .enumerate()
        .map(|(index, _)| {
            run.ranges
                .get(index)
                .and_then(|range| run.text.get(range.clone()))
                .and_then(|cluster| cluster.chars().next())
                .and_then(|character| fonts.glyph(face, character))
                .map_or(0, |info| info.glyph)
        })
        .collect()
}

fn draw_text(
    surface: &mut Surface,
    run: &GlyphRun,
    scale: f32,
    font: krilla::text::Font,
    glyph_ids: &[u32],
) {
    let local: Vec<f32> = run.glyphs.iter().map(|(_, x)| x / scale).collect();
    if local.is_empty() {
        return;
    }
    let glyphs: Vec<KrillaGlyph> = (0..local.len())
        .map(|index| {
            let advance = local
                .get(index + 1)
                .map_or(0.0, |next| (next - local[index]) / run.size);
            let range = run.ranges.get(index).cloned().unwrap_or(0..0);
            KrillaGlyph::new(
                GlyphId::new(glyph_ids.get(index).copied().unwrap_or(0)),
                advance,
                0.0,
                0.0,
                0.0,
                range,
                None,
            )
            .with_pdf_character_spacing(run.pdf_character_spacing.unwrap_or(0.0))
        })
        .collect();
    surface.set_fill(Some(fill(run.color, 1.0)));
    surface.draw_glyphs(
        Point::from_xy(local[0], 0.0),
        &glyphs,
        font,
        &run.text,
        run.size,
        false,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncated_bmp_headers_and_pixels_warn_without_aborting_the_pdf() {
        for data in [
            "Qk0=",
            "Qk06AAAAAAAAADYAAAAoAAAAAQAAAAEAAAABABgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        ] {
            let source = format!(
                r#"<HWPML><BODY><SECTION><P><TEXT><PICTURE>
                <SHAPEOBJECT><SIZE Width="1000" Height="1000"/><POSITION TreatAsChar="true"/></SHAPEOBJECT>
                <IMAGE BinItem="1"/></PICTURE></TEXT></P></SECTION></BODY>
                <TAIL><BINDATASTORAGE><BINDATA Id="1" Compress="false">{data}</BINDATA></BINDATASTORAGE></TAIL></HWPML>"#
            );
            let output = crate::to_pdf(source.as_bytes(), None, &mut FontBook::default()).unwrap();
            assert!(output.pdf.starts_with(b"%PDF-"));
            assert_eq!(output.warnings.len(), 1, "{data}: {:?}", output.warnings);
            assert!(output.warnings[0].detail.contains("BMP"));
        }
    }

    #[test]
    fn actual_text_wraps_only_multi_glyph_runs_with_character_spacing() {
        let mut fonts = FontBook::default();
        fonts.add_bytes(
            "test.ttf".into(),
            include_bytes!("../../assets/fonts/LiberationSans-Regular.ttf"),
        );
        let face = fonts.find("Liberation Sans", false).unwrap().0;
        let mut document = Document::new_with(krilla::SerializeSettings {
            compress_content_streams: false,
            ..Default::default()
        });
        let mut page = document.start_page();
        let mut surface = page.surface();
        for (x, text, spacing) in [
            (10.0, "SECTION_0", Some(2.0)),
            (110.0, "0", Some(2.0)),
            (130.0, "ABC", None),
        ] {
            let run = GlyphRun {
                face,
                size: 10.0,
                origin: (x, 20.0),
                scale_x: 1.0,
                pdf_character_spacing: spacing,
                italic: false,
                bold_stroke: None,
                color: 0,
                glyphs: text
                    .char_indices()
                    .map(|(i, ch)| (fonts.glyph(face, ch).unwrap().glyph, i as f32 * 9.0))
                    .collect(),
                text: text.into(),
                ranges: (0..text.len()).map(|i| i..i + 1).collect(),
            };
            glyphs(&mut surface, &run, &mut fonts).unwrap();
        }
        surface.finish();
        page.finish();
        let pdf = document.finish().unwrap();
        let content = String::from_utf8_lossy(&pdf);
        assert_eq!(content.matches("/ActualText").count(), 1);
        let (_, span) = content
            .split_once("/Span<</ActualText(SECTION_0)>>BDC")
            .unwrap();
        let (marked, _) = span.split_once("EMC").unwrap();
        assert!(marked.contains("2 Tc["));
        assert!(marked.contains("]TJ 0 Tc"));
    }

    #[test]
    fn bitmap_charges_are_held_while_live_and_released_on_drop() {
        let mut source = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(4, 4)
            .write_to(&mut source, ImageFormat::Bmp)
            .unwrap();
        let source = Arc::new(source.into_inner());
        let budget = BitmapBudget::default();
        let bitmap = Bitmap::decode(&source, &budget).unwrap().unwrap();
        let clone = bitmap.clone();
        drop(bitmap);
        assert_eq!(budget.0.load(Ordering::Relaxed), 4 * 4 * 3);
        assert!(budget.charge(LIVE_BITMAP_BYTES).is_err());
        assert_eq!(budget.0.load(Ordering::Relaxed), 4 * 4 * 3);
        drop(clone);
        assert!(budget.charge(LIVE_BITMAP_BYTES).is_ok());
        assert_eq!(budget.0.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn retained_images_are_charged_once_per_source_and_temporary_ones_never() {
        let mut images = Images::default();
        let expanded = |retained| {
            Some(Expanded {
                bytes: LIVE_BITMAP_BYTES,
                retained,
            })
        };
        let (first, second) = (vec![0_u8], vec![0_u8]);
        assert_eq!(images.admit(&second, expanded(false)), Ok(true));
        assert_eq!(images.admit(&first, expanded(true)), Ok(true));
        assert_eq!(images.admit(&first, expanded(true)), Ok(true));
        assert!(images.admit(&second, expanded(true)).is_err());
    }
}

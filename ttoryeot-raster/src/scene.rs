use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use image::{DynamicImage, ImageFormat};
use ttoryeot_fonts::fonts::{FaceId, FontBook};
use ttoryeot_layout::scene::{GlyphRun, ImageData, ImageEffect, Item, Page, PathOp, Rect};
use vello_cpu::color::{AlphaColor, Srgb, palette::css::WHITE};
use vello_cpu::kurbo::{Affine, BezPath, Cap, Join, Rect as Bounds, Stroke};
use vello_cpu::peniko::{
    Blob, ColorStop, Extend, Fill, FontData, Gradient, ImageAlphaType, ImageSampler,
};
use vello_cpu::{
    Glyph, Image, ImageSource, PixelMetadata, Pixmap, PixmapMut, RasterizerSettings, RenderContext,
    Resources, TargetInit,
};

use crate::{MAX_DPI, POINTS_PER_INCH, PageImage, PixelSize, RasterError, encode_rgba, ordered};

const MAX_DECODE_ALLOC: u64 = 512 << 20;
const PAGE_IMAGE_BYTES: u64 = 512 << 20;

pub struct RgbaPage {
    pub width: u16,
    pub height: u16,
    pub rgba: Vec<u8>,
}

pub fn render_scene_page_rgba(
    page: &Page,
    fonts: &mut FontBook,
    scale: f32,
    max_pixels: u32,
) -> Result<RgbaPage, RasterError> {
    let size = PixelSize::checked_with_limit((page.width, page.height), scale, max_pixels)
        .ok_or_else(|| RasterError::Encode("invalid raster dimensions".into()))?;
    let pages = std::slice::from_ref(page);
    let faces = Faces::collect(pages, fonts)?;
    let images = Images::collect(pages);
    let mut worker = Worker::default();
    worker.render_rgba(page, 0, &size, scale, &faces, &images)?;
    Ok(RgbaPage {
        width: size.width,
        height: size.height,
        rgba: worker.rgba,
    })
}

pub fn render_scene_pages<E: From<RasterError>>(
    pages: &[Page],
    numbers: &[usize],
    fonts: &mut FontBook,
    dpi: u32,
    each: impl FnMut(usize, PageImage) -> Result<(), E>,
) -> Result<(), E> {
    render_scene_pages_counting(pages, numbers, fonts, dpi, each).map(|_| ())
}

pub fn render_scene_pages_counting<E: From<RasterError>>(
    pages: &[Page],
    numbers: &[usize],
    fonts: &mut FontBook,
    dpi: u32,
    mut each: impl FnMut(usize, PageImage) -> Result<(), E>,
) -> Result<usize, E> {
    if !(1..=MAX_DPI).contains(&dpi) {
        return Err(RasterError::Dpi(dpi).into());
    }
    let scale = dpi as f32 / POINTS_PER_INCH;
    let sizes = numbers
        .iter()
        .enumerate()
        .map(|(index, &number)| {
            let page = pages.get(index).ok_or(RasterError::PageMissing(number))?;
            PixelSize::checked((page.width, page.height), scale)
                .ok_or(RasterError::Size { page: number, dpi })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let pages = &pages[..sizes.len()];
    let faces = Faces::collect(pages, fonts)?;
    let images = Images::collect(pages);
    let largest = sizes.iter().map(PixelSize::area).max().unwrap_or(0);
    ordered::run(
        pages.len(),
        ordered::workers(pages.len(), largest),
        Worker::default,
        |worker, index| worker.page(&pages[index], index, &sizes[index], scale, &faces, &images),
        |index, image| each(numbers[index], image?),
    )?;
    Ok(images.unreadable())
}

struct Face {
    data: FontData,
    substitute: Option<FaceId>,
}

#[derive(Default)]
struct Faces {
    loaded: HashMap<(FaceId, bool), Face>,
    substituted: HashMap<(usize, usize), Vec<u32>>,
}

impl Faces {
    fn collect(pages: &[Page], fonts: &mut FontBook) -> Result<Self, RasterError> {
        let mut faces = Self::default();
        for (page_index, page) in pages.iter().enumerate() {
            for (item_index, item) in page.items.iter().enumerate() {
                let Item::Glyphs(run) = item else { continue };
                if run.glyphs.is_empty() || run.size <= 0.0 {
                    continue;
                }
                let face = match faces.loaded.entry(face_key(run)) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => entry.insert(load(fonts, run)?),
                };
                if let Some(substitute) = face.substitute {
                    let glyphs = substitute_glyphs(fonts, run, substitute);
                    faces.substituted.insert((page_index, item_index), glyphs);
                }
            }
        }
        Ok(faces)
    }
}

fn face_key(run: &GlyphRun) -> (FaceId, bool) {
    (run.face, run.bold_stroke.is_some())
}

fn load(fonts: &mut FontBook, run: &GlyphRun) -> Result<Face, RasterError> {
    if fonts.embedding(run.face).is_none() {
        return Err(RasterError::Encode(format!(
            "page uses font face {} that is no longer indexed",
            run.face
        )));
    }
    let font = |(bytes, index)| FontData::new(Blob::new(bytes), index);
    if let Some(found) = fonts.display_font(run.face) {
        return Ok(Face {
            data: font(found),
            substitute: None,
        });
    }
    fonts
        .fallback(run.face, run.bold_stroke.is_some())
        .and_then(|(face, _)| {
            Some(Face {
                data: font(fonts.display_font(face)?),
                substitute: Some(face),
            })
        })
        .ok_or_else(|| {
            RasterError::Encode(format!(
                "font face {} cannot be loaded and has no substitute",
                run.face
            ))
        })
}

fn substitute_glyphs(fonts: &mut FontBook, run: &GlyphRun, face: FaceId) -> Vec<u32> {
    (0..run.glyphs.len())
        .map(|index| {
            run.ranges
                .get(index)
                .and_then(|range| run.text.get(range.clone()))
                .and_then(|cluster| cluster.chars().next())
                .and_then(|character| fonts.glyph(face, character))
                .map_or(0, |info| info.glyph)
        })
        .collect()
}

type ImageKey = (usize, ImageEffect);

enum Decoded {
    Pending,
    Ready(Arc<Pixmap>),
    Released,
    TooLarge,
    Unreadable,
}

struct Slot {
    source: Arc<Vec<u8>>,
    format: ImageFormat,
    effect: ImageEffect,
    pages_left: AtomicUsize,
    decoded: Mutex<Decoded>,
}

impl Slot {
    fn pixmap(&self) -> Result<Option<Arc<Pixmap>>, RasterError> {
        let mut decoded = self.decoded.lock().unwrap_or_else(PoisonError::into_inner);
        if matches!(*decoded, Decoded::Pending) {
            *decoded = decode_image(&self.source, self.format, self.effect);
        }
        match &*decoded {
            Decoded::Ready(pixmap) => Ok(Some(Arc::clone(pixmap))),
            Decoded::TooLarge => Err(RasterError::Encode(
                "그림을 푼 크기가 한도(512 MiB)를 넘습니다".into(),
            )),
            _ => Ok(None),
        }
    }

    fn release(&self) {
        if self.pages_left.fetch_sub(1, Ordering::AcqRel) == 1 {
            let mut decoded = self.decoded.lock().unwrap_or_else(PoisonError::into_inner);
            if matches!(*decoded, Decoded::Ready(_)) {
                *decoded = Decoded::Released;
            }
        }
    }
}

struct Images<'a> {
    slots: HashMap<ImageKey, Slot>,
    pages: &'a [Page],
}

impl<'a> Images<'a> {
    fn collect(pages: &'a [Page]) -> Self {
        let mut slots: HashMap<ImageKey, Slot> = HashMap::new();
        for page in pages {
            let mut seen = HashSet::new();
            for item in &page.items {
                let Item::Image { data, .. } = item else {
                    continue;
                };
                let (source, format, effect) = unwrap_source(data);
                let key = image_key(data);
                let slot = slots.entry(key).or_insert_with(|| Slot {
                    source: Arc::clone(source),
                    format,
                    effect,
                    pages_left: AtomicUsize::new(0),
                    decoded: Mutex::new(Decoded::Pending),
                });
                if seen.insert(key) {
                    *slot.pages_left.get_mut() += 1;
                }
            }
        }
        Self { slots, pages }
    }

    fn on_page(&self, page: &Page) -> Result<HashMap<ImageKey, Arc<Pixmap>>, RasterError> {
        let mut pixmaps = HashMap::new();
        let mut bytes = 0_u64;
        for item in &page.items {
            let Item::Image { data, .. } = item else {
                continue;
            };
            let key = image_key(data);
            if let Entry::Vacant(entry) = pixmaps.entry(key)
                && let Some(slot) = self.slots.get(&key)
                && let Some(pixmap) = slot.pixmap()?
            {
                bytes += u64::from(pixmap.width()) * u64::from(pixmap.height()) * 4;
                if bytes > PAGE_IMAGE_BYTES {
                    return Err(RasterError::Encode(
                        "그림을 푼 크기가 한도(512 MiB)를 넘습니다".into(),
                    ));
                }
                entry.insert(pixmap);
            }
        }
        Ok(pixmaps)
    }

    fn release(&self, page: &Page) {
        let keys: HashSet<ImageKey> = page
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Image { data, .. } => Some(image_key(data)),
                _ => None,
            })
            .collect();
        for slot in keys.iter().filter_map(|key| self.slots.get(key)) {
            slot.release();
        }
    }

    fn unreadable(&self) -> usize {
        self.pages
            .iter()
            .flat_map(|page| &page.items)
            .filter_map(|item| match item {
                Item::Image { data, .. } => {
                    let slot = self.slots.get(&image_key(data))?;
                    let decoded = slot.decoded.lock().unwrap_or_else(PoisonError::into_inner);
                    matches!(*decoded, Decoded::Unreadable).then(|| Arc::as_ptr(data))
                }
                _ => None,
            })
            .collect::<HashSet<_>>()
            .len()
    }
}

fn image_key(data: &ImageData) -> ImageKey {
    let (source, _, effect) = unwrap_source(data);
    (Arc::as_ptr(source) as usize, effect)
}

fn unwrap_source(data: &ImageData) -> (&Arc<Vec<u8>>, ImageFormat, ImageEffect) {
    match data {
        ImageData::Bmp(bytes) => (bytes, ImageFormat::Bmp, ImageEffect::None),
        ImageData::Gif(bytes) => (bytes, ImageFormat::Gif, ImageEffect::None),
        ImageData::Jpeg(bytes) => (bytes, ImageFormat::Jpeg, ImageEffect::None),
        ImageData::Png(bytes) => (bytes, ImageFormat::Png, ImageEffect::None),
        ImageData::Webp(bytes) => (bytes, ImageFormat::WebP, ImageEffect::None),
        ImageData::Filtered { source, effect } => {
            let (bytes, format, _) = unwrap_source(source);
            (bytes, format, *effect)
        }
    }
}

fn header_exceeds_limit(data: &[u8], format: ImageFormat) -> bool {
    if format == ImageFormat::Png
        && data.len() >= 24
        && &data[..8] == b"\x89PNG\r\n\x1a\n"
        && &data[12..16] == b"IHDR"
    {
        let width = u32::from_be_bytes([data[16], data[17], data[18], data[19]]);
        let height = u32::from_be_bytes([data[20], data[21], data[22], data[23]]);
        return u64::from(width)
            .saturating_mul(u64::from(height))
            .saturating_mul(4)
            > MAX_DECODE_ALLOC;
    }
    let reader = image::ImageReader::with_format(Cursor::new(data), format);
    if let Ok((width, height)) = reader.into_dimensions() {
        return u64::from(width)
            .saturating_mul(u64::from(height))
            .saturating_mul(4)
            > MAX_DECODE_ALLOC;
    }
    false
}

fn decode_image(data: &[u8], format: ImageFormat, effect: ImageEffect) -> Decoded {
    if header_exceeds_limit(data, format) {
        return Decoded::TooLarge;
    }
    let mut reader = image::ImageReader::with_format(Cursor::new(data), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(u32::from(u16::MAX));
    limits.max_image_height = Some(u32::from(u16::MAX));
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    reader.limits(limits);
    let image = match reader.decode() {
        Ok(image) => image,
        Err(image::ImageError::Limits(_)) => return Decoded::TooLarge,
        Err(_) => return Decoded::Unreadable,
    };
    let opaque = match &image {
        DynamicImage::ImageRgb8(_) | DynamicImage::ImageLuma8(_) => true,
        DynamicImage::ImageRgba8(rgba) => rgba.pixels().all(|pixel| pixel[3] == u8::MAX),
        DynamicImage::ImageLumaA8(gray) => gray.pixels().all(|pixel| pixel[1] == u8::MAX),
        _ => false,
    };
    let mut rgba = image.into_rgba8();
    if effect != ImageEffect::None {
        for pixel in rgba.pixels_mut() {
            let mut y = ((77 * u32::from(pixel[0])
                + 150 * u32::from(pixel[1])
                + 29 * u32::from(pixel[2])
                + 128)
                >> 8) as u8;
            if effect == ImageEffect::BlackWhite {
                y = if y >= 128 { 255 } else { 0 };
            }
            pixel[0] = y;
            pixel[1] = y;
            pixel[2] = y;
        }
    }
    let (width, height) = rgba.dimensions();
    let alpha_type = if opaque {
        ImageAlphaType::AlphaPremultiplied
    } else {
        ImageAlphaType::Alpha
    };
    let (Ok(width), Ok(height)) = (width.try_into(), height.try_into()) else {
        return Decoded::TooLarge;
    };
    Decoded::Ready(Arc::new(Pixmap::from_parts(
        rgba.into_raw(),
        width,
        height,
        PixelMetadata {
            alpha_type,
            may_have_transparency: !opaque,
        },
    )))
}

enum Scope {
    Clip,
    Transform(Affine),
}

#[derive(Default)]
struct Worker {
    context: Option<RenderContext>,
    resources: Resources,
    path: BezPath,
    stops: Vec<ColorStop>,
    scopes: Vec<Scope>,
    rgba: Vec<u8>,
}

impl Worker {
    fn render_rgba(
        &mut self,
        page: &Page,
        page_index: usize,
        size: &PixelSize,
        scale: f32,
        faces: &Faces,
        images: &Images<'_>,
    ) -> Result<(), RasterError> {
        let pixmaps = images.on_page(page)?;
        let Self {
            context,
            resources,
            path,
            stops,
            scopes,
            rgba,
        } = self;
        let ctx = match context {
            Some(ctx) if ctx.width() == size.width && ctx.height() == size.height => ctx,
            _ => context.insert(RenderContext::new(size.width, size.height)),
        };
        ctx.reset();
        ctx.set_transform(Affine::scale(f64::from(scale * page.content_scale())));
        for (item_index, item) in page.items.iter().enumerate() {
            match item {
                Item::Glyphs(run) => {
                    if let Some(face) = faces.loaded.get(&face_key(run)) {
                        let substituted = faces.substituted.get(&(page_index, item_index));
                        glyphs(ctx, resources, &face.data, run, substituted)?;
                    }
                }
                Item::FillRect {
                    rect,
                    color: rgb,
                    alpha,
                } => {
                    ctx.set_paint(color(*rgb).multiply_alpha(alpha.clamp(0.0, 1.0)));
                    ctx.fill_rect(&bounds(*rect));
                }
                Item::Fill {
                    path: ops,
                    color: rgb,
                    alpha,
                } => {
                    ctx.set_paint(color(*rgb).multiply_alpha(alpha.clamp(0.0, 1.0)));
                    ctx.fill_path(path_of(path, ops));
                }
                Item::FillEvenOdd {
                    path: ops,
                    color: rgb,
                    alpha,
                } => {
                    ctx.set_fill_rule(Fill::EvenOdd);
                    ctx.set_paint(color(*rgb).multiply_alpha(alpha.clamp(0.0, 1.0)));
                    ctx.fill_path(path_of(path, ops));
                    ctx.set_fill_rule(Fill::NonZero);
                }
                Item::Stroke { path: ops, stroke } => {
                    ctx.set_paint(color(stroke.color));
                    let dash = stroke.dash.iter().map(|&length| f64::from(length));
                    let width = visible_width(ctx.transform(), stroke.width.max(0.01), 1.0);
                    ctx.set_stroke(pdf_stroke(width).with_dashes(0.0, dash));
                    ctx.stroke_path(path_of(path, ops));
                }
                Item::LinearFill(fill_spec) => {
                    stops.clear();
                    stops.extend(
                        fill_spec
                            .stops
                            .iter()
                            .map(|&(at, rgb)| ColorStop::from((at.clamp(0.0, 1.0), color(rgb)))),
                    );
                    ctx.set_paint(
                        Gradient::new_linear(point(fill_spec.from), point(fill_spec.to))
                            .with_stops(stops.as_slice()),
                    );
                    ctx.fill_rect(&bounds(fill_spec.rect));
                }
                Item::Image { data, rect } => {
                    if let Some(pixmap) = pixmaps.get(&image_key(data)) {
                        draw_image(ctx, Arc::clone(pixmap), *rect);
                    }
                }
                Item::Clip(rect) if rect.width > 0.0 && rect.height > 0.0 => {
                    ctx.push_clip_rect(&bounds(*rect));
                    scopes.push(Scope::Clip);
                }
                Item::Clip(_) => scopes.push(Scope::Transform(*ctx.transform())),
                Item::Transform(matrix) => {
                    let previous = *ctx.transform();
                    scopes.push(Scope::Transform(previous));
                    ctx.set_transform(previous * Affine::new(matrix.map(f64::from)));
                }
                Item::Pop => match scopes.pop() {
                    Some(Scope::Transform(previous)) => ctx.set_transform(previous),
                    Some(Scope::Clip) => ctx.pop_clip(),
                    None => {}
                },
            }
        }
        while let Some(scope) = scopes.pop() {
            if let Scope::Clip = scope {
                ctx.pop_clip();
            }
        }
        rgba.resize(size.area() as usize * 4, 0);
        let target = PixmapMut::new(size.width, size.height, rgba)
            .ok_or_else(|| RasterError::Encode("pixel buffer size mismatch".into()))?;
        ctx.flush();
        ctx.render_with(
            target,
            resources,
            RasterizerSettings {
                target_init: TargetInit::Clear(WHITE),
                ..Default::default()
            },
        );
        ctx.reset();
        drop(pixmaps);
        images.release(page);
        Ok(())
    }

    fn page(
        &mut self,
        page: &Page,
        page_index: usize,
        size: &PixelSize,
        scale: f32,
        faces: &Faces,
        images: &Images<'_>,
    ) -> Result<PageImage, RasterError> {
        self.render_rgba(page, page_index, size, scale, faces, images)?;
        let (width, height) = (u32::from(size.width), u32::from(size.height));
        Ok(PageImage {
            width,
            height,
            png: encode_rgba(&self.rgba, width, height)?,
        })
    }
}

fn point((x, y): (f32, f32)) -> (f64, f64) {
    (f64::from(x), f64::from(y))
}

fn bounds(rect: Rect) -> Bounds {
    Bounds::from_points(
        point((rect.x, rect.y)),
        point((rect.right(), rect.bottom())),
    )
}

fn color(rgb: u32) -> AlphaColor<Srgb> {
    AlphaColor::from_rgba8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255)
}

fn pdf_stroke(width: f32) -> Stroke {
    Stroke::new(f64::from(width))
        .with_caps(Cap::Butt)
        .with_join(Join::Miter)
        .with_miter_limit(10.0)
}

fn visible_width(transform: &Affine, width: f32, min_pixels: f32) -> f32 {
    let [a, b, c, d, ..] = transform.as_coeffs();
    let factor = a.hypot(b).max(c.hypot(d)) as f32;
    if factor > 0.0 && width * factor < min_pixels {
        min_pixels / factor
    } else {
        width
    }
}

fn path_of<'a>(path: &'a mut BezPath, ops: &[PathOp]) -> &'a BezPath {
    path.truncate(0);
    for &op in ops {
        match op {
            PathOp::Move(x, y) => path.move_to(point((x, y))),
            PathOp::Line(x, y) => path.line_to(point((x, y))),
            PathOp::Cubic(x1, y1, x2, y2, x, y) => {
                path.curve_to(point((x1, y1)), point((x2, y2)), point((x, y)))
            }
            PathOp::Close => path.close_path(),
        }
    }
    path
}

fn glyphs(
    ctx: &mut RenderContext,
    resources: &mut Resources,
    font: &FontData,
    run: &GlyphRun,
    substituted: Option<&Vec<u32>>,
) -> Result<(), RasterError> {
    if run.glyphs.is_empty() || run.size <= 0.0 {
        return Ok(());
    }
    let scale = run.scale_x.max(0.05);
    let skew = if run.italic { -0.22 } else { 0.0 };
    let previous = *ctx.transform();
    ctx.set_transform(
        previous
            * Affine::new([
                f64::from(scale),
                0.0,
                skew,
                1.0,
                f64::from(run.origin.0),
                f64::from(run.origin.1),
            ]),
    );
    ctx.set_paint(color(run.color));
    let entries = || {
        run.glyphs
            .iter()
            .enumerate()
            .map(|(index, &(id, x))| Glyph {
                id: substituted.map_or(id, |ids| ids[index]),
                x: x / scale,
                y: 0.0,
            })
    };
    let failed = |error| RasterError::Encode(format!("font face {}: {error:?}", run.face));
    ctx.glyph_run(resources, font)
        .font_size(run.size)
        .hint(false)
        .fill_glyphs(entries())
        .map_err(failed)?;
    if let Some(width) = run.bold_stroke {
        ctx.set_stroke(pdf_stroke(visible_width(ctx.transform(), width, 0.25)));
        ctx.glyph_run(resources, font)
            .font_size(run.size)
            .hint(false)
            .stroke_glyphs(entries())
            .map_err(failed)?;
    }
    ctx.set_transform(previous);
    Ok(())
}

fn draw_image(ctx: &mut RenderContext, pixmap: Arc<Pixmap>, rect: Rect) {
    let matrix = Affine::translate(point((rect.x, rect.y)))
        * Affine::scale_non_uniform(
            f64::from(rect.width.max(0.01)) / f64::from(pixmap.width()),
            f64::from(rect.height.max(0.01)) / f64::from(pixmap.height()),
        );
    ctx.set_paint_transform(matrix);
    ctx.set_paint(Image {
        image: ImageSource::Pixmap(pixmap),
        sampler: ImageSampler {
            x_extend: Extend::Pad,
            y_extend: Extend::Pad,
            ..Default::default()
        },
    });
    ctx.fill_rect(&bounds(rect));
    ctx.reset_paint_transform();
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageEncoder;
    use ttoryeot_layout::scene::{Stroke as SceneStroke, rect_path};

    fn page(items: Vec<Item>) -> Page {
        Page {
            width: 48.0,
            height: 40.0,
            scale: 1.0,
            items,
        }
    }

    fn rgb(image: &PageImage) -> Vec<u8> {
        let mut reader = png::Decoder::new(Cursor::new(&image.png))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgb);
        assert_eq!((info.width, info.height), (image.width, image.height));
        pixels
    }

    fn at(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 3] {
        let start = ((y * width + x) * 3) as usize;
        pixels[start..start + 3].try_into().unwrap()
    }

    fn render(pages: &[Page], numbers: &[usize], fonts: &mut FontBook) -> Vec<PageImage> {
        let mut images = Vec::new();
        render_scene_pages::<RasterError>(pages, numbers, fonts, 72, |_, image| {
            images.push(image);
            Ok(())
        })
        .unwrap();
        images
    }

    #[test]
    fn scene_pages_draw_images_strokes_and_clips_into_rgb_pngs() {
        let mut source = Vec::new();
        image::codecs::png::PngEncoder::new(&mut source)
            .write_image(&[255, 0, 0], 1, 1, image::ExtendedColorType::Rgb8)
            .unwrap();
        let red = Arc::new(ImageData::Png(Arc::new(source)));
        let broken = Arc::new(ImageData::Png(Arc::new(vec![1, 2, 3])));
        let image = |data: &Arc<ImageData>, x| Item::Image {
            data: Arc::clone(data),
            rect: Rect::new(x, 0.0, 6.0, 6.0),
        };
        let pages = [
            page(vec![
                image(&red, 0.0),
                image(&broken, 20.0),
                Item::Stroke {
                    path: vec![PathOp::Move(4.0, 20.0), PathOp::Line(30.0, 20.0)],
                    stroke: Box::new(SceneStroke {
                        width: 4.0,
                        color: 0x0000ff,
                        dash: Vec::new(),
                    }),
                },
                Item::Clip(Rect::new(0.0, 30.0, 8.0, 8.0)),
                Item::Fill {
                    path: rect_path(Rect::new(0.0, 30.0, 40.0, 8.0)),
                    color: 0,
                    alpha: 1.0,
                },
            ]),
            page(vec![Item::Pop, image(&red, 10.0), image(&broken, 20.0)]),
        ];
        let mut drawn = Vec::new();
        let unreadable = render_scene_pages_counting::<RasterError>(
            &pages,
            &[3, 7],
            &mut FontBook::default(),
            144,
            |number, image| {
                drawn.push((number, image));
                Ok(())
            },
        )
        .unwrap();

        assert_eq!(unreadable, 1);
        assert_eq!(drawn.iter().map(|(n, _)| *n).collect::<Vec<_>>(), [3, 7]);
        let first = &drawn[0].1;
        assert_eq!((first.width, first.height), (96, 80));
        let pixels = rgb(first);
        assert_eq!(at(&pixels, 96, 4, 4), [255, 0, 0]);
        assert_eq!(at(&pixels, 96, 30, 40), [0, 0, 255]);
        assert_eq!(at(&pixels, 96, 4, 66), [0, 0, 0]);
        assert_eq!(at(&pixels, 96, 30, 66), [255, 255, 255]);
        assert_eq!(at(&rgb(&drawn[1].1), 96, 24, 4), [255, 0, 0]);
    }

    #[test]
    fn hairlines_stay_one_pixel_wide() {
        let hairline = page(vec![Item::Stroke {
            path: vec![PathOp::Move(4.0, 10.5), PathOp::Line(30.0, 10.5)],
            stroke: Box::new(SceneStroke {
                width: 0.1,
                color: 0,
                dash: Vec::new(),
            }),
        }]);
        let images = render(&[hairline], &[1], &mut FontBook::default());
        assert_eq!(at(&rgb(&images[0]), 48, 16, 10), [0, 0, 0]);
    }

    #[test]
    fn scene_pages_draw_glyphs_identically_on_every_worker() {
        let mut fonts = FontBook::default();
        let font = include_bytes!("../../assets/fonts/LiberationSans-Regular.ttf");
        fonts.add_bytes("LiberationSans-Regular.ttf".into(), font.as_slice());
        let face = fonts.find("Liberation Sans", false).unwrap().0;
        let glyph = fonts.glyph(face, 'A').unwrap().glyph;
        let letter = || {
            page(vec![Item::Glyphs(Box::new(GlyphRun {
                face,
                size: 30.0,
                origin: (8.0, 32.0),
                scale_x: 1.0,
                pdf_character_spacing: None,
                italic: false,
                bold_stroke: None,
                color: 0,
                glyphs: vec![(glyph, 0.0)],
                text: "A".into(),
                ranges: std::iter::once(0..1).collect(),
            }))])
        };
        let pages: Vec<Page> = (0..9).map(|_| letter()).collect();
        let images = render(&pages, &[1, 2, 3, 4, 5, 6, 7, 8, 9], &mut fonts);

        assert_eq!(images.len(), 9);
        let dark = rgb(&images[0])
            .chunks(3)
            .filter(|pixel| pixel[0] < 128)
            .count();
        assert!(dark > 80, "{dark}");
        assert!(images.iter().all(|image| image.png == images[0].png));
    }

    #[test]
    fn scene_pages_are_all_validated_before_any_is_drawn() {
        let mut huge = page(Vec::new());
        huge.width = 70_000.0;
        let pages = [page(Vec::new()), huge];
        let refuse = |pages: &[Page], numbers: &[usize], dpi| {
            render_scene_pages::<RasterError>(
                pages,
                numbers,
                &mut FontBook::default(),
                dpi,
                |_, _| panic!("a page was drawn"),
            )
        };
        assert_eq!(
            refuse(&pages, &[4, 5], 72),
            Err(RasterError::Size { page: 5, dpi: 72 })
        );
        assert_eq!(
            refuse(&pages[..1], &[4, 5], 72),
            Err(RasterError::PageMissing(5))
        );
        assert_eq!(refuse(&pages, &[4], 0), Err(RasterError::Dpi(0)));
    }
}

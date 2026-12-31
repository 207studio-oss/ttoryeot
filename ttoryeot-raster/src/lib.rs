#![forbid(unsafe_code)]

mod ordered;
mod scene;

use std::collections::HashMap;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::page::Page;
use hayro::vello_cpu::Pixmap;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};

pub const DEFAULT_DPI: u32 = 144;
pub const MAX_DPI: u32 = 1200;
const MAX_PIXELS: u32 = 100_000_000;
const RASTER_BUCKET: u16 = 128;
const MAX_SIDE: u16 = u16::MAX / RASTER_BUCKET * RASTER_BUCKET;
const POINTS_PER_INCH: f32 = 72.0;

pub use scene::{
    RgbaPage, render_scene_page_rgba, render_scene_pages, render_scene_pages_counting,
};

pub struct PageImage {
    pub width: u32,
    pub height: u32,
    pub png: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RasterError {
    Dpi(u32),
    Decode(String),
    PageMissing(usize),
    Size { page: usize, dpi: u32 },
    Encode(String),
}

impl std::fmt::Display for RasterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Dpi(dpi) => write!(f, "DPI는 1에서 {MAX_DPI} 사이여야 합니다: {dpi}"),
            Self::Decode(error) => write!(f, "PDF를 다시 읽지 못했습니다: {error}"),
            Self::PageMissing(page) => write!(f, "{page}쪽이 없습니다"),
            Self::Size { page, dpi } => write!(
                f,
                "{page}쪽은 {dpi} DPI에서 그릴 수 있는 크기가 아닙니다. 각 변은 1~{MAX_SIDE}화소, 넓이는 {MAX_PIXELS}화소 이하여야 합니다"
            ),
            Self::Encode(error) => write!(f, "PNG를 쓰지 못했습니다: {error}"),
        }
    }
}

impl std::error::Error for RasterError {}

impl From<RasterError> for String {
    fn from(error: RasterError) -> Self {
        error.to_string()
    }
}

fn decode(pdf: Vec<u8>, dpi: u32) -> Result<Pdf, RasterError> {
    if !(1..=MAX_DPI).contains(&dpi) {
        return Err(RasterError::Dpi(dpi));
    }
    Pdf::new(pdf).map_err(|error| RasterError::Decode(format!("{error:?}")))
}

#[derive(Debug, PartialEq, Eq)]
struct PixelSize {
    width: u16,
    height: u16,
}

impl PixelSize {
    fn checked((width, height): (f32, f32), scale: f32) -> Option<Self> {
        Self::checked_with_limit((width, height), scale, MAX_PIXELS)
    }

    fn checked_with_limit(
        (width, height): (f32, f32),
        scale: f32,
        max_pixels: u32,
    ) -> Option<Self> {
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        let side = |points: f32| {
            let pixels = points * scale;
            (1.0..f32::from(MAX_SIDE) + 1.0)
                .contains(&pixels)
                .then_some(pixels as u16)
        };
        let size = Self {
            width: side(width)?,
            height: side(height)?,
        };
        (u32::from(size.width) * u32::from(size.height) <= max_pixels).then_some(size)
    }

    fn area(&self) -> u32 {
        u32::from(self.width) * u32::from(self.height)
    }

    fn of(page: &Page<'_>, number: usize, dpi: u32) -> Result<Self, RasterError> {
        Self::checked(page.render_dimensions(), dpi as f32 / POINTS_PER_INCH)
            .ok_or(RasterError::Size { page: number, dpi })
    }
}

fn draw<'a>(page: &'a Page<'a>, cache: &RenderCache<'a>, dpi: u32) -> Pixmap {
    let scale = dpi as f32 / POINTS_PER_INCH;
    hayro::render(
        page,
        cache,
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        },
    )
}

pub struct Crop {
    pub page: usize,
    pub rect: [f32; 4],
}

pub fn crops(
    pdf: Vec<u8>,
    dpi: u32,
    requests: &[Crop],
) -> Result<Vec<Result<PageImage, RasterError>>, RasterError> {
    let pdf = decode(pdf, dpi)?;
    let scale = dpi as f32 / POINTS_PER_INCH;
    let pages = pdf.pages();
    let mut by_page: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut results = Vec::with_capacity(requests.len());
    for (index, request) in requests.iter().enumerate() {
        by_page.entry(request.page).or_default().push(index);
        results.push(Err(RasterError::PageMissing(
            request.page.saturating_add(1),
        )));
    }
    let by_page: Vec<(usize, Vec<usize>)> = by_page
        .into_iter()
        .filter(|(page_index, _)| *page_index < pages.len())
        .collect();
    let largest = by_page
        .iter()
        .filter_map(|(index, _)| PixelSize::of(&pages[*index], index + 1, dpi).ok())
        .map(|size| size.area())
        .max()
        .unwrap_or(0);
    ordered::run::<_, _, RasterError>(
        by_page.len(),
        ordered::workers(by_page.len(), largest),
        RenderCache::new,
        |cache, job| {
            let (page_index, indices) = &by_page[job];
            let page = &pages[*page_index];
            let pixmap = PixelSize::of(page, page_index + 1, dpi).map(|_| draw(page, cache, dpi));
            indices
                .iter()
                .map(|&index| {
                    let cropped = match &pixmap {
                        Ok(image) => crop(image, &requests[index], scale),
                        Err(error) => Err(error.clone()),
                    };
                    (index, cropped)
                })
                .collect::<Vec<_>>()
        },
        |_, cropped| {
            for (index, result) in cropped {
                results[index] = result;
            }
            Ok(())
        },
    )?;
    Ok(results)
}

fn crop(image: &Pixmap, request: &Crop, scale: f32) -> Result<PageImage, RasterError> {
    let [x, y, w, h] = request.rect;
    let invalid = |reason: &str| {
        RasterError::Encode(format!(
            "{}쪽 자르기 영역 {:?}: {reason}",
            request.page + 1,
            request.rect
        ))
    };
    if !request.rect.iter().all(|v| v.is_finite()) || w <= 0.0 || h <= 0.0 {
        return Err(invalid(
            "좌표와 크기는 유한해야 하며 너비와 높이는 양수여야 합니다",
        ));
    }
    if x * scale >= f32::from(image.width())
        || y * scale >= f32::from(image.height())
        || x + w <= 0.0
        || y + h <= 0.0
    {
        return Err(invalid("페이지와 겹치지 않습니다"));
    }
    let (width, height) = (u32::from(image.width()), u32::from(image.height()));
    let rgba = image.data_as_u8_slice();
    let pixel = |value: f32| (value * scale).round().max(0.0) as u32;
    let (x0, y0) = (pixel(x).min(width - 1), pixel(y).min(height - 1));
    let x1 = pixel(x + w).clamp(x0 + 1, width);
    let y1 = pixel(y + h).clamp(y0 + 1, height);
    let (cw, ch) = (x1 - x0, y1 - y0);
    let mut cropped = Vec::with_capacity((cw * ch * 3) as usize);
    for row in y0..y1 {
        let start = ((row * width + x0) * 4) as usize;
        push_rgb(&mut cropped, &rgba[start..start + (cw * 4) as usize]);
    }
    Ok(PageImage {
        width: cw,
        height: ch,
        png: encode(&cropped, cw, ch)?,
    })
}

fn render<'a>(
    page: &'a Page<'a>,
    cache: &RenderCache<'a>,
    number: usize,
    dpi: u32,
) -> Result<PageImage, RasterError> {
    let size = PixelSize::of(page, number, dpi)?;
    let (width, height) = (u32::from(size.width), u32::from(size.height));
    let png = encode_rgba(draw(page, cache, dpi).data_as_u8_slice(), width, height)?;
    Ok(PageImage { width, height, png })
}

pub fn first_page(pdf: Vec<u8>, dpi: u32) -> Result<PageImage, RasterError> {
    let pdf = decode(pdf, dpi)?;
    let page = pdf.pages().first().ok_or(RasterError::PageMissing(1))?;
    render(page, &RenderCache::new(), 1, dpi)
}

pub fn render_pages<E: From<RasterError>>(
    pdf: Vec<u8>,
    numbers: &[usize],
    dpi: u32,
    mut each: impl FnMut(usize, PageImage) -> Result<(), E>,
) -> Result<(), E> {
    let pdf = decode(pdf, dpi)?;
    let pages = pdf.pages();
    let largest = pages
        .iter()
        .take(numbers.len())
        .filter_map(|page| PixelSize::of(page, 1, dpi).ok())
        .map(|size| size.area())
        .max()
        .unwrap_or(0);
    ordered::run(
        numbers.len(),
        ordered::workers(numbers.len(), largest),
        RenderCache::new,
        |cache, index| {
            let number = numbers[index];
            let page = pages.get(index).ok_or(RasterError::PageMissing(number))?;
            render(page, cache, number, dpi)
        },
        |index, image| each(numbers[index], image?),
    )
}

fn push_rgb(rgb: &mut Vec<u8>, rgba: &[u8]) {
    for pixel in rgba.as_chunks::<4>().0 {
        rgb.extend_from_slice(&pixel[..3]);
    }
}

fn encode_rgba(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, RasterError> {
    let mut rgb = Vec::with_capacity(rgba.len() / 4 * 3);
    push_rgb(&mut rgb, rgba);
    encode(&rgb, width, height)
}

fn encode(rgb: &[u8], width: u32, height: u32) -> Result<Vec<u8>, RasterError> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    encoder.set_filter(png::Filter::Sub);
    let mut writer = encoder
        .write_header()
        .map_err(|error| RasterError::Encode(error.to_string()))?;
    writer
        .write_image_data(rgb)
        .map_err(|error| RasterError::Encode(error.to_string()))?;
    writer
        .finish()
        .map_err(|error| RasterError::Encode(error.to_string()))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one_page(width: u32, height: u32) -> Vec<u8> {
        document(&[(width, height)])
    }

    fn document(sizes: &[(u32, u32)]) -> Vec<u8> {
        let kids: Vec<String> = (0..sizes.len())
            .map(|index| format!("{} 0 R", index + 3))
            .collect();
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            format!(
                "<< /Type /Pages /Kids [{}] /Count {} >>",
                kids.join(" "),
                sizes.len()
            ),
        ];
        objects.extend(sizes.iter().map(|(width, height)| {
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] >>")
        }));
        let mut pdf = "%PDF-1.7\n".to_string();
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", index + 1));
        }
        let xref = pdf.len();
        let entries = objects.len() + 1;
        pdf.push_str(&format!("xref\n0 {entries}\n0000000000 65535 f \n"));
        for offset in offsets {
            pdf.push_str(&format!("{offset:010} 00000 n \n"));
        }
        pdf.push_str(&format!(
            "trailer\n<< /Size {entries} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
        ));
        pdf.into_bytes()
    }

    #[test]
    fn crops_preserve_request_order_across_pages() {
        let pdf = document(&[(20, 20), (30, 30)]);
        let requests = [(1, 15.0), (0, 15.0), (1, -2.0)].map(|(page, x)| Crop {
            page,
            rect: [x, 0.0, 10.0, 4.0],
        });
        let widths: Vec<_> = crops(pdf, 144, &requests)
            .unwrap()
            .into_iter()
            .map(|result| result.unwrap().width)
            .collect();
        assert_eq!(widths, [20, 10, 16]);
    }

    #[test]
    fn crops_reject_invalid_or_disjoint_rectangles() {
        let requests = [
            [200.0, 200.0, 10.0, 10.0],
            [20.0, 0.0, 1.0, 1.0],
            [0.0, -1.0, 1.0, 1.0],
            [0.0, 0.0, -1.0, 1.0],
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 0.0, 1.0, 0.0],
            [f32::NAN, 0.0, 1.0, 1.0],
            [0.0, f32::NEG_INFINITY, 1.0, 1.0],
            [0.0, 0.0, f32::INFINITY, 1.0],
            [0.0, 0.0, 1.0, f32::NAN],
        ]
        .map(|rect| Crop { page: 0, rect });
        let results = crops(one_page(20, 20), 72, &requests).unwrap();
        assert_eq!(results.len(), requests.len());
        for (request, result) in requests.iter().zip(results) {
            assert!(result.is_err(), "{:?}", request.rect);
        }
    }

    #[test]
    fn a_page_that_cannot_be_drawn_fails_only_its_own_crops() {
        let request = |page| Crop {
            page,
            rect: [0.0, 0.0, 10.0, 10.0],
        };
        let pdf = document(&[(20, 20), (100_000, 100), (30, 30)]);
        let results = crops(pdf, 72, &[0, 1, 3, 2].map(request)).unwrap();
        let sizes: Vec<_> = results
            .iter()
            .map(|result| result.as_ref().map(|image| (image.width, image.height)))
            .collect();
        assert_eq!(sizes[0], Ok((10, 10)));
        assert!(
            sizes[1]
                .unwrap_err()
                .to_string()
                .contains("크기가 아닙니다")
        );
        assert!(sizes[2].unwrap_err().to_string().contains("4쪽이 없습니다"));
        assert_eq!(sizes[3], Ok((10, 10)));
    }

    #[test]
    fn a_side_past_the_renderer_limit_is_refused_even_within_the_area_limit() {
        for (width, height) in [(100_000, 100), (100, 100_000), (65_409, 100), (100, 65_409)] {
            let whole = render_pages::<String>(one_page(width, height), &[1], 72, |_, _| Ok(()));
            assert!(whole.unwrap_err().contains("크기가 아닙니다"));
            let request = Crop {
                page: 0,
                rect: [0.0, 0.0, 10.0, 10.0],
            };
            let cropped = crops(one_page(width, height), 72, &[request]);
            let refused = cropped.unwrap().remove(0);
            assert!(matches!(
                refused,
                Err(RasterError::Size { page: 1, dpi: 72 })
            ));
        }
        for (width, height) in [(65_408, 8), (8, 65_408)] {
            let mut drawn = None;
            render_pages::<String>(one_page(width, height), &[1], 72, |_, image| {
                drawn = Some((image.width, image.height));
                Ok(())
            })
            .unwrap();
            assert_eq!(drawn, Some((width, height)));
        }
    }

    #[test]
    fn missing_page_reports_the_requested_number() {
        let mut drawn = Vec::new();
        let result = render_pages::<RasterError>(one_page(10, 10), &[3, 9], 72, |number, _| {
            drawn.push(number);
            Ok(())
        });
        assert_eq!(drawn, [3]);
        assert_eq!(result, Err(RasterError::PageMissing(9)));
    }

    #[test]
    fn first_page_validates_dpi_and_dimensions_before_rendering() {
        assert!(matches!(
            first_page(Vec::new(), 0),
            Err(RasterError::Dpi(0))
        ));
        assert!(matches!(
            first_page(one_page(65_409, 1), 72),
            Err(RasterError::Size { page: 1, dpi: 72 })
        ));
    }

    fn one_page_pdf(width: u32, height: u32) -> Vec<u8> {
        format!(
            "%PDF-1.7\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n\
             2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
             3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 {width} {height}]>>endobj\n\
             trailer<</Root 1 0 R>>\n%%EOF"
        )
        .into_bytes()
    }

    #[test]
    fn a_side_past_the_raster_limit_is_refused_instead_of_truncated() {
        for (width, height) in [(2, 65_408), (65_408, 2)] {
            let mut drawn = Vec::new();
            render_pages::<String>(one_page_pdf(width, height), &[7], 72, |number, image| {
                drawn.push((number, image.width, image.height));
                Ok(())
            })
            .unwrap();
            assert_eq!(drawn, [(7, width, height)]);
        }
        for (width, height) in [(40, 70_000), (2, 65_409)] {
            let error = render_pages::<String>(one_page_pdf(width, height), &[7], 72, |_, _| {
                panic!("a page was drawn")
            })
            .unwrap_err();
            assert!(error.starts_with("7쪽은 72 DPI"), "{error}");
        }
    }

    #[test]
    fn pixel_size_bounds_each_side_and_the_area() {
        let size = |width, height| PixelSize::checked((width, height), 1.0);
        assert_eq!(
            size(65_408.9, 1.0),
            Some(PixelSize {
                width: 65_408,
                height: 1
            })
        );
        assert!(size(10_000.0, 10_000.0).is_some());
        for (width, height) in [
            (65_409.0, 1.0),
            (40.0, 70_000.0),
            (0.5, 100.0),
            (10_001.0, 10_000.0),
            (f32::NAN, 1.0),
            (f32::INFINITY, 1.0),
        ] {
            assert_eq!(size(width, height), None, "{width}x{height}");
        }
    }
}

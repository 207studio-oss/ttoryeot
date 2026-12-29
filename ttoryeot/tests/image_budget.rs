use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;

use ttoryeot::fonts::FontBook;
use ttoryeot::pdf;
use ttoryeot::scene::{ImageData, Item, Page, Rect};

thread_local! {
    static LARGEST: Cell<usize> = const { Cell::new(0) };
}

fn record(size: usize) {
    LARGEST.set(LARGEST.get().max(size));
}

struct Recorder;

unsafe impl GlobalAlloc for Recorder {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static RECORDER: Recorder = Recorder;

fn rle_bmp(width: i32, height: i32) -> Vec<u8> {
    let palette = [0u8, 0, 0, 0, 0, 0, 255, 0];
    let data = [0u8, 1];
    let offset = 14 + 40 + palette.len() as u32;
    let mut out = b"BM".to_vec();
    for value in [offset + data.len() as u32, 0, offset, 40] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes());
    for value in [1u32, data.len() as u32, 0, 0, 2, 0] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&palette);
    out.extend_from_slice(&data);
    out
}

fn write(bitmaps: Vec<Vec<u8>>) -> Result<Vec<u8>, String> {
    write_images(
        bitmaps
            .into_iter()
            .map(|bytes| ImageData::Bmp(Arc::new(bytes))),
    )
}

fn write_images(images: impl IntoIterator<Item = ImageData>) -> Result<Vec<u8>, String> {
    let mut items = vec![Item::Clip(Rect::new(0.0, 0.0, 50.0, 50.0))];
    items.extend(images.into_iter().map(|data| Item::Image {
        data: Arc::new(data),
        rect: Rect::new(0.0, 0.0, 10.0, 10.0),
    }));
    items.push(Item::Pop);
    let page = Page {
        width: 100.0,
        height: 100.0,
        scale: 0.5,
        items,
    };
    pdf::write(vec![page], &mut FontBook::scan(&[]))
}

fn png(width: u32, height: u32, depth: u8, color: u8) -> ImageData {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = b"IHDR".to_vec();
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[depth, color, 0, 0, 0]);
    for chunk in [header.as_slice(), b"IDAT", b"IEND"] {
        bytes.extend_from_slice(&(chunk.len() as u32 - 4).to_be_bytes());
        bytes.extend_from_slice(chunk);
        let mut crc = flate2::Crc::new();
        crc.update(chunk);
        bytes.extend_from_slice(&crc.sum().to_be_bytes());
    }
    ImageData::Png(Arc::new(bytes))
}

fn gif(screen: u16, frame: u16) -> ImageData {
    let mut bytes = b"GIF89a".to_vec();
    bytes.extend_from_slice(&[screen.to_le_bytes(), screen.to_le_bytes()].concat());
    bytes.extend_from_slice(&[0x80, 0, 0, 0, 0, 0, 255, 255, 255]);
    bytes.extend_from_slice(&[0x21, 0xF9, 4, 0, 0, 0, 0, 0, 0x2C, 0, 0, 0, 0]);
    bytes.extend_from_slice(&[frame.to_le_bytes(), frame.to_le_bytes()].concat());
    bytes.extend_from_slice(&[0, 2, 2, 0x44, 0x01, 0, 0x3B]);
    ImageData::Gif(Arc::new(bytes))
}

fn webp(side: u32) -> ImageData {
    let mut bytes = b"RIFF\x16\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0".to_vec();
    let less_one = (side - 1).to_le_bytes();
    bytes.extend_from_slice(&less_one[..3]);
    bytes.extend_from_slice(&less_one[..3]);
    ImageData::Webp(Arc::new(bytes))
}

fn jpeg(width: u16, height: u16) -> ImageData {
    let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xC0, 0, 11, 8];
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&[
        1, 1, 0x11, 0, 0xFF, 0xDA, 0, 8, 1, 1, 0, 0, 63, 0, 0, 0xFF, 0xD9,
    ]);
    ImageData::Jpeg(Arc::new(bytes))
}

#[test]
fn a_huge_png_is_refused_before_its_samples_are_allocated() {
    for (depth, color) in [(8, 0), (8, 2), (8, 6), (16, 6)] {
        let image = png(40_000, 40_000, depth, color);
        LARGEST.set(0);
        let error = write_images([image]).unwrap_err();
        assert!(error.contains("512 MiB"), "{error}");
        let largest = LARGEST.get();
        assert!(largest < 64 << 20, "{depth} {color}: {largest}");
    }
}

#[test]
fn formats_whose_samples_are_kept_share_one_budget() {
    for images in [
        vec![gif(20_000, 1)],
        vec![gif(1, 20_000)],
        vec![webp(20_000)],
        vec![png(6_000, 6_000, 16, 6), png(6_000, 6_001, 16, 6)],
        vec![gif(8_000, 1), webp(8_000), png(8_000, 8_000, 16, 0)],
    ] {
        let error = write_images(images).unwrap_err();
        assert!(error.contains("512 MiB"), "{error}");
    }
}

#[test]
fn many_large_jpegs_are_passed_through_without_a_budget() {
    let photos: Vec<_> = (0..64).map(|index| jpeg(8_000 + index, 8_000)).collect();
    let pdf = write_images(photos).unwrap();
    assert_eq!(
        pdf.windows(10).filter(|part| part == b"/DCTDecode").count(),
        64
    );
}

#[test]
fn small_rle_bitmaps_are_drawn() {
    assert!(write(vec![rle_bmp(4, 4), rle_bmp(2, 2)]).is_ok());
}

#[test]
fn small_rle_bitmaps_with_huge_dimensions_fail_before_decoding() {
    let error = write(vec![rle_bmp(65_535, 65_535); 4]).unwrap_err();
    assert!(error.contains("512 MiB"), "{error}");
}

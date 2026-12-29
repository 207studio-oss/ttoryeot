use std::alloc::{GlobalAlloc, Layout};

use ttoryeot_alloc::Allocator;

const SMALL: usize = 1024;
const DIRECT_FROM: usize = 256 * 1024;
const LARGE: usize = 1024 * 1024;

fn fill(ptr: *mut u8, size: usize) {
    for offset in 0..size {
        unsafe { ptr.add(offset).write(offset as u8) };
    }
}

fn assert_filled(ptr: *mut u8, size: usize) {
    for offset in 0..size {
        assert_eq!(unsafe { ptr.add(offset).read() }, offset as u8, "{offset}");
    }
}

fn filled(size: usize) -> (*mut u8, Layout) {
    let layout = Layout::from_size_align(size, 16).unwrap();
    let ptr = unsafe { Allocator.alloc(layout) };
    assert!(!ptr.is_null());
    fill(ptr, size);
    (ptr, layout)
}

fn resize(ptr: *mut u8, layout: Layout, size: usize) -> (*mut u8, Layout) {
    let resized = unsafe { Allocator.realloc(ptr, layout, size) };
    assert!(!resized.is_null());
    assert_filled(resized, layout.size().min(size));
    fill(resized, size);
    (
        resized,
        Layout::from_size_align(size, layout.align()).unwrap(),
    )
}

#[test]
fn resizing_a_large_block_keeps_its_bytes() {
    let (mut ptr, mut layout) = filled(LARGE);
    for size in [LARGE - 1, LARGE, LARGE / 2] {
        let (resized, resized_layout) = resize(ptr, layout, size);
        if cfg!(target_os = "macos") {
            assert_eq!(resized, ptr, "{size}");
        }
        (ptr, layout) = (resized, resized_layout);
    }
    for size in [2 * LARGE, 4 * LARGE] {
        (ptr, layout) = resize(ptr, layout, size);
    }
    unsafe { Allocator.dealloc(ptr, layout) };
}

#[test]
fn realloc_round_trips_around_the_direct_mapping_threshold() {
    let edges = [DIRECT_FROM - 1, DIRECT_FROM, DIRECT_FROM + 1];
    for from in edges {
        for to in edges.into_iter().chain([SMALL, LARGE]) {
            let (ptr, layout) = filled(from);
            let (ptr, layout) = resize(ptr, layout, to);
            let (ptr, layout) = resize(ptr, layout, from);
            unsafe { Allocator.dealloc(ptr, layout) };
        }
    }
}

#[test]
fn realloc_to_an_unmappable_size_fails_and_keeps_the_block() {
    let (ptr, layout) = filled(LARGE);
    let unmappable = isize::MAX as usize - (layout.align() - 1);
    assert!(unsafe { Allocator.realloc(ptr, layout, unmappable) }.is_null());
    assert_filled(ptr, LARGE);
    unsafe { Allocator.dealloc(ptr, layout) };
}

#[test]
fn zeroed_blocks_are_zero_after_a_dirty_block_of_the_same_size_is_freed() {
    for size in [SMALL, LARGE] {
        let layout = Layout::from_size_align(size, 16).unwrap();
        let dirty = unsafe { Allocator.alloc(layout) };
        unsafe { dirty.write_bytes(0xAB, size) };
        unsafe { Allocator.dealloc(dirty, layout) };
        let zeroed = unsafe { Allocator.alloc_zeroed(layout) };
        assert!((0..size).all(|offset| unsafe { zeroed.add(offset).read() } == 0));
        unsafe { Allocator.dealloc(zeroed, layout) };
    }
}

#[test]
fn large_blocks_honor_every_alignment() {
    for align in [16, 4096, 16 * 1024, 64 * 1024] {
        let layout = Layout::from_size_align(LARGE, align).unwrap();
        let ptr = unsafe { Allocator.alloc(layout) };
        assert!(!ptr.is_null());
        assert_eq!(ptr as usize % align, 0, "{align}");
        fill(ptr, LARGE);
        assert_filled(ptr, LARGE);
        unsafe { Allocator.dealloc(ptr, layout) };
    }
}

//! ```no_run
//! #[global_allocator]
//! static ALLOCATOR: ttoryeot_alloc::Allocator = ttoryeot_alloc::Allocator;
//! # fn main() {}
//! ```
#![deny(clippy::undocumented_unsafe_blocks)]

#[cfg(not(target_os = "macos"))]
pub use std::alloc::System as Allocator;

#[cfg(target_os = "macos")]
pub use macos::Allocator;

#[cfg(target_os = "macos")]
mod macos {
    use std::alloc::{GlobalAlloc, Layout, System};

    const DIRECT_FROM: usize = 256 * 1024;
    const MAPPED_ALIGN: usize = 4096;

    pub struct Allocator;

    fn direct(layout: Layout) -> bool {
        layout.size() >= DIRECT_FROM && layout.align() <= MAPPED_ALIGN
    }

    fn map_near(hint: *mut u8, size: usize) -> *mut u8 {
        // SAFETY: MAP_FIXED 없는 익명 매핑이라 `hint`가 어떤 값이든 기존 매핑을 덮지 않는다.
        let mapped = unsafe {
            libc::mmap(
                hint.cast(),
                size,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANON,
                -1,
                0,
            )
        };
        if mapped == libc::MAP_FAILED {
            std::ptr::null_mut()
        } else {
            mapped.cast()
        }
    }

    fn map(size: usize) -> *mut u8 {
        map_near(std::ptr::null_mut(), size)
    }

    unsafe fn resize_in_place(ptr: *mut u8, old_size: usize, new_size: usize) -> bool {
        // SAFETY: sysconf에는 넘기는 메모리가 없다.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
        let old_end = old_size.next_multiple_of(page);
        let new_end = new_size.next_multiple_of(page);
        if new_end <= old_end {
            if new_end < old_end {
                // SAFETY: 호출자가 `ptr`이 `old_size` 길이의 직접 매핑임을 보장하므로 `new_end`는
                // 매핑 안쪽이고, 그 뒤 쪽들은 이 블록만 쓰며 새 layout에서 빠진다.
                unsafe { libc::munmap(ptr.add(new_end).cast(), old_end - new_end) };
            }
            return true;
        }
        // SAFETY: 호출자가 `ptr`이 `old_size` 길이의 직접 매핑임을 보장하므로 `old_end`는
        // 매핑의 바로 끝이다.
        let at_old = unsafe { ptr.add(old_end) };
        let extra = new_end - old_end;
        let mapped = map_near(at_old, extra);
        if mapped == at_old {
            return true;
        }
        if !mapped.is_null() {
            // SAFETY: 방금 받은 다른 주소의 매핑이라 아무도 쓰지 않는다.
            unsafe { libc::munmap(mapped.cast(), extra) };
        }
        false
    }

    // SAFETY: 큰 블록은 쪽 단위로 정렬된 새 매핑이고, `direct`는 Layout만 보므로 할당과 해제가
    // 언제나 같은 길로 간다. 나머지는 `System`에 그대로 맡긴다.
    unsafe impl GlobalAlloc for Allocator {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            if direct(layout) {
                map(layout.size())
            } else {
                // SAFETY: 호출자가 지킨 `alloc`의 계약을 그대로 넘긴다.
                unsafe { System.alloc(layout) }
            }
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            if direct(layout) {
                map(layout.size())
            } else {
                // SAFETY: 호출자가 지킨 `alloc_zeroed`의 계약을 그대로 넘긴다.
                unsafe { System.alloc_zeroed(layout) }
            }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            if direct(layout) {
                // SAFETY: `direct`인 layout의 `ptr`은 이 할당자가 매핑한 것이고, 호출자는 이를 더
                // 쓰지 않는다.
                unsafe { libc::munmap(ptr.cast(), layout.size()) };
            } else {
                // SAFETY: `direct`가 아닌 layout의 `ptr`은 `System`이 같은 layout으로 내준 것이다.
                unsafe { System.dealloc(ptr, layout) }
            }
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            // SAFETY: 호출자가 new_size와 정렬이 유효한 Layout을 이룬다고 보장한다.
            let new_layout = unsafe { Layout::from_size_align_unchecked(new_size, layout.align()) };
            if !direct(layout) && !direct(new_layout) {
                // SAFETY: `ptr`은 `System`이 `layout`으로 내준 것이고 `new_size`는 호출자가 보장한다.
                return unsafe { System.realloc(ptr, layout, new_size) };
            }
            if direct(layout)
                && direct(new_layout)
                // SAFETY: `direct(layout)`이므로 `ptr`은 `layout.size()` 길이의 직접 매핑이다.
                && unsafe { resize_in_place(ptr, layout.size(), new_size) }
            {
                return ptr;
            }
            // SAFETY: 호출자가 `new_size`가 0이 아니라고 보장한다.
            let moved = unsafe { self.alloc(new_layout) };
            if !moved.is_null() {
                // SAFETY: 두 블록은 따로 할당되어 겹치지 않고 복사 길이가 양쪽 크기 이하이며,
                // 복사한 뒤에는 `ptr`을 다시 쓰지 않는다.
                unsafe {
                    std::ptr::copy_nonoverlapping(ptr, moved, layout.size().min(new_size));
                    self.dealloc(ptr, layout);
                }
            }
            moved
        }
    }
}

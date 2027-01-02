//! Darwin rejects RLIMIT_AS. Bound live Rust allocations in the isolated
//! child instead, including allocations on all Rayon workers.
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

#[global_allocator]
static ALLOCATOR: BoundedHeap = BoundedHeap;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static LIMIT: AtomicUsize = AtomicUsize::new(usize::MAX);

pub fn set(bytes: usize) {
    LIMIT.store(bytes, Relaxed);
    assert!(LIVE.load(Relaxed) < bytes);
    // Prove that the limit actually rejects a fallible request in this child.
    assert!(Vec::<u8>::new().try_reserve_exact(bytes + 1).is_err());
}

struct BoundedHeap;

fn reserve(size: usize) -> bool {
    LIVE.fetch_update(Relaxed, Relaxed, |used| {
        used.checked_add(size).filter(|&n| n <= LIMIT.load(Relaxed))
    })
    .is_ok()
}

// SAFETY: System owns every allocation. Accounting uses no heap operations,
// and refusing a request returns null just like an exhausted system allocator.
unsafe impl GlobalAlloc for BoundedHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let size = layout.size();
        if !reserve(size) {
            return std::ptr::null_mut();
        }
        // SAFETY: The caller supplied a valid, nonempty layout.
        let ptr = unsafe { System.alloc(layout) };
        if ptr.is_null() {
            LIVE.fetch_sub(size, Relaxed);
        }
        ptr
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // Charge only the growth, so resizing a buffer in place doesn't
        // require enough budget for both the old and new allocations.
        let growth = new_size.saturating_sub(layout.size());
        if growth != 0 && !reserve(growth) {
            return std::ptr::null_mut();
        }
        // SAFETY: The caller supplied a live System allocation, its original
        // layout and a valid nonzero new size. Failure leaves ptr intact.
        let result = unsafe { System.realloc(ptr, layout, new_size) };
        if result.is_null() {
            LIVE.fetch_sub(growth, Relaxed);
        } else if new_size < layout.size() {
            LIVE.fetch_sub(layout.size() - new_size, Relaxed);
        }
        result
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: This pointer came from System with the same layout.
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Relaxed);
    }
}

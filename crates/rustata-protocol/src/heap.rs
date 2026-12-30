//! Settings for the allocator of Linux (glibc), which serves all memory of Rustata.
//!
//! Left alone, it hands the freed columns of a statement back to the kernel, and the next statement
//! fetches them again with one page fault per 4 KB. It also gives every thread a heap of its own, and
//! what one thread has freed is not used by the others.

/// Makes the statements of a do-file share freed memory. Call it first in `main`. It changes nothing
/// if the user has settings for `malloc`.
///
/// Larger columns keep a mapping of their own: it can grow without a copy, which keeps the peak of
/// `append` low. False if glibc has refused a value.
pub fn configure() -> bool {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    if !glibc::set_by_user(|name| std::env::var_os(name)) {
        rustata_kernel::keep_large_blocks();
        return glibc::share_freed_memory();
    }
    true
}

/// Gives free memory back to the kernel, for a session that waits for its user.
pub(crate) fn release_freed_memory() {
    rustata_kernel::release_large_blocks();
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    if !glibc::set_by_user(|name| std::env::var_os(name)) {
        glibc::malloc_trim(0);
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod glibc {
    use std::ffi::{OsString, c_int};

    // From <malloc.h>.
    const M_TRIM_THRESHOLD: c_int = -1;
    const M_MMAP_THRESHOLD: c_int = -3;
    const M_ARENA_MAX: c_int = -8;

    unsafe extern "C" {
        safe fn mallopt(parameter: c_int, value: c_int) -> c_int;
        pub(super) safe fn malloc_trim(pad: usize) -> c_int;
        #[cfg(test)]
        pub(super) fn malloc_usable_size(block: *const u8) -> usize;
    }

    pub(super) fn share_freed_memory() -> bool {
        // The limit for mappings first: 32-bit systems refuse it and then stay as they are.
        mallopt(M_MMAP_THRESHOLD, 16 << 20) == 1
            && mallopt(M_TRIM_THRESHOLD, 128 << 20) == 1
            && mallopt(M_ARENA_MAX, 1) == 1
    }

    pub(super) fn set_by_user(variable: impl Fn(&str) -> Option<OsString>) -> bool {
        let settings = [
            "MALLOC_ARENA_MAX",
            "MALLOC_MMAP_THRESHOLD_",
            "MALLOC_TOP_PAD_",
            "MALLOC_TRIM_THRESHOLD_",
        ];
        settings.iter().any(|name| variable(name).is_some())
            || variable("GLIBC_TUNABLES")
                .is_some_and(|tunables| tunables.to_string_lossy().contains("glibc.malloc."))
    }
}

#[cfg(all(test, target_os = "linux", target_env = "gnu"))]
mod tests {
    use super::*;

    #[test]
    fn a_column_of_a_million_rows_comes_from_the_heap() {
        assert!(glibc::share_freed_memory());
        let column = Vec::<f64>::with_capacity(1_000_000);
        // SAFETY: `malloc` has allocated the block, and `column` still owns it.
        let usable = unsafe { glibc::malloc_usable_size(column.as_ptr().cast()) };
        // A block with a mapping of its own fills whole pages.
        assert!(usable - 8_000_000 < 64, "{usable}");
    }

    #[test]
    fn settings_of_the_user_are_noticed() {
        let with = |set: &'static str, value: &'static str| {
            glibc::set_by_user(move |name| (name == set).then(|| value.into()))
        };
        assert!(with("MALLOC_ARENA_MAX", "2"));
        assert!(with("MALLOC_TRIM_THRESHOLD_", "1000000"));
        assert!(with(
            "GLIBC_TUNABLES",
            "glibc.rtld.nns=2:glibc.malloc.perturb=1"
        ));
        assert!(!with("GLIBC_TUNABLES", "glibc.rtld.nns=2"));
        assert!(!with("PATH", "glibc.malloc."));
    }
}

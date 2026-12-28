//! OS extended file metadata (xattr) preservation between input and output files.
//!
//! cfg discipline: macOS-only helpers (like the `macos_xattr` module below)
//! must carry `#[cfg(target_os = "macos")]`. Ubuntu/Windows CI runs
//! `clippy -D warnings`, so an un-cfg'd macOS-only helper fails there as dead
//! code — that failure is the enforcement mechanism for this rule, not a
//! nuisance. Conversely, the non-macOS branch of [`preserve_file_metadata`]
//! is a no-op and is covered by a `#[cfg(not(target_os = "macos"))]` test in
//! this file; macOS cannot execute it, so ubuntu/windows CI is its only
//! runner.

use std::path::Path;

/// Preserve OS-level file metadata from `input` onto `output` (best-effort; never fails splitting).
///
/// On macOS, copies Spotlight/Finder extended attributes such as
/// `com.apple.metadata:kMDItemWhereFroms` ("入手先" / "Where from"),
/// Finder tags (`_kMDItemUserTags`), and Finder comments (`kMDItemFinderComment`).
pub(crate) fn preserve_file_metadata(input: &Path, output: &Path) {
    #[cfg(target_os = "macos")]
    {
        const PRESERVED_XATTRS: &[&str] = &[
            "com.apple.metadata:kMDItemWhereFroms",
            "com.apple.metadata:_kMDItemUserTags",
            "com.apple.metadata:kMDItemFinderComment",
        ];
        for name in PRESERVED_XATTRS {
            if let Some(value) = macos_xattr::get(input, name) {
                let _ = macos_xattr::set(output, name, &value);
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (input, output);
    }
}

#[cfg(target_os = "macos")]
mod macos_xattr {
    use std::ffi::{CString, c_char, c_void};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    // SAFETY: Standard Darwin `<sys/xattr.h>` C ABI declarations linked via libSystem.
    unsafe extern "C" {
        fn getxattr(
            path: *const c_char,
            name: *const c_char,
            value: *mut c_void,
            size: usize,
            position: u32,
            options: i32,
        ) -> isize;

        fn setxattr(
            path: *const c_char,
            name: *const c_char,
            value: *const c_void,
            size: usize,
            position: u32,
            options: i32,
        ) -> i32;
    }

    pub fn get(path: &Path, name: &str) -> Option<Vec<u8>> {
        let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
        let c_name = CString::new(name).ok()?;

        // SAFETY: `c_path` and `c_name` are valid NUL-terminated strings; passing a NULL buffer
        // with `size == 0` is documented by Darwin `getxattr(2)` to query required byte length.
        let len = unsafe {
            getxattr(
                c_path.as_ptr(),
                c_name.as_ptr(),
                std::ptr::null_mut(),
                0,
                0,
                0,
            )
        };
        if len <= 0 {
            return None;
        }
        let mut buf = vec![0u8; len as usize];

        // SAFETY: `c_path` and `c_name` remain alive and valid NUL-terminated strings, and `buf`
        // points to `buf.len()` writable bytes exclusively owned by this function.
        let read_len = unsafe {
            getxattr(
                c_path.as_ptr(),
                c_name.as_ptr(),
                buf.as_mut_ptr().cast::<c_void>(),
                buf.len(),
                0,
                0,
            )
        };
        if read_len < 0 {
            return None;
        }
        // Clamp to `buf.len()` in case an external writer shrank/grew the attribute concurrently.
        buf.truncate((read_len as usize).min(buf.len()));
        Some(buf)
    }

    pub fn set(path: &Path, name: &str, value: &[u8]) -> bool {
        let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        let Ok(c_name) = CString::new(name) else {
            return false;
        };

        // SAFETY: `c_path` and `c_name` are valid NUL-terminated strings, and `value` points to
        // `value.len()` readable bytes valid for the duration of the synchronous syscall.
        let rc = unsafe {
            setxattr(
                c_path.as_ptr(),
                c_name.as_ptr(),
                value.as_ptr().cast::<c_void>(),
                value.len(),
                0,
                0,
            )
        };
        rc == 0
    }
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "macos")]
    use super::{macos_xattr, preserve_file_metadata};

    #[cfg(not(target_os = "macos"))]
    use super::preserve_file_metadata;

    #[cfg(target_os = "macos")]
    #[test]
    fn preserves_where_froms_xattr_on_macos() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let src = dir.path().join("src.pdf");
        let dst = dir.path().join("dst.pdf");
        std::fs::write(&src, b"dummy").expect("write src");
        std::fs::write(&dst, b"dummy").expect("write dst");

        let attr = "com.apple.metadata:kMDItemWhereFroms";
        let payload = b"bplist00_example_https://example.edu/kokugo.pdf";
        assert!(macos_xattr::set(&src, attr, payload));

        preserve_file_metadata(&src, &dst);

        let copied = macos_xattr::get(&dst, attr).expect("xattr should be preserved on output");
        assert_eq!(copied, payload);
    }

    /// On non-macOS `preserve_file_metadata` is a documented no-op: it must
    /// neither panic nor touch the output file. Compiled only off macOS, so
    /// ubuntu/windows CI is the runner for this test (macOS never sees it).
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn preserve_file_metadata_is_a_noop_without_panic_on_non_macos() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let src = dir.path().join("src.pdf");
        let dst = dir.path().join("dst.pdf");
        std::fs::write(&src, b"dummy").expect("write src");
        std::fs::write(&dst, b"dummy").expect("write dst");

        preserve_file_metadata(&src, &dst);

        assert_eq!(
            std::fs::read(&dst).expect("read dst"),
            b"dummy",
            "output file must remain byte-identical (no-op)"
        );
    }
}

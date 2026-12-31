use std::{io, path::Path};

pub(crate) fn replace_verified(
    staged: &Path,
    target: &Path,
    mut verify: impl FnMut(&Path) -> io::Result<()>,
    retain_staged: &mut bool,
    mut exchange: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    verify(target)?;
    exchange(staged, target)?;
    // After the exchange this path holds the file that actually occupied the
    // target. Keep it on errors until we've verified which version we moved.
    *retain_staged = true;
    if verify(staged).is_ok() {
        return Ok(());
    }
    // Rollback is also an exchange. Even if the active file changed again,
    // both participants survive and the association keeps its old baseline.
    match exchange(staged, target) {
        Ok(()) => Err(io::Error::other(format!(
            "Destination changed during replacement. Restored {} and retained the other copy at {}.",
            target.display(),
            staged.display(),
        ))),
        Err(error) => Err(io::Error::other(format!(
            "Could not restore {} after a concurrent change. The displaced file is retained at {}. {error}",
            target.display(),
            staged.display(),
        ))),
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn exchange_files(source: &Path, target: &Path) -> io::Result<()> {
    use std::{
        ffi::{CString, c_char, c_int, c_uint},
        os::unix::ffi::OsStrExt,
    };

    // Defined in the macOS SDK's sys/stdio.h.
    const RENAME_SWAP: c_uint = 0x00000002;
    unsafe extern "C" {
        fn renamex_np(source: *const c_char, target: *const c_char, flags: c_uint) -> c_int;
    }
    let source = CString::new(source.as_os_str().as_bytes())?;
    let target = CString::new(target.as_os_str().as_bytes())?;
    // Both path pointers refer to live, NUL-terminated strings.
    let result = unsafe { renamex_np(source.as_ptr(), target.as_ptr(), RENAME_SWAP) };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn exchange_files(_source: &Path, _target: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Atomic occupied-file replacement is unavailable on this platform",
    ))
}

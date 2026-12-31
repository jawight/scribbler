use std::{
    ffi::{CStr, OsStr},
    io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
use objc2_foundation::{NSString, NSURL};

#[link(name = "UniformTypeIdentifiers", kind = "framework")]
unsafe extern "C" {}

pub fn registered_viewers(extension: &str) -> Vec<PathBuf> {
    let extension = NSString::from_str(extension);
    // SAFETY: Launch Services returns application file URLs for the resolved
    // content type. The collection owns the URLs while their paths are copied.
    unsafe {
        let Some(content_type): Option<Retained<AnyObject>> =
            msg_send![class!(UTType), typeWithFilenameExtension: &*extension]
        else {
            return Vec::new();
        };
        let workspace: Retained<AnyObject> = msg_send![class!(NSWorkspace), sharedWorkspace];
        let applications: Retained<AnyObject> =
            msg_send![&*workspace, URLsForApplicationsToOpenContentType: &*content_type];
        let count: usize = msg_send![&*applications, count];
        let mut viewers = (0..count)
            .map(|index| {
                let url: Retained<NSURL> = msg_send![&*applications, objectAtIndex: index];
                let path = url.fileSystemRepresentation();
                PathBuf::from(OsStr::from_bytes(CStr::from_ptr(path.as_ptr()).to_bytes()))
            })
            .filter(|path| path.is_dir())
            .collect::<Vec<_>>();
        viewers.sort_unstable_by(|left, right| {
            left.file_name()
                .cmp(&right.file_name())
                .then_with(|| left.cmp(right))
        });
        viewers.dedup();
        viewers
    }
}

pub fn open(path: &Path, viewer: Option<&Path>) -> io::Result<()> {
    let mut command = std::process::Command::new("/usr/bin/open");
    if let Some(viewer) = viewer {
        if !viewer.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("The selected viewer is unavailable. {}", viewer.display()),
            ));
        }
        command.arg("-a").arg(viewer);
    }
    let output = command.arg(std::path::absolute(path)?).output()?;
    if output.status.success() {
        return Ok(());
    }
    Err(io::Error::other(
        String::from_utf8_lossy(&output.stderr).trim().to_owned(),
    ))
}

use std::path::Path;

use objc2::{
    class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool},
};
use objc2_foundation::NSString;

pub(crate) enum FileKind {
    Image,
    Audiovisual,
    Text,
}

pub(crate) fn file_kind(path: &Path) -> Option<FileKind> {
    let path = NSString::from_str(path.to_str()?);
    // NSWorkspace resolves the file type and its conformance using the system type registry.
    unsafe {
        let workspace: Retained<AnyObject> = msg_send![class!(NSWorkspace), sharedWorkspace];
        let file_type: Option<Retained<NSString>> = msg_send![&*workspace, typeOfFile: &*path, error: std::ptr::null_mut::<*mut AnyObject>()];
        let file_type = file_type?;
        let conforms = |name| {
            let name = NSString::from_str(name);
            let result: Bool = msg_send![&*workspace, type: &*file_type, conformsToType: &*name];
            result.as_bool()
        };
        if conforms("public.image") {
            Some(FileKind::Image)
        } else if conforms("public.audiovisual-content") {
            Some(FileKind::Audiovisual)
        } else if conforms("public.plain-text") {
            Some(FileKind::Text)
        } else {
            None
        }
    }
}

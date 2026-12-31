use std::cell::RefCell;

use objc2::msg_send;
use objc2_foundation::{NSAppleEventDescriptor, NSString};

pub(super) const SUITE: u32 = u32::from_be_bytes(*b"Sbrl");
pub(super) const PROJECT_TITLE: u32 = u32::from_be_bytes(*b"PRTL");
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
const ERROR_NUMBER: u32 = u32::from_be_bytes(*b"errn");
const ERROR_MESSAGE: u32 = u32::from_be_bytes(*b"errs");
const NO_SUCH_OBJECT: i32 = -1728;

thread_local! {
    static ACTIVE_TITLE: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub(super) fn publish(workspace: &super::Workspace) {
    let visible = (!workspace.startup).then_some(workspace.project.title.as_str());
    ACTIVE_TITLE.with_borrow_mut(|current| {
        if current.as_deref() != visible {
            *current = visible.map(str::to_owned);
        }
    });
}

pub(super) fn reply(reply: &NSAppleEventDescriptor) {
    ACTIVE_TITLE.with_borrow(|current| {
        if let Some(title) = current {
            let title = NSAppleEventDescriptor::descriptorWithString(&NSString::from_str(title));
            set_reply(reply, DIRECT_OBJECT, &title);
        } else {
            let number = NSAppleEventDescriptor::descriptorWithInt32(NO_SUCH_OBJECT);
            let message = NSAppleEventDescriptor::descriptorWithString(&NSString::from_str(
                "No Scribbler project is open.",
            ));
            set_reply(reply, ERROR_NUMBER, &number);
            set_reply(reply, ERROR_MESSAGE, &message);
        }
    });
}

fn set_reply(reply: &NSAppleEventDescriptor, keyword: u32, value: &NSAppleEventDescriptor) {
    // SAFETY: AppKit supplies a live reply descriptor. The keyword is a four-byte AEKeyword.
    unsafe {
        let _: () = msg_send![reply, setParamDescriptor: value, forKeyword: keyword];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::rc::Retained;

    #[test]
    fn automation_a01_returns_the_active_project_title_or_no_project_error() {
        let mut workspace = crate::Workspace::blank();
        workspace.project.title = "Field notes — 春".into();
        let request = || NSAppleEventDescriptor::recordDescriptor();
        let parameter = |record: &NSAppleEventDescriptor, keyword: u32| {
            // SAFETY: Test records and their descriptors are held by retained wrappers.
            unsafe {
                let value: Option<Retained<NSAppleEventDescriptor>> =
                    msg_send![record, paramDescriptorForKeyword: keyword];
                value.unwrap()
            }
        };

        publish(&workspace);
        let record = request();
        reply(&record);
        assert_eq!(
            parameter(&record, DIRECT_OBJECT)
                .stringValue()
                .unwrap()
                .to_string(),
            workspace.project.title
        );

        workspace.startup = true;
        publish(&workspace);
        let record = request();
        reply(&record);
        assert_eq!(
            parameter(&record, ERROR_NUMBER).int32Value(),
            NO_SUCH_OBJECT
        );
    }
}

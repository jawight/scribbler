use std::{
    cell::{Cell, RefCell},
    ffi::{CString, c_char, c_void},
    io,
    os::unix::ffi::OsStrExt,
    path::Path,
    ptr,
};

use eframe::egui::{self, ViewportId};
use objc2::{
    class, msg_send,
    rc::{Allocated, Retained},
    runtime::{AnyClass, AnyObject, Bool, Sel},
    sel,
};
use objc2_app_kit::{NSFloatingWindowLevel, NSWindow, NSWindowCollectionBehavior};
use objc2_foundation::{NSError, NSString, NSURL};

use super::Shortcut;

type CarbonRef = *mut c_void;
type EventHandler = extern "C" fn(CarbonRef, CarbonRef, CarbonRef) -> i32;

#[repr(C)]
struct EventType {
    class: u32,
    kind: u32,
}

#[repr(C)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> CarbonRef;
    fn InstallEventHandler(
        target: CarbonRef,
        handler: EventHandler,
        count: u32,
        types: *const EventType,
        data: CarbonRef,
        result: *mut CarbonRef,
    ) -> i32;
    fn RemoveEventHandler(handler: CarbonRef) -> i32;
    fn RegisterEventHotKey(
        code: u32,
        modifiers: u32,
        id: HotKeyId,
        target: CarbonRef,
        options: u32,
        result: *mut CarbonRef,
    ) -> i32;
    fn UnregisterEventHotKey(hot_key: CarbonRef) -> i32;
}

unsafe extern "C" {
    fn class_addMethod(
        class: &AnyClass,
        name: Sel,
        implementation: *const c_void,
        types: *const c_char,
    ) -> Bool;
}

thread_local! {
    static OPEN: Cell<bool> = const { Cell::new(false) };
    static CONTEXT: RefCell<Option<egui::Context>> = const { RefCell::new(None) };
}

pub(super) fn take_open() -> bool {
    OPEN.replace(false)
}

fn request_open() {
    OPEN.set(true);
    CONTEXT.with_borrow(|ctx| {
        if let Some(ctx) = ctx {
            ctx.request_repaint_of(ViewportId::ROOT);
        }
    });
}

extern "C" fn hot_key(_next: CarbonRef, _event: CarbonRef, _data: CarbonRef) -> i32 {
    request_open();
    0
}

#[derive(Default)]
pub(super) struct Native {
    attempted: bool,
    configured: Option<Shortcut>,
    handler: CarbonRef,
    registered: CarbonRef,
}

impl Native {
    pub fn update(
        &mut self,
        ctx: &egui::Context,
        shortcut: Option<Shortcut>,
    ) -> Result<(), String> {
        if !self.attempted {
            CONTEXT.set(Some(ctx.clone()));
            install_dock_menu();
            self.attempted = true;
        }
        if shortcut == self.configured {
            return Ok(());
        }
        self.configured = shortcut;
        // Carbon registration, handler, and callbacks all run on the app thread.
        unsafe {
            if !self.registered.is_null() {
                UnregisterEventHotKey(self.registered);
                self.registered = ptr::null_mut();
            }
            let Some(shortcut) = shortcut else {
                return Ok(());
            };
            let target = GetApplicationEventTarget();
            if self.handler.is_null() {
                let event = EventType {
                    class: u32::from_be_bytes(*b"keyb"),
                    kind: 5,
                };
                let status = InstallEventHandler(
                    target,
                    hot_key,
                    1,
                    &event,
                    ptr::null_mut(),
                    &mut self.handler,
                );
                if status != 0 {
                    return Err(format!(
                        "Cannot install the Scratch Pad shortcut handler ({status})."
                    ));
                }
            }
            let id = HotKeyId {
                signature: u32::from_be_bytes(*b"ScPd"),
                id: 1,
            };
            let status = RegisterEventHotKey(
                shortcut.key,
                shortcut.modifiers,
                id,
                target,
                0,
                &mut self.registered,
            );
            if status != 0 {
                return Err(format!(
                    "Cannot register {} as the Scratch Pad shortcut ({status}).",
                    shortcut.label()
                ));
            }
        }
        Ok(())
    }
}

impl Drop for Native {
    fn drop(&mut self) {
        // These registrations belong to this application instance.
        unsafe {
            if !self.registered.is_null() {
                UnregisterEventHotKey(self.registered);
            }
            if !self.handler.is_null() {
                RemoveEventHandler(self.handler);
            }
        }
    }
}

fn install_dock_menu() {
    // Winit owns the delegate. Add only selectors absent from its class.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let delegate: Option<Retained<AnyObject>> = msg_send![app, delegate];
        if let Some(delegate) = delegate {
            let class = delegate.class();
            class_addMethod(
                class,
                sel!(applicationDockMenu:),
                dock_menu as *const c_void,
                c"@@:@".as_ptr(),
            );
            class_addMethod(
                class,
                sel!(scribblerOpenScratchPad:),
                dock_action as *const c_void,
                c"v@:@".as_ptr(),
            );
        }
    }
}

extern "C-unwind" fn dock_action(_delegate: &AnyObject, _selector: Sel, _sender: &AnyObject) {
    request_open();
}

extern "C-unwind" fn dock_menu(
    delegate: &AnyObject,
    _selector: Sel,
    _app: &AnyObject,
) -> *mut AnyObject {
    // AppKit calls this selector on the main thread and retains the returned menu as needed.
    unsafe {
        let menu: Retained<AnyObject> = msg_send![class!(NSMenu), new];
        let item: Allocated<AnyObject> = msg_send![class!(NSMenuItem), alloc];
        let item: Retained<AnyObject> = msg_send![item, initWithTitle: &*NSString::from_str("Scratch Pad"), action: sel!(scribblerOpenScratchPad:), keyEquivalent: &*NSString::from_str("")];
        let _: () = msg_send![&*item, setTarget: delegate];
        let _: () = msg_send![&*menu, addItem: &*item];
        Retained::autorelease_return(menu)
    }
}

pub(super) fn activate() {
    // Called on the UI thread by a user invocation of Scratch Pad.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, activateIgnoringOtherApps: Bool::YES];
    }
}

pub(super) fn float(ctx: &egui::Context) {
    let Some(number) = eframe::macos_window_number(ctx) else {
        return;
    };
    // The viewport number is recorded by eframe for this native window.
    let window: Option<Retained<NSWindow>> = unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        msg_send![app, windowWithWindowNumber: number]
    };
    let Some(window) = window else { return };
    let behavior = NSWindowCollectionBehavior::CanJoinAllSpaces
        | NSWindowCollectionBehavior::FullScreenAuxiliary;
    if window.collectionBehavior() != behavior {
        window.setCollectionBehavior(behavior);
    }
    if window.level() != NSFloatingWindowLevel {
        window.setLevel(NSFloatingWindowLevel);
    }
    if window.hidesOnDeactivate() {
        window.setHidesOnDeactivate(false);
    }
}

pub(super) fn trash(path: &Path) -> io::Result<()> {
    let path = CString::new(path.as_os_str().as_bytes())?;
    // The file URL uses exact filesystem bytes. NSFileManager performs recoverable system Trash.
    unsafe {
        let url: Retained<NSURL> = msg_send![class!(NSURL),
            fileURLWithFileSystemRepresentation: path.as_ptr(),
            isDirectory: Bool::NO,
            relativeToURL: ptr::null::<NSURL>()
        ];
        let manager: Retained<AnyObject> = msg_send![class!(NSFileManager), defaultManager];
        let result: Result<(), Retained<NSError>> = msg_send![&*manager, trashItemAtURL: &*url, resultingItemURL: ptr::null_mut::<*mut NSURL>(), error: _];
        result.map_err(|error| io::Error::other(error.localizedDescription().to_string()))
    }
}

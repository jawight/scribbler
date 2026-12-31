use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::Path,
};

use eframe::egui;
use objc2::{
    class, msg_send,
    rc::{Retained, Weak},
    runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel},
    sel,
};
use objc2_foundation::{NSArray, NSPoint, NSRect, NSString};
use scribbler::project::{Kind, Project};
use uuid::Uuid;

use super::LinkProject;

pub(crate) fn quick_look(path: &Path) -> std::io::Result<()> {
    quick_look_retaining(path, ())
}

pub(crate) fn quick_look_retaining(path: &Path, asset: impl Send + 'static) -> std::io::Result<()> {
    let mut child = std::process::Command::new("/usr/bin/qlmanage")
        .arg("-p")
        .arg(path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
        drop(asset);
    });
    Ok(())
}

struct Regions {
    window: Weak<AnyObject>,
    project: LinkProject,
    ctx: egui::Context,
    headers: Vec<(Uuid, egui::Rect)>,
    bookmark_sidebar: Option<egui::Rect>,
    eligible_documents: HashSet<Uuid>,
    dropped: Option<UrlDrop>,
    fallback_operation: usize,
}

struct UrlDrop {
    frame: u64,
    pane: Option<Uuid>,
    title: String,
    point: egui::Pos2,
    address: String,
    source: Option<LinkProject>,
}

thread_local! {
    static REGIONS: RefCell<HashMap<isize, Regions>> = RefCell::default();
}

unsafe extern "C" {
    fn object_setClass(object: &AnyObject, class: &AnyClass) -> *const AnyClass;
}

pub(crate) fn begin(ctx: &egui::Context) {
    let Some(number) = eframe::macos_window_number(ctx) else {
        return;
    };
    REGIONS.with_borrow_mut(|windows| {
        windows.retain(|_, regions| regions.window.load().is_some());
        if let Some(regions) = windows.get_mut(&number) {
            regions.headers.clear();
            regions.bookmark_sidebar = None;
            if regions
                .dropped
                .as_ref()
                .is_some_and(|drop| drop.frame != ctx.cumulative_frame_nr())
            {
                regions.dropped = None;
            }
        }
    });
}

pub(super) fn register_project(ctx: &egui::Context, project: LinkProject) {
    let Some(number) = eframe::macos_window_number(ctx) else {
        return;
    };
    REGIONS.with_borrow_mut(|windows| {
        if let Some(regions) = windows.get_mut(&number)
            && regions.window.load().is_some()
        {
            regions.project = project;
            return;
        }
        // eframe identifies the viewport's live NSWindow on the main thread.
        let window: Option<Retained<AnyObject>> = unsafe {
            let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
            msg_send![&*app, windowWithWindowNumber: number]
        };
        if let Some(window) = window {
            windows.insert(
                number,
                Regions {
                    window: Weak::new(&window),
                    project,
                    ctx: ctx.clone(),
                    headers: Vec::new(),
                    bookmark_sidebar: None,
                    eligible_documents: HashSet::new(),
                    dropped: None,
                    fallback_operation: 0,
                },
            );
        }
    });
}

pub(super) fn take_url(
    ctx: &egui::Context,
    pane: Uuid,
    rect: egui::Rect,
    project: &Project,
) -> Option<(String, Option<LinkProject>)> {
    let number = eframe::macos_window_number(ctx)?;
    let window = REGIONS.with_borrow(|windows| windows.get(&number)?.window.load())?;
    install(&window);
    REGIONS.with_borrow_mut(|windows| {
        let regions = windows.get_mut(&number)?;
        // AppKit asks about hover between UI frames. Keep the current header targets available
        // without borrowing the workspace from a native callback.
        if regions.headers.is_empty() {
            regions.eligible_documents = crate::walk(&project.items)
                .into_iter()
                .filter(|item| item.kind == Kind::Text)
                .map(|item| item.id)
                .collect();
        }
        regions.headers.push((pane, rect));
        if regions.dropped.as_ref().is_some_and(|drop| {
            drop.frame == ctx.cumulative_frame_nr()
                && drop.pane == Some(pane)
                && rect.contains(drop.point)
        }) {
            regions
                .dropped
                .take()
                .map(|drop| (drop.address, drop.source))
        } else {
            None
        }
    })
}

pub(crate) fn take_bookmark_url(
    ctx: &egui::Context,
    rect: egui::Rect,
) -> Option<(egui::Pos2, String, String)> {
    let number = eframe::macos_window_number(ctx)?;
    let window = REGIONS.with_borrow(|windows| windows.get(&number)?.window.load())?;
    install(&window);
    REGIONS.with_borrow_mut(|windows| {
        let regions = windows.get_mut(&number)?;
        regions.bookmark_sidebar = Some(rect);
        if regions.dropped.as_ref().is_some_and(|drop| {
            drop.frame == ctx.cumulative_frame_nr()
                && drop.pane.is_none()
                && rect.contains(drop.point)
        }) {
            regions
                .dropped
                .take()
                .map(|drop| (drop.point, drop.address, drop.title))
        } else {
            None
        }
    })
}

fn install(window: &AnyObject) {
    // Add URL pasteboard support to this window's existing content view. File and other
    // payloads continue through the original drag destination methods.
    unsafe {
        let view: Option<Retained<AnyObject>> = msg_send![window, contentView];
        let Some(view) = view else { return };
        let current = view.class();
        let name = c"ScribblerCopyholderDropView";
        if current.name() == name {
            return;
        }
        let subclass = if let Some(class) = AnyClass::get(name) {
            if class.superclass() != Some(current) {
                return;
            }
            class
        } else {
            let Some(mut builder) = ClassBuilder::new(name, current) else {
                return;
            };
            builder.add_method(
                sel!(draggingEntered:),
                entered as extern "C-unwind" fn(_, _, _) -> _,
            );
            builder.add_method(
                sel!(draggingUpdated:),
                updated as extern "C-unwind" fn(_, _, _) -> _,
            );
            builder.add_method(
                sel!(prepareForDragOperation:),
                prepare as extern "C-unwind" fn(_, _, _) -> _,
            );
            builder.add_method(
                sel!(performDragOperation:),
                perform as extern "C-unwind" fn(_, _, _) -> _,
            );
            builder.register()
        };
        let _ = object_setClass(&view, subclass);
        let registered: Option<Retained<NSArray<NSString>>> =
            msg_send![&*view, registeredDraggedTypes];
        let mut types = registered.as_deref().map_or_else(Vec::new, NSArray::to_vec);
        types.push(NSString::from_str("public.url"));
        let types = NSArray::from_retained_slice(&types);
        let _: () = msg_send![&*view, registerForDraggedTypes: &*types];
    }
}

fn dragged_url(info: &AnyObject) -> Option<String> {
    // Finder payloads stay on Winit's file drop path.
    unsafe {
        let board: Retained<AnyObject> = msg_send![info, draggingPasteboard];
        let file_type = NSString::from_str("public.file-url");
        let file: Option<Retained<NSString>> = msg_send![&*board, stringForType: &*file_type];
        let legacy_type = NSString::from_str("NSFilenamesPboardType");
        let filenames: Option<Retained<AnyObject>> =
            msg_send![&*board, propertyListForType: &*legacy_type];
        if file.is_some() || filenames.is_some() {
            return None;
        }
        let url_type = NSString::from_str("public.url");
        let url: Option<Retained<NSString>> = msg_send![&*board, stringForType: &*url_type];
        url.map(|url| url.to_string())
    }
}

fn drop_location(view: &AnyObject, info: &AnyObject, url: String) -> Option<(isize, UrlDrop)> {
    // AppKit supplies an NSDraggingInfo sender and window-local point on the main thread.
    unsafe {
        let window: Option<Retained<AnyObject>> = msg_send![view, window];
        let window = window?;
        let number: isize = msg_send![&*window, windowNumber];
        let point: NSPoint = msg_send![info, draggingLocation];
        let bounds: NSRect = msg_send![view, bounds];
        REGIONS.with_borrow(|windows| {
            let regions = windows.get(&number)?;
            let zoom = regions.ctx.zoom_factor();
            let point = egui::pos2(point.x as f32, (bounds.size.height - point.y) as f32) / zoom;
            if regions
                .bookmark_sidebar
                .is_some_and(|rect| rect.contains(point))
                && scribbler::organization::ReferenceTarget::External(url.clone())
                    .validate()
                    .is_ok()
            {
                let board: Retained<AnyObject> = msg_send![info, draggingPasteboard];
                let title_type = NSString::from_str("public.url-name");
                let title: Option<Retained<NSString>> =
                    msg_send![&*board, stringForType: &*title_type];
                return Some((
                    number,
                    UrlDrop {
                        frame: regions.ctx.cumulative_frame_nr(),
                        pane: None,
                        point,
                        address: url,
                        title: title.map_or_else(String::new, |title| title.to_string()),
                        source: None,
                    },
                ));
            }
            let (pane, _) = regions
                .headers
                .iter()
                .find(|(_, rect)| rect.contains(point))?;
            let mut source = None;
            super::resolve_url(&url, |id| {
                source = source_project(info, windows);
                source
                    .as_ref()
                    .is_some_and(|source| source.matches(&regions.project))
                    && regions.eligible_documents.contains(&id)
            })?;
            Some((
                number,
                UrlDrop {
                    frame: regions.ctx.cumulative_frame_nr(),
                    pane: Some(*pane),
                    title: String::new(),
                    point,
                    address: url,
                    source,
                },
            ))
        })
    }
}

fn source_project(info: &AnyObject, windows: &HashMap<isize, Regions>) -> Option<LinkProject> {
    // AppKit only supplies the source for drags originating in this application.
    unsafe {
        let source: Option<Retained<AnyObject>> = msg_send![info, draggingSource];
        let source = source?;
        let is_window: Bool = msg_send![&*source, isKindOfClass: class!(NSWindow)];
        let window = if is_window.as_bool() {
            source
        } else {
            let responds: Bool = msg_send![&*source, respondsToSelector: sel!(window)];
            if !responds.as_bool() {
                return None;
            }
            let window: Option<Retained<AnyObject>> = msg_send![&*source, window];
            let window = window?;
            let is_window: Bool = msg_send![&*window, isKindOfClass: class!(NSWindow)];
            if !is_window.as_bool() {
                return None;
            }
            window
        };
        let number: isize = msg_send![&*window, windowNumber];
        let registered = windows.get(&number)?;
        std::ptr::eq(&*registered.window.load()?, &*window).then(|| registered.project.clone())
    }
}

fn original_class(view: &AnyObject) -> &'static AnyClass {
    view.class().superclass().expect("drag view superclass")
}

fn viewport_number(view: &AnyObject) -> Option<isize> {
    // A content view can briefly be detached while AppKit moves its window.
    unsafe {
        let window: Option<Retained<AnyObject>> = msg_send![view, window];
        window.map(|window| msg_send![&*window, windowNumber])
    }
}

extern "C-unwind" fn entered(view: &AnyObject, selector: Sel, info: &AnyObject) -> usize {
    if let Some(url) = dragged_url(info) {
        return usize::from(drop_location(view, info, url).is_some());
    }
    let class = original_class(view);
    // Keep the source window's file drag behavior and compute the fallback once.
    let operation = if class.instance_method(selector).is_some() {
        unsafe { msg_send![super(view, class), draggingEntered: info] }
    } else {
        0
    };
    if let Some(number) = viewport_number(view) {
        REGIONS.with_borrow_mut(|windows| {
            if let Some(regions) = windows.get_mut(&number) {
                regions.fallback_operation = operation;
            }
        });
    }
    operation
}

extern "C-unwind" fn updated(view: &AnyObject, selector: Sel, info: &AnyObject) -> usize {
    if let Some(url) = dragged_url(info) {
        return usize::from(drop_location(view, info, url).is_some());
    }
    let class = original_class(view);
    if class.instance_method(selector).is_some() {
        unsafe { msg_send![super(view, class), draggingUpdated: info] }
    } else {
        viewport_number(view).map_or(0, |number| {
            REGIONS.with_borrow(|windows| {
                windows
                    .get(&number)
                    .map_or(0, |regions| regions.fallback_operation)
            })
        })
    }
}

extern "C-unwind" fn prepare(view: &AnyObject, selector: Sel, info: &AnyObject) -> Bool {
    if let Some(url) = dragged_url(info) {
        return Bool::new(drop_location(view, info, url).is_some());
    }
    let class = original_class(view);
    if class.instance_method(selector).is_some() {
        unsafe { msg_send![super(view, class), prepareForDragOperation: info] }
    } else {
        Bool::YES
    }
}

extern "C-unwind" fn perform(view: &AnyObject, selector: Sel, info: &AnyObject) -> Bool {
    if let Some(url) = dragged_url(info) {
        let Some((number, drop)) = drop_location(view, info, url) else {
            return Bool::NO;
        };
        REGIONS.with_borrow_mut(|windows| {
            if let Some(regions) = windows.get_mut(&number) {
                regions.dropped = Some(drop);
                regions.ctx.request_repaint();
            }
        });
        return Bool::YES;
    }
    let class = original_class(view);
    if class.instance_method(selector).is_some() {
        unsafe { msg_send![super(view, class), performDragOperation: info] }
    } else {
        Bool::NO
    }
}

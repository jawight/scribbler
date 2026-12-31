//! Native HTTP(S) pages embedded in the AppKit content view.
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::{Rc, Weak},
};

use block2::{Block, RcBlock};
use eframe::egui;
use objc2::{
    MainThreadMarker, class, msg_send,
    rc::{Allocated, Retained},
    runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel},
    sel,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString, NSURL};
use url::Url;

use crate::find_view::{Command, FindView};
use scribbler::writing::FindDirection;

#[link(name = "WebKit", kind = "framework")]
unsafe extern "C" {
    // Reference WebKit directly so a release link cannot dead-strip the framework.
    #[link_name = "OBJC_CLASS_$_WKWebView"]
    static WK_WEB_VIEW_CLASS: AnyClass;
}

thread_local! {
    static FIND_MONITOR: Cell<bool> = const { Cell::new(false) };
    static VIEWS: RefCell<HashMap<usize, Weak<State>>> = RefCell::default();
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Load {
    Loading,
    Ready,
    Failed,
}

#[derive(Clone, Copy)]
struct Placement {
    rect: egui::Rect,
    layer: egui::LayerId,
}

struct State {
    view: Retained<AnyObject>,
    window: isize,
    viewport: egui::ViewportId,
    ctx: egui::Context,
    placement: Cell<Option<Placement>>,
    allow_links: Cell<bool>,
    load: Cell<Load>,
    has_page: Cell<bool>,
    navigation: RefCell<Option<Retained<AnyObject>>>,
    find_enabled: Cell<bool>,
    find_command: Cell<Option<Command>>,
    find_result: RefCell<Option<FindResult>>,
    find_generation: Cell<usize>,
}

impl State {
    fn change_load(&self, load: Load) {
        self.load.set(load);
        self.ctx.request_repaint_of(self.viewport);
    }

    fn active(&self, navigation: Option<&AnyObject>) -> bool {
        match (self.navigation.borrow().as_deref(), navigation) {
            (Some(active), Some(navigation)) => std::ptr::eq(active, navigation),
            (None, _) => true,
            _ => false,
        }
    }

    fn load_request(&self, url: &NSURL) {
        unsafe {
            let request: Retained<AnyObject> = msg_send![class!(NSURLRequest), requestWithURL: url];
            let navigation: Option<Retained<AnyObject>> =
                msg_send![&*self.view, loadRequest: &*request];
            self.change_load(if navigation.is_some() {
                Load::Loading
            } else {
                Load::Failed
            });
            *self.navigation.borrow_mut() = navigation;
        }
    }

    fn position(&self, ctx: &egui::Context) {
        let visible = self.placement.get().filter(|placement| {
            !egui::Popup::is_any_open(ctx)
                && ctx.memory(|memory| {
                    memory.is_above_modal_layer(placement.layer)
                        && !memory.layer_ids().any(|layer| {
                            layer != placement.layer
                                && layer.order >= egui::Order::Middle
                                && memory.areas().is_visible(&layer)
                                && memory
                                    .area_rect(layer.id)
                                    .is_some_and(|area| area.intersects(placement.rect))
                        })
                })
        });
        unsafe {
            if let Some(placement) = visible {
                let parent: Option<Retained<AnyObject>> = msg_send![&*self.view, superview];
                if let Some(parent) = parent {
                    let bounds: NSRect = msg_send![&*parent, bounds];
                    let flipped: Bool = msg_send![&*parent, isFlipped];
                    let zoom = f64::from(ctx.zoom_factor());
                    let rect = placement.rect;
                    let y = if flipped.as_bool() {
                        f64::from(rect.top()) * zoom
                    } else {
                        bounds.size.height - f64::from(rect.bottom()) * zoom
                    };
                    let frame = NSRect::new(
                        NSPoint::new(
                            bounds.origin.x + f64::from(rect.left()) * zoom,
                            bounds.origin.y + y,
                        ),
                        NSSize::new(
                            f64::from(rect.width()) * zoom,
                            f64::from(rect.height()) * zoom,
                        ),
                    );
                    let old: NSRect = msg_send![&*self.view, frame];
                    if old != frame {
                        let _: () = msg_send![&*self.view, setFrame: frame];
                    }
                    let _: () = msg_send![&*self.view, setHidden: Bool::NO];
                    return;
                }
            }
            self.hide();
        }
    }

    /// Return keys to the eframe view when an overlay removes the focused page.
    unsafe fn hide(&self) {
        unsafe {
            let view = &*self.view;
            let hidden: Bool = msg_send![view, isHidden];
            if hidden.as_bool() {
                return;
            }
            let window: Option<Retained<AnyObject>> = msg_send![view, window];
            if let Some(window) = window {
                let responder: Option<Retained<AnyObject>> = msg_send![&*window, firstResponder];
                let parent: Option<Retained<AnyObject>> = msg_send![view, superview];
                if let (Some(responder), Some(parent)) = (responder, parent) {
                    let is_view: Bool = msg_send![&*responder, isKindOfClass: class!(NSView)];
                    if is_view.as_bool() {
                        let in_web_view: Bool = msg_send![&*responder, isDescendantOf: view];
                        if in_web_view.as_bool() {
                            let _: Bool = msg_send![&*window, makeFirstResponder: &*parent];
                        }
                    }
                }
            }
            let _: () = msg_send![view, setHidden: Bool::YES];
        }
    }
}

enum FindResult {
    Match(bool, bool),
    Selection(String),
}

fn complete_find(state: &Weak<State>, generation: usize, result: FindResult) {
    if let Some(state) = state.upgrade()
        && state.find_generation.get() == generation
    {
        *state.find_result.borrow_mut() = Some(result);
        state.ctx.request_repaint_of(state.viewport);
    }
}

impl State {
    fn has_native_focus(&self) -> bool {
        // AppKit owns every object queried here. Test the responder only when it is an NSView.
        unsafe {
            let hidden: Bool = msg_send![&*self.view, isHidden];
            let window: Option<Retained<AnyObject>> = msg_send![&*self.view, window];
            let Some(window) = window.filter(|_| !hidden.as_bool()) else {
                return false;
            };
            let key: Bool = msg_send![&*window, isKeyWindow];
            let responder: Option<Retained<AnyObject>> = msg_send![&*window, firstResponder];
            let Some(responder) = responder.filter(|_| key.as_bool()) else {
                return false;
            };
            let is_view: Bool = msg_send![&*responder, isKindOfClass: class!(NSView)];
            is_view.as_bool() && {
                let descendant: Bool = msg_send![&*responder, isDescendantOf: &*self.view];
                descendant.as_bool()
            }
        }
    }
}

fn install_find_monitor() -> bool {
    const KEY_DOWN: usize = 1 << 10;
    const COMMAND: usize = 1 << 20;
    const SHIFT: usize = 1 << 17;
    const CONTROL: usize = 1 << 18;
    const OPTION: usize = 1 << 19;
    let handler = RcBlock::new(|event: *mut AnyObject| {
        // Handle only Find shortcuts in the focused Quick Reference WebKit view.
        let (flags, code, window): (usize, u16, isize) = unsafe {
            (
                msg_send![event, modifierFlags],
                msg_send![event, keyCode],
                msg_send![event, windowNumber],
            )
        };
        let command = match (flags & (COMMAND | SHIFT | CONTROL | OPTION), code) {
            (COMMAND, 3) => Command::Open,
            (COMMAND, 5) => Command::Navigate(FindDirection::Forward),
            (flags, 5) if flags == (COMMAND | SHIFT) => Command::Navigate(FindDirection::Backward),
            (COMMAND, 14) => Command::Selection,
            _ => return event,
        };
        let Some(state) = states(window)
            .into_iter()
            .find(|state| state.find_enabled.get() && state.has_native_focus())
        else {
            return event;
        };
        state.find_command.set(Some(command));
        state.ctx.request_repaint_of(state.viewport);
        std::ptr::null_mut()
    });
    // AppKit retains the monitor block for the lifetime of the application.
    let monitor: *mut AnyObject = unsafe {
        msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: KEY_DOWN, handler: &*handler]
    };
    !monitor.is_null()
}

/// Reconciles native overlays at every workspace exit, including early returns.
pub(crate) struct Frame(egui::Context, Option<isize>);

impl Frame {
    pub(crate) fn begin(ctx: &egui::Context) -> Self {
        let number = eframe::macos_window_number(ctx);
        if let Some(number) = number {
            for state in states(number) {
                state.placement.set(None);
            }
        }
        Self(ctx.clone(), number)
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        if let Some(number) = self.1 {
            for state in states(number) {
                state.position(&self.0);
            }
        }
    }
}

fn states(window: isize) -> Vec<Rc<State>> {
    VIEWS.with_borrow(|views| {
        views
            .values()
            .filter_map(Weak::upgrade)
            .filter(|view| view.window == window)
            .collect()
    })
}

pub(super) struct View {
    state: Rc<State>,
    delegate: Retained<AnyObject>,
    original: Retained<NSURL>,
}

impl View {
    pub(super) fn new(ctx: &egui::Context, address: &Url, allow_links: bool) -> Option<Self> {
        let window = eframe::macos_window_number(ctx)?;
        let _main_thread = MainThreadMarker::new()?;
        let original = NSURL::URLWithString(&NSString::from_str(address.as_str()))?;
        // WKWebView, its delegate, and its parent AppKit window all live on the main thread.
        unsafe {
            let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
            let native_window: Option<Retained<AnyObject>> =
                msg_send![&*app, windowWithWindowNumber: window];
            let parent: Option<Retained<AnyObject>> = msg_send![&*native_window?, contentView];
            let parent = parent?;
            let class = &WK_WEB_VIEW_CLASS;
            let configuration_class = AnyClass::get(c"WKWebViewConfiguration")?;
            let configuration: Retained<AnyObject> = msg_send![configuration_class, new];
            let data_store_class = AnyClass::get(c"WKWebsiteDataStore")?;
            let data_store: Retained<AnyObject> =
                msg_send![data_store_class, nonPersistentDataStore];
            let _: () = msg_send![&*configuration, setWebsiteDataStore: &*data_store];
            let allocated: Allocated<AnyObject> = msg_send![class, alloc];
            let view: Retained<AnyObject> = msg_send![
                allocated,
                initWithFrame: NSRect::ZERO,
                configuration: &*configuration
            ];
            let delegate: Retained<AnyObject> = msg_send![delegate_class(), new];
            let state = Rc::new(State {
                view,
                window,
                viewport: ctx.viewport_id(),
                ctx: ctx.clone(),
                placement: Cell::new(None),
                allow_links: Cell::new(allow_links),
                load: Cell::new(Load::Loading),
                has_page: Cell::new(false),
                navigation: RefCell::new(None),
                find_enabled: Cell::new(false),
                find_command: Cell::new(None),
                find_result: RefCell::new(None),
                find_generation: Cell::new(0),
            });
            VIEWS.with_borrow_mut(|views| views.insert(key(&delegate), Rc::downgrade(&state)));
            let _: () = msg_send![&*state.view, setNavigationDelegate: &*delegate];
            let _: () = msg_send![&*state.view, setHidden: Bool::YES];
            let _: () = msg_send![&*parent, addSubview: &*state.view];
            state.load_request(&original);
            Some(Self {
                state,
                delegate,
                original,
            })
        }
    }

    pub(super) fn draw(&self, ui: &mut egui::Ui, allow_links: bool) {
        self.state.allow_links.set(allow_links);
        match self.state.load.get() {
            Load::Loading => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Loading…");
                });
            }
            Load::Failed => {
                ui.label(super::web_load_failed());
            }
            Load::Ready => {}
        }
        let rect = ui.available_rect_before_wrap().intersect(ui.clip_rect());
        if self.state.has_page.get() && rect.is_positive() {
            self.state.placement.set(Some(Placement {
                rect,
                layer: ui.layer_id(),
            }));
        }
    }

    pub(super) fn find(&self, ui: &egui::Ui, id: egui::Id, find: &mut FindView) {
        let state = &self.state;
        if !ui.is_enabled() || !state.has_page.get() {
            state.find_enabled.set(false);
            return;
        }
        state.find_enabled.set(true);
        FIND_MONITOR.with(|installed| {
            if !installed.get() {
                installed.set(install_find_monitor());
            }
        });
        let result = state.find_result.borrow_mut().take();
        match result {
            Some(FindResult::Match(found, enter)) => find.report_read_only(ui.ctx(), found, enter),
            Some(FindResult::Selection(selection)) => find.capture_native_selection(selection),
            None => {}
        }
        let Some((command, enter, query, case_sensitive)) =
            find.native_read_only(ui, id, state.has_native_focus(), state.find_command.take())
        else {
            return;
        };
        let generation = state.find_generation.get().wrapping_add(1);
        state.find_generation.set(generation);
        let weak = Rc::downgrade(state);
        let view = &*state.view;
        // WebKit owns its live selection and scroll position. Completion runs on the main thread.
        unsafe {
            match command {
                Command::Navigate(direction) => {
                    let Some(class) = AnyClass::get(c"WKFindConfiguration") else {
                        find.report_read_only(ui.ctx(), false, enter);
                        return;
                    };
                    let configuration: Retained<AnyObject> = msg_send![class, new];
                    let _: () =
                        msg_send![&*configuration, setCaseSensitive: Bool::from(case_sensitive)];
                    let _: () = msg_send![&*configuration, setBackwards: Bool::from(direction == FindDirection::Backward)];
                    let _: () = msg_send![&*configuration, setWraps: Bool::YES];
                    let completion = RcBlock::new(move |result: *mut AnyObject| {
                        let found = !result.is_null() && {
                            let matched: Bool = msg_send![result, matchFound];
                            matched.as_bool()
                        };
                        complete_find(&weak, generation, FindResult::Match(found, enter));
                    });
                    let _: () = msg_send![
                        view, findString: &*NSString::from_str(&query),
                        withConfiguration: &*configuration, completionHandler: &*completion
                    ];
                }
                Command::Selection => {
                    let completion =
                        RcBlock::new(move |result: *mut AnyObject, _error: *mut AnyObject| {
                            let Some(result) = result.as_ref() else {
                                return;
                            };
                            let is_string: Bool =
                                msg_send![result, isKindOfClass: class!(NSString)];
                            if is_string.as_bool() {
                                let string = &*(std::ptr::from_ref(result).cast::<NSString>());
                                complete_find(
                                    &weak,
                                    generation,
                                    FindResult::Selection(string.to_string()),
                                );
                            }
                        });
                    let _: () = msg_send![
                        view, evaluateJavaScript: &*NSString::from_str("window.getSelection().toString()"),
                        completionHandler: &*completion
                    ];
                }
                _ => {}
            }
        }
    }

    pub(super) fn commands(&self, ui: &mut egui::Ui) {
        let view = &*self.state.view;
        unsafe {
            let back: Bool = msg_send![view, canGoBack];
            let forward: Bool = msg_send![view, canGoForward];
            if ui
                .add_enabled(back.as_bool(), egui::Button::new("Back"))
                .clicked()
            {
                let _: Option<Retained<AnyObject>> = msg_send![view, goBack];
                ui.close();
            }
            if ui
                .add_enabled(forward.as_bool(), egui::Button::new("Forward"))
                .clicked()
            {
                let _: Option<Retained<AnyObject>> = msg_send![view, goForward];
                ui.close();
            }
            if ui.button("Reload").clicked() {
                if self.state.has_page.get() {
                    let _: Option<Retained<AnyObject>> = msg_send![view, reloadFromOrigin];
                } else {
                    self.state.load_request(&self.original);
                }
                ui.close();
            }
            let zoom_supported: Bool = msg_send![view, respondsToSelector: sel!(setPageZoom:)];
            if self.state.has_page.get() && zoom_supported.as_bool() {
                let zoom: f64 = msg_send![view, pageZoom];
                for (label, next) in [
                    ("Make Text Bigger", zoom * 1.2),
                    ("Make Text Smaller", zoom / 1.2),
                ] {
                    if ui
                        .add_enabled((0.25..=5.0).contains(&next), egui::Button::new(label))
                        .clicked()
                    {
                        let _: () = msg_send![view, setPageZoom: next];
                        ui.close();
                    }
                }
            }
        }
    }
}

impl Drop for View {
    fn drop(&mut self) {
        VIEWS.with_borrow_mut(|views| views.remove(&key(&self.delegate)));
        unsafe {
            self.state.hide();
            let view = &*self.state.view;
            let _: () = msg_send![view, setNavigationDelegate: None::<&AnyObject>];
            let _: () = msg_send![view, stopLoading];
            let _: () = msg_send![view, removeFromSuperview];
        }
    }
}

fn key(object: &AnyObject) -> usize {
    std::ptr::from_ref(object).addr()
}

fn with_state(delegate: &AnyObject, f: impl FnOnce(&State)) {
    let state = VIEWS.with_borrow(|views| views.get(&key(delegate)).and_then(Weak::upgrade));
    if let Some(state) = state {
        f(&state);
    }
}

const LINK: isize = 0;
const FORM: isize = 1;
const RESUBMIT: isize = 4;
// NSEventModifierFlagOption
const OPTION: usize = 1 << 19;

fn hand_off(
    kind: isize,
    new_window: bool,
    same_frame: bool,
    allow_links: bool,
    option: bool,
) -> bool {
    (kind == LINK && new_window)
        || (same_frame && matches!(kind, LINK | FORM | RESUBMIT) && !(allow_links ^ option))
}

type Decision = Block<dyn Fn(isize)>;

extern "C-unwind" fn decide_action(
    delegate: &AnyObject,
    _: Sel,
    _: &AnyObject,
    action: &AnyObject,
    decision: &Decision,
) {
    let mut external = false;
    let mut destination: Option<Retained<NSURL>> = None;
    with_state(delegate, |state| unsafe {
        let kind: isize = msg_send![action, navigationType];
        let target: Option<Retained<AnyObject>> = msg_send![action, targetFrame];
        let source: Retained<AnyObject> = msg_send![action, sourceFrame];
        let same_frame = target.as_deref().is_some_and(|target| {
            let source_main: Bool = msg_send![&*source, isMainFrame];
            let target_main: Bool = msg_send![target, isMainFrame];
            let equal: Bool = msg_send![&*source, isEqual: target];
            equal.as_bool() || (source_main.as_bool() && target_main.as_bool())
        });
        let modifiers: usize = msg_send![action, modifierFlags];
        external = hand_off(
            kind,
            target.is_none(),
            same_frame,
            state.allow_links.get(),
            modifiers & OPTION != 0,
        );
        if external {
            let request: Retained<AnyObject> = msg_send![action, request];
            destination = msg_send![&*request, URL];
        }
    });
    decision.call((isize::from(!external),));
    if let Some(url) = destination {
        unsafe {
            let workspace: Retained<AnyObject> = msg_send![class!(NSWorkspace), sharedWorkspace];
            let _: Bool = msg_send![&*workspace, openURL: &*url];
        }
    }
}

extern "C-unwind" fn decide_response(
    delegate: &AnyObject,
    _: Sel,
    _: &AnyObject,
    response: &AnyObject,
    decision: &Decision,
) {
    let show: Bool = unsafe { msg_send![response, canShowMIMEType] };
    if !show.as_bool() {
        let main: Bool = unsafe { msg_send![response, isForMainFrame] };
        if main.as_bool() {
            with_state(delegate, |state| state.change_load(Load::Failed));
        }
    }
    decision.call((isize::from(show.as_bool()),));
}

extern "C-unwind" fn started(
    delegate: &AnyObject,
    _: Sel,
    _: &AnyObject,
    navigation: Option<&AnyObject>,
) {
    with_state(delegate, |state| {
        *state.navigation.borrow_mut() = navigation.and_then(|navigation| unsafe {
            Retained::retain(std::ptr::from_ref(navigation).cast_mut())
        });
        state.change_load(Load::Loading);
    });
}

extern "C-unwind" fn committed(
    delegate: &AnyObject,
    _: Sel,
    _: &AnyObject,
    navigation: Option<&AnyObject>,
) {
    with_state(delegate, |state| {
        if state.active(navigation) {
            state.has_page.set(true);
            state.ctx.request_repaint_of(state.viewport);
        }
    });
}

extern "C-unwind" fn finished(
    delegate: &AnyObject,
    _: Sel,
    _: &AnyObject,
    navigation: Option<&AnyObject>,
) {
    with_state(delegate, |state| {
        if state.active(navigation) {
            state.has_page.set(true);
            state.change_load(Load::Ready);
        }
    });
}

extern "C-unwind" fn failed(
    delegate: &AnyObject,
    _: Sel,
    _: &AnyObject,
    navigation: Option<&AnyObject>,
    error: &AnyObject,
) {
    with_state(delegate, |state| {
        let code: isize = unsafe { msg_send![error, code] };
        let domain: Retained<NSString> = unsafe { msg_send![error, domain] };
        let canceled = match domain.to_string().as_str() {
            "NSURLErrorDomain" => code == -999,
            "WebKitErrorDomain" => code == 102,
            _ => false,
        };
        if !canceled && state.active(navigation) {
            state.change_load(Load::Failed);
        }
    });
}

extern "C-unwind" fn terminated(delegate: &AnyObject, _: Sel, _: &AnyObject) {
    with_state(delegate, |state| {
        state.has_page.set(false);
        state.change_load(Load::Failed);
    });
}

fn delegate_class() -> &'static AnyClass {
    use objc2::runtime::AnyProtocol;
    use std::sync::OnceLock;
    static DELEGATE: OnceLock<&'static AnyClass> = OnceLock::new();
    DELEGATE.get_or_init(|| {
        let mut builder = ClassBuilder::new(c"ScribblerCopyholderWebDelegate", class!(NSObject))
            .expect("unique Copyholder WebKit delegate class");
        if let Some(protocol) = AnyProtocol::get(c"WKNavigationDelegate") {
            builder.add_protocol(protocol);
        }
        // WebKit hands its single-use policy blocks and borrowed navigation objects to the delegate.
        unsafe {
            builder.add_method(
                sel!(webView:decidePolicyForNavigationAction:decisionHandler:),
                decide_action as extern "C-unwind" fn(_, _, _, _, _),
            );
            builder.add_method(
                sel!(webView:decidePolicyForNavigationResponse:decisionHandler:),
                decide_response as extern "C-unwind" fn(_, _, _, _, _),
            );
            builder.add_method(
                sel!(webView:didStartProvisionalNavigation:),
                started as extern "C-unwind" fn(_, _, _, _),
            );
            builder.add_method(
                sel!(webView:didCommitNavigation:),
                committed as extern "C-unwind" fn(_, _, _, _),
            );
            builder.add_method(
                sel!(webView:didFinishNavigation:),
                finished as extern "C-unwind" fn(_, _, _, _),
            );
            builder.add_method(
                sel!(webView:didFailProvisionalNavigation:withError:),
                failed as extern "C-unwind" fn(_, _, _, _, _),
            );
            builder.add_method(
                sel!(webView:didFailNavigation:withError:),
                failed as extern "C-unwind" fn(_, _, _, _, _),
            );
            builder.add_method(
                sel!(webViewWebContentProcessDidTerminate:),
                terminated as extern "C-unwind" fn(_, _, _),
            );
        }
        builder.register()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cwn_t01_webkit_routes_link_and_form_actions() {
        assert!(
            !scribbler::preferences::Preferences::default().allow_limited_copyholder_web_navigation
        );
        for action in [LINK, FORM, RESUBMIT] {
            for (allow_links, option, expected_handoff) in [
                (false, false, true),
                (false, true, false),
                (true, false, false),
                (true, true, true),
            ] {
                assert_eq!(
                    hand_off(action, false, true, allow_links, option),
                    expected_handoff
                );
                assert!(!hand_off(action, false, false, allow_links, option));
                assert_eq!(
                    hand_off(action, true, false, allow_links, option),
                    action == LINK
                );
            }
        }
    }

    #[test]
    fn cwn_t02_webkit_history_reload_and_other_stay_inline() {
        // Back/forward, reload, and other in WKNavigationType.
        for action in [2, 3, -1] {
            for allow_links in [false, true] {
                for option in [false, true] {
                    assert!(!hand_off(action, false, true, allow_links, option));
                    assert!(!hand_off(action, true, false, allow_links, option));
                }
            }
        }
        assert!(
            delegate_class()
                .instance_method(sel!(webView:didStartProvisionalNavigation:))
                .is_some()
        );
        assert!(
            delegate_class()
                .instance_method(sel!(webView:didFinishNavigation:))
                .is_some()
        );
    }
}

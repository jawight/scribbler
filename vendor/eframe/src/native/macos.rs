use egui::Vec2;
use objc2_app_kit::{
    NSApplication, NSFloatingWindowLevel, NSNormalWindowLevel, NSView, NSWindow, NSWindowButton,
    NSWindowCollectionBehavior, NSWindowTabbingMode,
};
use raw_window_handle::{AppKitWindowHandle, RawWindowHandle};

mod zoom;
pub use zoom::{ViewportZoom, macos_perform_viewport_zoom, macos_set_viewport_zoom};

/// Size of the "traffic lights" (red/yellow/green close/minimize/maximize buttons)
/// on the native macOS window.
///
/// This is very useful together with [`egui::ViewportBuilder::with_fullsize_content_view`].
#[derive(Debug)]
pub struct WindowChromeMetrics {
    /// Size of the "traffic lights" (red/yellow/green close/minimize/maximize buttons),
    /// including margins.
    ///
    /// The unit here is in "native scale", which means it needs to be divided by [`egui::Context::zoom_factor`]
    /// to get the size in egui points.
    pub traffic_lights_size: Vec2,
}

impl WindowChromeMetrics {
    /// Get the window chrome metrics for a given window handle.
    pub fn from_window_handle(window_handle: &RawWindowHandle) -> Option<Self> {
        window_chrome_metrics(window_handle)
    }
}

fn window_chrome_metrics(window_handle: &RawWindowHandle) -> Option<WindowChromeMetrics> {
    let RawWindowHandle::AppKit(appkit_handle) = window_handle else {
        return None;
    };

    let ns_view = ns_view_from_handle(appkit_handle)?;
    let ns_window = ns_view.window()?;

    Some(WindowChromeMetrics {
        traffic_lights_size: traffic_lights_metrics(&ns_window)?,
    })
}

fn traffic_lights_metrics(ns_window: &NSWindow) -> Option<Vec2> {
    // Button order is CloseButton, MiniaturizeButton, ZoomButton:
    let close_button = ns_window
        .standardWindowButton(NSWindowButton::CloseButton)?
        .frame();
    let zoom_button = ns_window
        .standardWindowButton(NSWindowButton::ZoomButton)?
        .frame();

    let left_margin = close_button.origin.x;
    let right_margin = left_margin; // for symmetry

    let total_width = zoom_button.origin.x + zoom_button.size.width + right_margin;

    let top_margin = close_button.origin.y;
    let bottom_margin = top_margin; // Usually symmetric
    let total_height = top_margin + close_button.size.height + bottom_margin;

    Some(Vec2::new(total_width as f32, total_height as f32))
}

fn ns_view_from_handle(handle: &AppKitWindowHandle) -> Option<&NSView> {
    let ns_view_ptr = handle.ns_view.as_ptr().cast::<NSView>();

    // Validate the pointer is non-null
    if ns_view_ptr.is_null() {
        None
    } else {
        // SAFETY:
        // - We've verified the pointer is non-null
        // - The pointer comes from the windowing system, so it should be valid
        // - NSView pointers from AppKit are expected to remain valid for the window lifetime
        #[expect(unsafe_code)]
        unsafe {
            ns_view_ptr.as_ref()
        }
    }
}

pub(crate) fn show_without_activation(window: &winit::window::Window) {
    use raw_window_handle::HasWindowHandle as _;

    if let Ok(handle) = window.window_handle()
        && let RawWindowHandle::AppKit(handle) = handle.as_raw()
        && let Some(window) = ns_view_from_handle(&handle).and_then(NSView::window)
    {
        window.orderFront(None);
    }
}

fn window_number_id(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::new(("eframe AppKit window number", viewport))
}

#[cfg(feature = "glow")]
pub(crate) fn record_window_number(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
    window: &winit::window::Window,
) {
    use raw_window_handle::HasWindowHandle as _;

    let number = window.window_handle().ok().and_then(|handle| {
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return None;
        };
        Some(ns_view_from_handle(&handle)?.window()?.windowNumber())
    });
    ctx.data_mut(|data| {
        let id = window_number_id(viewport);
        if let Some(number) = number {
            data.insert_temp(id, number);
        } else {
            data.remove::<isize>(id);
        }
    });
}

/// Return the AppKit window number for the native Glow viewport being drawn.
pub fn macos_window_number(ctx: &egui::Context) -> Option<isize> {
    let id = window_number_id(ctx.viewport_id());
    ctx.data(|data| data.get_temp(id))
}

fn viewport_window(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
) -> Option<objc2::rc::Retained<NSWindow>> {
    let number = ctx.data(|data| data.get_temp::<isize>(window_number_id(viewport)))?;
    window_by_number(number)
}

fn window_by_number(number: isize) -> Option<objc2::rc::Retained<NSWindow>> {
    let main_thread = objc2::MainThreadMarker::new()?;
    NSApplication::sharedApplication(main_thread).windowWithWindowNumber(number)
}

/// Give a native viewport a tabbing identity without joining a group.
pub fn macos_set_viewport_tab_identity(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
    identity: &str,
) -> bool {
    let Some(window) = viewport_window(ctx, viewport) else {
        return false;
    };
    let identity = objc2_foundation::NSString::from_str(identity);
    window.setTabbingIdentifier(&identity);
    window.setTabbingMode(NSWindowTabbingMode::Automatic);
    true
}

/// Return whether the native Glow viewport reports tab membership.
pub fn macos_viewport_is_tabbed(ctx: &egui::Context, viewport: egui::ViewportId) -> bool {
    viewport_window(ctx, viewport)
        .and_then(|window| window.tabbedWindows())
        .is_some_and(|windows| !windows.is_empty())
}

/// Ordered native tab membership and selected window.
pub struct ViewportTabGroup {
    /// Window numbers in tab order.
    pub windows: Vec<isize>,
    /// Window number of the selected tab.
    pub selected: Option<isize>,
}

/// Read the native tab group containing the given window number.
pub fn macos_window_tab_group(window: isize) -> Option<ViewportTabGroup> {
    let group = window_by_number(window)?.tabGroup()?;
    let windows = group
        .windows()
        .iter()
        .map(|window| window.windowNumber())
        .collect();
    let selected = group.selectedWindow().map(|window| window.windowNumber());
    Some(ViewportTabGroup { windows, selected })
}

/// Restore tab order around an available anchor and expose native tab controls.
pub fn macos_restore_viewport_tabs(
    ctx: &egui::Context,
    anchor: egui::ViewportId,
    before: &[egui::ViewportId],
    after: &[egui::ViewportId],
) {
    let Some(anchor) = viewport_window(ctx, anchor) else {
        return;
    };
    let Some(group) = anchor.tabGroup() else {
        return;
    };
    for window in before.iter().filter_map(|id| viewport_window(ctx, *id)) {
        let windows = group.windows();
        if !windows.iter().any(|member| member == window)
            && let Some(index) = windows.iter().position(|member| member == anchor)
        {
            group.insertWindow_atIndex(&window, index as isize);
        }
    }
    for window in after.iter().filter_map(|id| viewport_window(ctx, *id)) {
        if !group.windows().iter().any(|member| member == window) {
            group.addWindow(&window);
        }
    }
    if group.windows().len() >= 2 {
        group.setSelectedWindow(Some(&anchor));
        if !group.isTabBarVisible() {
            anchor.toggleTabBar(None);
        }
    }
}

/// AppKit actions available from the viewport's Window menu.
#[derive(Clone, Copy)]
pub enum ViewportTabAction {
    /// Merge compatible windows into tabs.
    MergeAllWindows,
    /// Detach the selected tab.
    MoveTabToNewWindow,
    /// Reveal the tab bar.
    ShowTabBar,
}

impl ViewportTabAction {
    /// Invoke the native command on the active viewport.
    pub fn perform(self, ctx: &egui::Context, viewport: egui::ViewportId) {
        let Some(window) = viewport_window(ctx, viewport) else {
            return;
        };
        match self {
            Self::MergeAllWindows => window.mergeAllWindows(None),
            Self::MoveTabToNewWindow => window.moveTabToNewWindow(None),
            Self::ShowTabBar => {
                if window
                    .tabGroup()
                    .is_some_and(|group| !group.isTabBarVisible())
                {
                    window.toggleTabBar(None);
                }
            }
        }
    }
}

/// Apply floating panel behavior to a native Glow viewport without activating the window.
pub fn macos_set_viewport_floating(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
    floating: bool,
) {
    let Some(window) = viewport_window(ctx, viewport) else {
        return;
    };
    let level = if floating {
        NSFloatingWindowLevel
    } else {
        NSNormalWindowLevel
    };
    if window.level() != level {
        window.setLevel(level);
    }
    if window.hidesOnDeactivate() != floating {
        window.setHidesOnDeactivate(floating);
    }
    let behavior = window.collectionBehavior();
    let mut desired = behavior;
    desired.remove(
        NSWindowCollectionBehavior::FullScreenPrimary | NSWindowCollectionBehavior::FullScreenNone,
    );
    desired.insert(NSWindowCollectionBehavior::FullScreenAuxiliary);
    if behavior != desired {
        window.setCollectionBehavior(desired);
    }
}

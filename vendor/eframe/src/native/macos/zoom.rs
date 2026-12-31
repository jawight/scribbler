use objc2::{ClassType as _, ffi, rc::Weak, runtime::AnyObject, sel};
use objc2_app_kit::NSWindow;
use objc2_foundation::{NSObject, NSPoint, NSRect, NSSize};

use super::viewport_window;

/// Resource-specific standard frame measurements in AppKit points.
#[derive(Clone, Copy)]
pub enum ViewportZoom {
    /// Scaled image width, scaled image height, and scroll area height.
    Image {
        /// Scaled image width.
        width: f64,
        /// Scaled image height.
        height: f64,
        /// Height available in the scroll area.
        scroll_height: f64,
    },
    /// Width of the scaled document, including its vertical scroller when present.
    DocumentWidth(f64),
}

struct WindowZoom {
    window: Weak<NSWindow>,
    request: Option<ViewportZoom>,
}

thread_local! {
    static WINDOWS: std::cell::RefCell<Vec<WindowZoom>> = const { std::cell::RefCell::new(Vec::new()) };
}

objc2::define_class!(
    #[unsafe(super(NSObject))]
    #[name = "EframeGlowViewportZoom"]
    struct ZoomDelegateMethod;

    impl ZoomDelegateMethod {
        #[unsafe(method(windowWillUseStandardFrame:defaultFrame:))]
        fn standard_frame(&self, window: &NSWindow, standard: NSRect) -> NSRect {
            let request = WINDOWS.with_borrow(|windows| {
                windows.iter().find_map(|entry| {
                    entry.window.load().filter(|candidate| &**candidate == window)?;
                    entry.request
                })
            });
            let Some(screen) = window.screen() else {
                return standard;
            };
            let minimum = window
                .frameRectForContentRect(NSRect::new(NSPoint::new(0.0, 0.0), window.contentMinSize()))
                .size;
            zoom_frame(request, window.frame(), standard, screen.visibleFrame(), minimum)
        }
    }
);

fn zoom_frame(
    request: Option<ViewportZoom>,
    current: NSRect,
    mut standard: NSRect,
    visible: NSRect,
    minimum: NSSize,
) -> NSRect {
    match request {
        Some(ViewportZoom::Image {
            width,
            height,
            scroll_height,
        }) => {
            let (width, height) = if width < 1.0 {
                (current.size.width, current.size.height)
            } else {
                (width, height)
            };
            let width = width.max(minimum.width).min(visible.size.width);
            let height = (height + current.size.height - scroll_height)
                .max(minimum.height)
                .min(visible.size.height);
            let visible_right = visible.origin.x + visible.size.width;
            let visible_top = visible.origin.y + visible.size.height;
            let top = current.origin.y + current.size.height;
            standard.origin.x = current
                .origin
                .x
                .clamp(visible.origin.x, visible_right - width);
            standard.origin.y = (top - height).clamp(visible.origin.y, visible_top - height);
            standard.size.width = width;
            standard.size.height = height;
        }
        Some(ViewportZoom::DocumentWidth(width)) if width > 0.0 => {
            let width = width.max(minimum.width);
            if width < standard.size.width {
                standard.origin.x = current.origin.x;
                standard.size.width = width;
            }
        }
        _ => {}
    }
    standard
}

/// Provide updated resource measurements for native window Zoom.
pub fn macos_set_viewport_zoom(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
    request: Option<ViewportZoom>,
) {
    let Some(window) = viewport_window(ctx, viewport) else {
        return;
    };
    let first = WINDOWS.with_borrow_mut(|windows| {
        windows.retain(|entry| entry.window.load().is_some());
        if let Some(entry) = windows.iter_mut().find(|entry| {
            entry
                .window
                .load()
                .is_some_and(|candidate| candidate == window)
        }) {
            entry.request = request;
            return false;
        }
        windows.push(WindowZoom {
            window: Weak::new(&window),
            request,
        });
        true
    });
    if !first {
        return;
    }

    let Some(delegate) = window.delegate() else {
        return;
    };
    let object: &AnyObject = (*delegate).as_ref();
    let delegate_class = object.class();
    let selector = sel!(windowWillUseStandardFrame:defaultFrame:);
    static INSTALLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let installed = *INSTALLED.get_or_init(|| {
        if delegate_class.instance_method(selector).is_some() {
            return false;
        }
        let Some(method) = ZoomDelegateMethod::class().instance_method(selector) else {
            return false;
        };
        // Reuse the method's documented Objective-C ABI. The implementation
        // depends only on its window argument and never accesses the receiver.
        #[expect(unsafe_code)]
        unsafe {
            let Some(implementation) = ffi::method_getImplementation(method) else {
                return false;
            };
            ffi::class_addMethod(
                std::ptr::from_ref(delegate_class).cast_mut(),
                selector,
                implementation,
                ffi::method_getTypeEncoding(method),
            )
            .as_bool()
        }
    });
    if installed {
        // Refresh AppKit's cached capabilities with the same winit delegate.
        window.setDelegate(None);
        window.setDelegate(Some(&delegate));
    }
}

/// Run AppKit's native Zoom command for this viewport.
pub fn macos_perform_viewport_zoom(ctx: &egui::Context, viewport: egui::ViewportId) {
    if let Some(window) = viewport_window(ctx, viewport) {
        window.performZoom(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_MINIMUM: NSSize = NSSize::new(0.0, 0.0);

    fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
        NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
    }

    #[test]
    fn image_preserves_top_and_left_when_the_fit_is_inside_the_screen() {
        let current = rect(220.0, 300.0, 500.0, 450.0);
        let visible = rect(120.0, 200.0, 900.0, 800.0);
        let image = ViewportZoom::Image {
            width: 400.0,
            height: 250.0,
            scroll_height: 395.0,
        };
        assert_eq!(
            zoom_frame(Some(image), current, visible, visible, NO_MINIMUM),
            rect(220.0, 445.0, 400.0, 305.0),
        );
    }

    #[test]
    fn image_is_capped_at_display_bounds_and_sub_point_width_uses_panel_dimensions() {
        let current = rect(-100.0, 790.0, 500.0, 200.0);
        let visible = rect(120.0, 200.0, 900.0, 800.0);
        let image = ViewportZoom::Image {
            width: 1500.0,
            height: 920.0,
            scroll_height: 150.0,
        };
        assert_eq!(
            zoom_frame(Some(image), current, visible, visible, NO_MINIMUM),
            visible
        );
        let tiny = ViewportZoom::Image {
            width: 0.5,
            height: 26.0,
            scroll_height: 150.0,
        };
        assert_eq!(
            zoom_frame(Some(tiny), current, visible, visible, NO_MINIMUM),
            rect(120.0, 740.0, 500.0, 250.0),
        );
    }

    #[test]
    fn small_image_respects_native_minimum_before_clamping_position() {
        let visible = rect(0.0, 25.0, 1200.0, 700.0);
        let current = rect(950.0, 200.0, 500.0, 400.0);
        let image = ViewportZoom::Image {
            width: 96.0,
            height: 64.0,
            scroll_height: 290.0,
        };
        assert_eq!(
            zoom_frame(
                Some(image),
                current,
                visible,
                visible,
                NSSize::new(440.0, 328.0)
            ),
            rect(760.0, 272.0, 440.0, 328.0),
        );
    }

    #[test]
    fn document_zoom_narrows_only_the_standard_width_and_keeps_its_bottom() {
        let current = rect(470.0, 380.0, 440.0, 300.0);
        let standard = rect(30.0, 72.0, 1000.0, 780.0);
        assert_eq!(
            zoom_frame(
                Some(ViewportZoom::DocumentWidth(640.0)),
                current,
                standard,
                standard,
                NO_MINIMUM
            ),
            rect(470.0, 72.0, 640.0, 780.0),
        );
        for request in [
            None,
            Some(ViewportZoom::DocumentWidth(1000.0)),
            Some(ViewportZoom::DocumentWidth(0.0)),
        ] {
            assert_eq!(
                zoom_frame(request, current, standard, standard, NO_MINIMUM),
                standard
            );
        }
    }
}

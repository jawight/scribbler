use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use eframe::egui;
use scribbler::preferences::Preferences;

fn minutes_input(text: &str) -> Option<f64> {
    text.trim().parse::<u32>().ok().map(f64::from)
}

pub(crate) fn settings(ui: &mut egui::Ui, preferences: &mut Preferences) -> bool {
    ui.horizontal(|ui| {
        let toggle = ui.checkbox(&mut preferences.automatic_quit, "Quit after inactivity");
        let interval = ui.add_enabled(
            preferences.automatic_quit,
            egui::DragValue::new(&mut preferences.automatic_quit_minutes)
                .range(1..=u32::MAX)
                .custom_parser(minutes_input)
                .update_while_editing(false)
                .suffix(" minutes"),
        );
        toggle.changed() || interval.changed()
    })
    .inner
}

#[derive(Default)]
pub(super) struct IdleTimer {
    minutes: Option<u32>,
    last_activity: Rc<Cell<Option<Instant>>>,
    pointer_down: bool,
    #[cfg(target_os = "macos")]
    monitor: Option<NativeMonitor>,
}

impl IdleTimer {
    pub(super) fn remaining(
        &mut self,
        preferences: &Preferences,
        now: Instant,
    ) -> Option<Duration> {
        let minutes = preferences
            .automatic_quit
            .then(|| preferences.automatic_quit_minutes.max(1));
        if self.minutes != minutes {
            #[cfg(target_os = "macos")]
            if self.minutes.is_some() != minutes.is_some() {
                self.monitor = minutes.map(|_| NativeMonitor::install(self.last_activity.clone()));
            }
            self.minutes = minutes;
            self.record_activity(now);
        }
        let timeout = Duration::from_secs(u64::from(minutes?) * 60);
        let last_activity = self.last_activity.get().unwrap_or(now);
        Some(timeout.saturating_sub(now.saturating_duration_since(last_activity)))
    }

    pub(super) fn record_activity(&self, now: Instant) {
        self.last_activity.set(Some(now));
    }

    pub(super) fn observe_input(&mut self, events: &[egui::Event]) {
        #[cfg(target_os = "macos")]
        if self
            .monitor
            .as_ref()
            .is_some_and(|monitor| monitor.0.is_some())
        {
            return;
        }
        self.observe_input_at(events, Instant::now());
    }

    fn observe_input_at(&mut self, events: &[egui::Event], now: Instant) {
        for event in events {
            if self.qualifies(event) {
                self.record_activity(now);
            }
        }
    }

    fn qualifies(&mut self, event: &egui::Event) -> bool {
        match event {
            egui::Event::PointerButton { pressed, .. } => {
                self.pointer_down = *pressed;
                true
            }
            egui::Event::PointerMoved(_) => self.pointer_down,
            egui::Event::PointerGone | egui::Event::WindowFocused(false) => {
                self.pointer_down = false;
                false
            }
            egui::Event::Copy
            | egui::Event::Cut
            | egui::Event::Paste(_)
            | egui::Event::Text(_)
            | egui::Event::Key { .. }
            | egui::Event::MouseWheel { .. }
            | egui::Event::Touch { .. }
            | egui::Event::Zoom(_)
            | egui::Event::Rotate(_)
            | egui::Event::Ime(egui::ImeEvent::Preedit(_) | egui::ImeEvent::Commit(_)) => true,
            _ => false,
        }
    }
}

#[cfg(target_os = "macos")]
struct NativeMonitor(Option<objc2::rc::Retained<objc2::runtime::AnyObject>>);

#[cfg(target_os = "macos")]
impl NativeMonitor {
    fn install(last_activity: Rc<Cell<Option<Instant>>>) -> Self {
        use objc2_app_kit::{NSEvent, NSEventMask, NSEventSubtype, NSEventType};

        if objc2::MainThreadMarker::new().is_none() {
            return Self(None);
        }

        // Observe application input before AppKit dispatches it, including native
        // panels and immediate egui viewports. Return each event unchanged.
        let mask = NSEventMask::LeftMouseDown
            | NSEventMask::LeftMouseUp
            | NSEventMask::RightMouseDown
            | NSEventMask::RightMouseUp
            | NSEventMask::OtherMouseDown
            | NSEventMask::OtherMouseUp
            | NSEventMask::LeftMouseDragged
            | NSEventMask::RightMouseDragged
            | NSEventMask::OtherMouseDragged
            | NSEventMask::KeyDown
            | NSEventMask::KeyUp
            | NSEventMask::ScrollWheel
            | NSEventMask::TabletPoint
            | NSEventMask::TabletProximity
            | NSEventMask::Gesture
            | NSEventMask::Magnify
            | NSEventMask::Swipe
            | NSEventMask::Rotate
            | NSEventMask::BeginGesture
            | NSEventMask::EndGesture
            | NSEventMask::SmartMagnify
            | NSEventMask::Pressure
            | NSEventMask::DirectTouch
            | NSEventMask::MouseMoved;
        let handler = block2::RcBlock::new(move |event: std::ptr::NonNull<NSEvent>| {
            // AppKit can attach tablet data to a mouse-move event.
            let input = unsafe { event.as_ref() };
            if input.r#type() != NSEventType::MouseMoved
                || input.subtype() == NSEventSubtype::TabletPoint
            {
                last_activity.set(Some(Instant::now()));
            }
            event.as_ptr()
        });
        // The block returns the original valid NSEvent pointer.
        Self(unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &handler) })
    }
}

#[cfg(target_os = "macos")]
impl Drop for NativeMonitor {
    fn drop(&mut self) {
        if let Some(monitor) = &self.0 {
            // This token came from addLocalMonitorForEventsMatchingMask.
            unsafe { objc2_app_kit::NSEvent::removeMonitor(monitor) };
        }
    }
}

#[cfg(test)]
mod tests;

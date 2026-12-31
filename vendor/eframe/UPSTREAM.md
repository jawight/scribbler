# eframe 0.34.3

This directory contains the crate manifest, source, and assets from
[eframe 0.34.3 on crates.io](https://crates.io/crates/eframe/0.34.3).
The MIT and Apache 2.0 licenses come from the
[upstream publication commit](https://github.com/emilk/egui/tree/65cb282a198d2dd72b6ca2346cc73eba45b7a830).

The local change in `src/native/glow_integration.rs` attaches AccessKit to
each native Glow viewport before its window is shown.

The macOS Glow integration also records the actual AppKit window number for
each viewport before drawing its UI. Scribbler uses it to route native mouse
hits to the owning project window when windows overlap.

Scribbler also uses the AppKit window number to detect tab groups and configure
reference panel levels, hiding on deactivation, and fullscreen auxiliary behavior.

The macOS Glow context switch rebinds the drawable when AppKit detaches the
current view during a fullscreen transition.

Glow keeps declaring immediate child windows when macOS temporarily occludes
their parent, preserving those windows during fullscreen transitions.

The macOS Glow integration supplies resource-specific standard frames to AppKit
for the native Zoom action on configured reference panels.

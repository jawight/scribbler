# epaint 0.34.3

This directory contains the manifest, source, and benchmark from
[epaint 0.34.3 on crates.io](https://crates.io/crates/epaint/0.34.3).
The MIT and Apache 2.0 licenses come from the
[upstream publication commit](https://github.com/emilk/egui/tree/65cb282a198d2dd72b6ca2346cc73eba45b7a830).

The local changes add opt-in paragraph and inline direction metadata,
Unicode bidi resolution, mirrored glyphs, and visual row positions shared by
paint, hit testing, caret movement, and selection. Glyph storage remains in
logical order. This uses epaint's per-character rasterizer and does not
introduce a shaping engine for contextual glyph substitution.

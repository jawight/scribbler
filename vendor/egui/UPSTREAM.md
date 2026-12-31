# egui 0.34.3

This directory contains the manifest and source from
[egui 0.34.3 on crates.io](https://crates.io/crates/egui/0.34.3).
The MIT and Apache 2.0 licenses come from the
[upstream publication commit](https://github.com/emilk/egui/tree/65cb282a198d2dd72b6ca2346cc73eba45b7a830).

Local changes use the epaint visual row map for selection painting, cursor
collapse, and accessible directional text runs. Editable text and selection
ranges remain in logical manuscript order.

AccessKit tree updates fall back to the root when pending keyboard focus
references a widget that has not rendered in the current pass.

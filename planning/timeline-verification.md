# Timeline milestone verification

Implementation and tests ran in the isolated timeline worktree. Reproduce the automated checks with `cargo test --locked --bin scribbler planning_view::tests`.

| Case | Result |
| --- | --- |
| T1 | Verified custom heading labels, chapter and plotline order, card identity and undo. |
| T2 | Verified moves across both axes, insertion at a stack position, invalid-target safety, and the first-card movement boundary. A headless egui test sends keyboard events to a focused scene and pointer events to drag a card into another stack. Orientation and zoom use the same scene data and still need native UI verification. |
| T3 | Verified union filtering by color and attribute, blank matching, paragraph value persistence, scene deletion and undo. |
| T4 | Verified planning-only creation and later manuscript association, rename and temporary Trash handling, exact plain-text Compile equality after moving the linked card, and the intended manuscript edit after save, backup and reopen. |
| Release recovery | Verified canceled save leaves a dirty project, failing a save to a missing directory preserves the prior version and live edits, and retry to the original path persists edits. |

All seven focused tests passed. Native signed build, UI acceptance, and packaging checks belong to the integrated release gate.

## Timeline controls and dialog sizing

Run `cargo test --locked --bin scribbler planning_view`. All 25 planning tests passed after the update.

- Insert a column or plotline between existing headings, then append one with the labeled end control. Existing cards retain their heading IDs. Undo uses planning history.
- Move the pointer over a scene-add slot and then away. The control appears and disappears without moving the slot. Keyboard focus also reveals it.
- Place one teal card beside a stack with two teal cards and one rose card. Expect two connectors to the teal cards. Connections stay within the same plotline and stop at empty headings.
- Open a planning dialog on a large viewport, then reduce the viewport until the form no longer fits. The automated sizing test checks that the dialog grows past the former height limit and caps both dimensions at 90% of the viewport. Native macOS verification for this update is pending.

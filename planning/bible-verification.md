# Story bible verification

Reproduce the focused checks with `cargo test --locked --bin scribbler planning_view::`. The story bible has its own page in Story Plan, including in projects without a timeline. Select Characters, Places, Notes or Tags to create or browse records. Use Categories and Fields to add shared categories or definitions for the current record type.

| Case | Evidence |
| --- | --- |
| B1 | The fixture creates characters Mira and Penn, place Cold Quay, note Bell code and tag Witness. It assigns categories to Mira and Witness, tags Penn, and adds a third character to test exclusion. It sorts by Watch in both directions and checks the union of category and tag filters. A real project save and reopen preserve field definitions, text, paragraph line breaks, checkbox, date, list choice, image bytes and underlying record order. |
| B2 | The fixture links all four record types to Ash, creates a duplicate character name and renames the original and the other linked records. Headless egui clicks navigate from Ash to the original character by ID and back to Ash. A canceled delete preserves the saved state. Confirmed deletion detaches only that character, preserving the other links, namesake, Binder and manuscript target. Undo restores the record with the same identifier and links. Both outcomes survive reopening, and redo restores the deletion. |
| Project validation | Malformed date values and dangling story-bible scene references fail validation. Card manuscript links and missing Binder images can remain unavailable for later relinking. |

## Manual acceptance in the signed app

1. In a disposable project, use **Story Plan**, **Story Bible**, and **Categories and Fields…** to create Crew, Watch (Text) and Oath (Paragraph). Save the fields. Add Mira with category Crew, Watch Z and a two-line Oath. Embed a PNG or JPEG. Add Penn with Watch A and tag him Witness. Sort by Watch in both directions and filter by Crew plus Witness.
2. On Timeline, edit Ash and use **Story Bible Links** to link Mira, Cold Quay, Bell code and Witness. Save the scene, select its card and click Mira. Rename her and return to Ash from the record. Confirm the new name and original link.
3. Cancel **Delete Record…** once, then confirm it. Check that Ash and the three other links remain. Undo, save, back up and reopen. Check the restored character link, image and typed fields. Repeat the cross-book check when series planning is integrated.

The automated tests exercise the UI with headless egui events and use real project writes. Native file chooser and signed-app checks remain part of integrated acceptance.

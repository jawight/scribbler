# Maps implementation plan

Add Maps after Story Reference in the planning toolbar and a collapsible Maps section in the Binder. Authors can import an image, place labeled pins, and link each pin to documents, images, and interactive submaps. Every saved pin also appears in Story Reference → Places.

## Project model and authoring

- Add a default-empty `Project.maps` collection. Each map stores a UUID, title, Binder background image UUID, ordered pins, and a placement-review flag. Each pin stores a UUID, standalone label, image-relative position, optional Place UUID, and ordered content links. Each content link has its own UUID and a typed document, image, or map target. Store maps as a flat graph so submaps can be shared and references can form cycles.
- A pin can associate with zero or one Place. Multiple pins can share a Place across maps. The association is separate from the content list and its count. Prevent duplicate typed targets within a pin in both the picker and model validation. Different pins can link to the same target. Older projects open with an empty Maps collection.
- Import PNG and JPEG backgrounds as managed Binder images under Research, or choose an existing managed Binder image. Use the existing bounded image read and validation. Stage the image and map together. Cancelling leaves no image or map from the draft import.
- In edit mode, let authors add, move, rename, and remove pins. Let them add, reorder, relink, and remove content. Authors can select existing targets, create a Research document, import an image, or create a submap from an image. Removing a content link preserves its target. Keep missing, trashed, or unreadable targets visible and repairable. Restoring a trashed target makes its UUID link usable again.
- Store coordinates as integers from `0` to `10_000` on each axis, measured from the image’s top-left. Use the rendered image rectangle for placement, drawing, and hit testing after fit, zoom, and pan. Ignore letterbox clicks and distinguish panning from placement. Use a bounded texture suitable for reading map labels and provide a pin list that works with overlapping pins or an unavailable background.
- Route committed changes through workspace dirty tracking and the existing atomic project writer. Group compound edits into single undo steps. Keep editor state separate from project data. [Project persistence](../src/project.rs) · [Image validation](../src/rich_text.rs) · [Existing image viewer](../src/media_view.rs)

### Background replacement

Warn before applying a replacement from Maps, Research, or an external-editor return. When the image backs multiple maps, identify the affected maps. Accept an edited version of the same image, including one with unchanged dimensions. Preserve pin IDs, positions, labels, associations, and ordered content. Mark every affected map as needing placement review and persist that flag. Authors can adjust pins or check existing placements, then explicitly mark review complete. A later replacement flags the maps again.

## Opening pins, Binder navigation, and Back

| Counted content | Map activation | Binder row |
| --- | --- | --- |
| None | Select the pin and show its empty state. | A pin row that opens its owning map and selects the pin. |
| One item | Open the item directly. | A single pin row with the target’s type that opens the item directly. |
| Multiple items | Show the ordered list in a side panel on wide screens and a sheet or stacked view on narrow screens. | An expandable pin folder with ordered target rows. |

Documents open directly in the active editor pane. Image rows show individual thumbnails and open each image individually. Submap links open the interactive map. An unavailable sole item shows its status at the pin. An unavailable item in a multi-item list leaves its siblings usable.

Project Binder rows from map, pin, and link IDs, following Timeline’s projected Binder section. Show every map once in the Maps section and every pin beneath its map. Use leaf rows for submap references so the Binder stays finite. Direct map selection from the Binder or picker shares an open action and starts a fresh trail when switching maps. [Timeline Binder projection](../src/planning_binder.rs) · [Planning toolbar](../src/planning_view/workspace.rs) · [Reference rendering](../src/reference_panels.rs)

When opening a linked image or submap, record the source map, pin, viewport, and originating row. Opening an image or submap from the Binder establishes its owning map as the return location even when another map was active. Back restores the viewport and pin, then focuses the originating pin or item row. If only that row is unavailable, focus the surviving pin. If the **source pin or map was deleted**, open the picker directly and explain why, even when an earlier map in the trail survives.

Remember the active map in local project session state. Reopening restores that map with a fresh Back trail. A deleted remembered map opens the picker. A map with an unavailable background opens with its pin list. Projects without a saved Maps session keep their usual startup view.

## Story Reference → Places

- Show full Place records and map-derived pin rows in the same view. Group all pins, including unassociated pins, under collapsible map headings. Selecting a pin row shows its details in Places. **Show on Map** opens the owning map and focuses the pin without activating it. **Open Place** opens the full record when associated.
- Offer an existing Place picker and explicit creation of a new Place. Prefill a new Place’s name from the pin’s current label and let the author edit it. When linking or reassociating changes the displayed pin name, preview the result before committing. The association edit is undoable and needs no separate confirmation dialog.
- A linked pin displays the Place name. Renaming either the linked pin or the Place updates the shared name and every associated pin across maps. Make the shared effect clear before committing. An unlinked pin has an independently editable label.
- Explicit unlinking preserves the last displayed Place name as the pin’s standalone label. Place deletion detaches every associated pin with that same fallback label and preserves its identity, position, and content. Undo restores the Place and all its associations together. Deleting a pin or map preserves associated Places and their other uses, even when no pins remain associated.
- Search displayed pin labels and map names. A label match shows the pin in its map group. A map-name match qualifies all its pins for search. Intersect search with active Place metadata filters. Linked pins pass through their Place’s metadata and unlinked pins are hidden while such filters are active. Clearing filters restores unlinked pins subject to search. Keep existing full Place-record search and filters.
- Timeline continues to select full Place records. Several pins sharing a Place still yield one Place option. Individual pins are never Timeline locations. [Story Reference model](../src/planning/bible.rs) · [Places UI and Timeline selector](../src/planning_view/bible.rs)

## Import, merge, and export

### Import Only

Extend the staged Binder import to carry Maps. Allocate fresh IDs and remap copied Binder targets, submap links, and Place associations. Copy each referenced source Place and Tag once per import. Preserve shared pin associations and create independent copies even when destination Places or Tags have the same names.

- Carry Place and Tag details and the dependencies needed for filtering and for interpreting custom answers. Reuse categories or fields only when name and applicable type, settings, and options are equivalent. Compare definitions independently of their IDs. Otherwise preserve the destination definition, create a uniquely named imported one, remap answers and list choices, and report the collision.
- Remap a Binder-backed image to its usable imported item. If there is no usable copied target, embed readable source bytes. If bytes are unavailable, keep a labeled placeholder and report the affected image and record.
- Leave the source Series and Timelines out of Import Only. Preserve book associations only where a destination book can be reliably identified. Never guess from its title. Omit and report unmappable associations.
- Keep repairable missing content targets visible. Report omissions, placeholders, and renamed definitions with the affected records. Stop before applying if a required Place association cannot be preserved or staged data fails validation. [Binder import](../src/project.rs) · [Metadata definitions](../src/metadata.rs) · [Binder image remapping](../src/rich_text.rs)

### Related-project merge and incoming Handoff

Stage Binder changes, Maps, and linked Places with their dependencies. Match corresponding records by stable ID. Show local and incoming values for divergent edits, including pin moves, content ordering, Place reassociation, and shared Place edits. Require a choice before applying each conflict. Preserve and flag ambiguous missing records. Mere absence is insufficient evidence of deletion. Review verified delete-versus-edit conflicts. When a resolution accepts Place deletion, apply the same detach-and-preserve-label behavior as local deletion.

Validate the complete staged result and recheck destination revisions before publishing. Recognize Maps-only and Place-only changes as real merge results even when no Binder collection is produced. Apply the same safeguards to incoming Portable Copy review. [Related merge](../src/project/merge.rs) · [Merge completion](../src/project_import.rs) · [Handoff reconciliation](../src/handoff_reconciliation.rs)

### Native copies and scoped exports

Save As, backup, and Portable Copy preserve Maps, pins, Places, IDs, associations, managed assets, and placement-review flags. Portable Copy retains existing external-media checks. Project templates carry authored maps and their dependencies under the new project identity, with no inherited Maps session. Keep Compile, document exports, OPML, Outliner, and Copy to Project within their existing content scope. Copying a Binder image alone does not transfer its interactive map. Use native project flows for Maps round trips. [Portable Copy](../src/handoff.rs) · [Project templates](../src/project_creation/management.rs) · [Binder item copy](../src/project_copy.rs)

## Implementation order

1. Define the project model, validation, undoable authoring commands, and shared Place lifecycle edits.
2. Integrate the canvas and reference viewers with shared activation and Back handling. Add last-map restoration and image-replacement review across entry points.
3. Add the Binder projection and Places grouping, selection, search, and filtering. Preserve the existing Timeline selector.
4. Extend native transfer and review paths, then verify the complete workflow with disposable projects.

Provide keyboard paths for placement, ordering, activation, and Back. Expose accessible names, target types, availability, and visible focus. Route new app-owned strings through the interface language catalog. Verify VoiceOver and narrow-window behavior.

## Verification outline

| Area | Acceptance cases |
| --- | --- |
| Authoring and recovery | Import or cancel a map and its image. Retry a failed save without duplicates. Reject repeated targets within one pin, allow sharing across pins, and reject malformed imports before applying. Verify ordered edits and undo. |
| Geometry and replacement | Verify alignment after resize, zoom, and pan. Replace a background through each entry point with an edited image that moves a landmark. Confirm the warning, preserved pins and links, review persistence, readjustment, and explicit completion. Replace again to verify the reminder returns. |
| Activation, Binder, and Back | Cover empty pins, sole documents, images and submaps, and multiple interleaved items with individual thumbnails. Verify documents open in the editor from both sole-item pins and multi-item lists. Check role changes as content is added or removed. Exercise shared maps and cycles, nested Back and focus, picker fallback with an explanation for both deleted source pins and maps, and last-map restoration. |
| Places and Timeline | Check linked and unlinked pin visibility, collapse and expand, details and navigation actions, search and metadata filters, and full Place behavior. Verify a Place association alone and with one document, name preview and prefill, both shared rename routes, reassociation, explicit unlinking, Place deletion with undo, and pin or map deletion preserving Places. Save and reopen. Confirm Timeline offers Place records once and no pin targets. |
| Import Only | Import shared Places and Tags into a project with same-name records, equivalent definitions, and conflicting definitions. Check sharing, separate identities, remapped answers, filtering, reported renames, image fallback cases, and book omissions. Confirm the destination Series and Timelines stay intact. |
| Merge and native copies | Review divergent pin positions, ordering and shared Place edits, ambiguous absence, and verified deletion conflicts. Check cancel, stale destinations, and Maps-only changes. Reopen Save As, backup recovery, Portable Copy, and a project created from an exported template. Verify IDs and links resolve as intended. |
| Existing workflows and accessibility | Compare Draft order and Compile output in a disposable project. Exercise keyboard-only authoring and navigation, VoiceOver, and narrow and wide workspace layouts. |

## Open decisions

No blocking product decision remains within the agreed scope. Control placement, icons, panel and sheet layout, conflict-review presentation, and exact warning wording are design details. Record-level deletion evidence, remapping, and atomic publication are engineering details governed by the behaviors above.

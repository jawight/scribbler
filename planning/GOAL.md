# Scribbler story-planning workspace

Build an original story-planning workspace in Scribbler. Reference Plottr’s public documentation, demos, and observable behavior in `/Applications/Plottr.app`. Keep Scribbler’s interface visually distinct. Use original template text and artwork.

## Research and acceptance

Start with two disposable Plottr projects. Create a novel with overlapping plotlines and stacked scenes, and a two-book series with recurring characters and a series arc. Record what changes after drag, edit, filter, undo, delete, save, reopen, and export. Resolve material ambiguities through targeted tests. Turn findings into behavior-only specs with reproducible acceptance cases. Track this work separately from the existing Scrivener parity backlog.

## Implementation order

1. **Timeline and scene cards.** Support custom chapter, episode, or beat structure, plotlines, scene stacks, scene attributes, colors, drag-and-drop, keyboard movement, timeline orientation, zoom, and filters. Let planning-only cards link to existing Binder documents later. Preserve Binder order and manuscript Compile output when timeline order changes.
2. **Generated outlines.** Generate and export an outline from the timeline. Navigate back to cards and linked manuscripts. Verify how outline edits map to scene data before implementing write-back.
3. **Story bible.** Add characters, places, notes, tags, categories, images, and typed custom fields. Support sorting, filtering, and scene links. Preserve links across renames and define deletion behavior.
4. **Templates.** Support creating, saving, and applying reusable plot, scene, and character templates. Ship a small original starter set. Verify application to existing plans, undo, and persistence.
5. **Series planning.** Add per-book and series timelines, shared story-bible records, book covers and details, and outline export at both levels. Verify cross-book links and book-specific scope.

Reconcile specs against existing Scribbler behavior before editing. Reuse project, Binder, metadata, image, export, and project-safety code where it fits. Give each builder exclusive feature ownership in an isolated Git worktree. Review and integrate each batch, run acceptance cases, and record evidence. Add new interface strings in English and preserve existing French.

## First release gate

In the signed macOS build, create a timeline, move and stack scenes, link a scene to a Binder document, edit and save the manuscript, back up and reopen the project, export the outline, and Compile. Verify planning data persists and manuscript order and Compile output are preserved. Cover cancellation and failed-save retry using disposable projects. Preserve tester builds. Reuse the established smoke app name, bundle identifier, signing identity, installation path, and TextEdit export filename across rebuilds.

## Completion

All five milestones meet their reviewed acceptance cases or have been explicitly deferred by the user. Integrated Rust and packaging checks pass. A signed macOS release passes the planning and writing smoke test.

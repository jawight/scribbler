# Story template verification

Open **Story Plan → Templates**. Choose a starter or open a saved `.scribbler-template` file, then review and confirm the application. Save a custom template with **Save Template…**. Choose the current plot, the current timeline’s scene field definitions, or the story bible’s character field definitions. The save dialog supplies the template name and destination. Files can be opened from other projects.

Plot templates capture headings, plotlines, scene stacks, descriptions and scene attribute values. Each application adds an independent copy with fresh identifiers. Portable copies omit project-specific Binder and story-bible links. Scene and character field templates capture definitions and list choices. Existing values remain in place. Field definitions belong to the timeline and story bible, so newly added definitions are available when editing both existing and new records. A same-name field with a different type stops application before any change.

Three original starters ship with the app. The Last Ferry uses a ferry illustration, Ripple Effect uses concentric rings, and Borrowed Name uses overlapping luggage tags. The artwork is drawn directly by the app.

## Acceptance evidence

- **P1.** Automated test saves the Salt Relay plot, renames Spark in the source, and applies the saved file to a project with its own Keep scene and manuscript. It checks stack order, field values, fresh identifiers, link omission, independent copies, single-step undo, and save/reopen in the applied and undone states. Compile output remains byte-identical.
- **P2.** Automated test applies reusable Tide/Risk and Watch/Oath definitions, adds answers on a scene and character, and reapplies both files. It checks for duplicates, preserves answers, verifies list-choice identity isolation, undoes and reapplies, and reopens the project. Another test verifies all three starters apply without a source project.
- The UI test clicks Cancel after opening a template, then chooses and applies a starter. It checks no edit on cancellation and one-edit undo after application. Atomic save testing covers cancellation and declined replacement. Invalid portable links and incompatible field types are rejected before mutation.

Run `cargo test --locked templates` for template-specific checks and `cargo test --locked --bin scribbler planning_view::` for integrated planning checks in Rust. Native file dialogs and signed-app verification are part of the parent release run.

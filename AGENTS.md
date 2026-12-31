# Repository Guidelines

## Project Structure

- `src/` contains the Rust desktop app. Start at `src/main.rs` for UI wiring and `src/lib.rs` for library modules. Project persistence lives in `src/project.rs` and `src/project/`.
- `macos/` contains system integration code and descriptors. `resources/` holds bundled help and fonts. `scripts/` contains build and packaging checks.
- Use `BACKLOG.md` for Scrivener parity and `planning/` for story-planning specs and evidence.

## Architecture

- **Binder tree and navigation.** `src/project.rs` owns the persisted `Project` and `Item` tree. Items have stable UUIDs and a `children` list. Check the project mutation APIs and `binder_accepts_new_child` when changing nesting rules. In `src/main.rs`, start at `draw_binder` for row behavior and `select_binder_row` for clicks. Follow pane routing through `open_in_pane` and `editor_lock.rs`. Binder selection, pane target, and keyboard focus can differ.
- **Standalone and Combined Editor.** In `src/main.rs`, `editor_content` dispatches the active view, `render_scrivenings` lays out Combined Editor sections, and `edit_text_item_in` renders the shared text editor. Put Combined Editor header and toolbar placement in the combined layout. For shared editing or focus changes, check both standalone and combined views, including split panes and widget IDs.
- **Story metadata.** Story type, category, and keywords live on Binder item metadata. Start with `src/metadata_view.rs` for category and field configuration, `document_classification_controls` in `src/main.rs` for the editor controls, and `src/story_binder.rs` for Binder filters and sorting. `src/project/story_documents.rs` migrates legacy Story Reference records. Binder filtering and sorting change the displayed rows while project order remains the source for Compile.
- **Maps and pins.** `src/maps.rs` defines map data and link targets. `src/maps_binder.rs` presents maps and pins in the Binder, while `src/planning_view/maps.rs` handles pin activation, link controls, and Place document associations. Document links use `MapTarget::Document` with the item's UUID. Check both navigation directions when changing pin links.
- **Search.** `src/find_view.rs` handles Find in the editor, `src/quick_search.rs` handles toolbar Quick Search, and `src/search_view.rs` handles Project Search UI and result navigation. `src/project_search.rs` owns project matching and result ordering. Binder story filters have their own display logic in `src/story_binder.rs`.

## Build and Test

Run these commands from the repository root.

- `cargo run --locked --bin scribbler` runs the Rust desktop app.
- `cargo test --locked` runs Rust tests. Pass a test name or module path to narrow the run.
- `cargo fmt --all -- --check` checks Rust formatting.
- `sh scripts/build-rust-app.sh --release` packages the Rust macOS app. Set `SCRIBBLER_APP_PATH` to stage a separate build. Run `sh scripts/test-rust-spotlight.sh` to verify Spotlight packaging.

When generating macOS apps for testing, reuse the same
app name, bundle identifier, signing identity, and
installation path across rebuilds. Avoid generating
unique app identities for individual smoke tests.

## Style and Verification

Use four-space indentation and the surrounding module’s conventions. Use `snake_case` for Rust functions and modules, and `PascalCase` for types. Name regression tests after the behavior they verify. Add English interface strings and preserve existing French translations in `src/ui_language/`.

Use disposable projects to test persistence, cancellation, and failed-save retry. For planning changes, verify Binder order and Compile output. Preserve tester builds. Reuse the established smoke app name, bundle identifier, signing identity, installation path, and TextEdit export filename.

## Commits and Pull Requests

This checkout has no commit history to establish a convention. Use short, imperative commit subjects. In pull requests, summarize behavior changes, list checks run, and link related issues when available. Include screenshots for visible UI changes and identify any acceptance cases still pending.

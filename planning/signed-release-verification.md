# Signed macOS release verification

## Build

All five milestones were integrated. `cargo test --locked` passed 542 library and 1,248 binary tests, with 25 existing ignored tests. The final test log is `<temp>/scribbler-plan-post-package-tests.log`. The release packaging rerun passed after a module declaration formatting adjustment. The packaging log is `<temp>/scribbler-plan-packaging.log`. Strict deep signature verification and packaged Spotlight extraction passed. Repository-wide rustfmt still reports pre-existing differences.

The staged release is `<temp>/scribbler-planning-evidence/Scribbler Rust.app`. Native testing reused `<temp>/scribbler-release-verify/Scribbler Current Smoke.app` with bundle ID `local.scribbler.rebuild.current.smoke` and the established ad hoc signing identity. Other tester builds were preserved.

## Planning and writing

- On the initial Timeline and Outline build, created a timeline, stacked scenes, moved a scene within a stack and between chapters, changed orientation and zoom, and linked a planning-only scene to Binder document B afterward. Renamed B and edited its prose, saved, backed up, reopened the backup, and exported an outline. Plain Text Compile kept A before B. The only manuscript change was the intended sentence. Another planning move produced byte-identical Compile output.
- On the integrated build, started with a fresh timeline in `Final Planning Smoke.scbr`. Created Beacon and The Bell in one stack and linked The Bell to B. Moved The Bell earlier, opened the manuscript from its card, appended “At dawn, the tide turned.”, and saved. The outline exported The Bell before Beacon. Compile produced A before B with the new sentence in B. Read the result in TextEdit under the established `Current Release Output.txt` filename. The native dialog first saved under the default name, so the verified output was copied to the witness filename after preserving the earlier witness.
- Opened the backup as an independent project. The book timeline, embedded Harbor Cover image, scene link and new manuscript sentence survived. Moved The Bell later on the reopened copy. The book outline reversed the scene order, while the 101-byte Compile matched the earlier output byte-for-byte. The independent series outline contained Return to the Estuary alone. The book outline contained only Beacon and The Bell. Applied the original Borrowed Name starter in the signed app, then created and saved Mira Sedge with a value in the new Promise made aloud field. The milestone checks cover the rest of story-bible editing and two-book scope.
- Evidence files in `<temp>/scribbler-planning-evidence` include `Final Planning Smoke Outline.txt`, `Final Book Outline.txt`, `Final Series Outline.txt`, `After Final Stack Move.txt`, and `First Gate Compile.txt`.

The signed smoke used the scene movement controls. A native pointer drag attempt left the visible order unchanged. The automated egui pointer-event test moved a card between stacks.

## Cancellation and retry

On the initial signed build, canceled scene creation, Binder linking, outline export, and backup. The canceled operations left the prior project and export intact. On disposable `failed-save/Retry.scbr`, made the parent directory temporarily read-only and tried to save a scene move. The app reported error 13. The saved project matched the pre-failure copy byte-for-byte. Restored permissions, retried Save, then closed and reopened. The move persisted.

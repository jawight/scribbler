# Series planning verification

Run `cargo test --locked --bin scribbler planning_view::` from the repository root. The milestone worktree passed all 21 planning-view tests. The cases below use disposable project and export paths.

## S1. Independent book and series timelines

In Planning, start a series from Low Water with Lock already on its timeline. Verify Book One retains Lock and the Series Timeline offers to create an empty timeline. Add High Water with its own title, genre, premise, theme, and cover. Add Gate to High Water and Return to the series arc. Switch scopes through the Series page and check that each scope shows its own card. Undo and redo Start Series in a fresh fixture to check restoration of the standalone timeline.

The headless test clicks Start Series, Add Book, Save Book, and Series Timeline. It supplies the book fields and scene data through the test fixture and asserts the three scope contents.

## S2. Shared records and book order

Associate Mira with both books and Penn with Low Water. Link Mira to Lock and Gate. Rename her to Mira Sedge and open each linked scene from her Story Bible record. Select High Water in the Story Bible book filter and check that Penn is hidden. Clear the filter to see both characters. Move High Water above Low Water, save, and reopen. Check that both covers, book details, timelines, and associations follow the book identities.

The headless tests click both scene links, verify book filtering and save/reopen, and check that undo restores the shared record and every link after deletion.

## S3. Scoped export

Export each book outline and the series outline. Check that the respective scene entries are Lock, Gate, and Return. Cancel a repeat export and confirm the previous file remains intact.

The tests compare all three exported texts and exercise the canceled export result. They also apply and undo a template in High Water, checking that the other scopes remain intact and the manuscript Compile output is byte-identical. Native file-dialog interactions remain part of manual verification.

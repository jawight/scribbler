# Installed Plottr observations

Plottr 2026.10.8, macOS. Disposable files and Word exports are in `<temp>/scribbler-plottr-fixtures`. The first blank project was created in Plottr. The two named fixtures were seeded from the file it wrote and opened in Plottr. All scene text is original. The existing personal project was left alone. The public demos and Scribbler acceptance cases are in [reference.md](reference.md).

## Salt Relay

- Chapter 2 and the Debt plotline appeared after creation. Plottr added an unsaved marker and cleared it after autosave. Creating a card opened a title field. Its full editor exposed book, plotline, chapter, color, linked records and attributes.
- Opening the seeded fixture showed Spark, Ash and Glass stacked on Beacon in Chapter 1, Bill on Debt in Chapter 1 and Dawn on Beacon in Chapter 2.
- The Plan outline displayed Spark, Bill, Ash, Glass, then Dawn. This automatic order uses stack position before plotline order. Clicking Bill’s title let us append “Ledger”. After confirming the edit, the Timeline Debt card displayed BillLedger. Undo after switching from Outline to Timeline returned to Outline with the renamed card still present.
- Selecting Debt under Filter by Plotline displayed only BillLedger. Clearing that filter restored the other cards. Export from Outline offered Word, Scrivener and Advanced. The unfiltered Word export contained all five scenes in visible outline order with their descriptions. Verified by reading the document XML.
- Editing Spark’s description in the expanded Outline editor changed the Timeline card description to “relay went dark at noon.” The Timeline menu saved a custom template named Salt Relay QA disposable. The Add Plotline attempts opened an empty plotline editor. Applying the saved template to a populated timeline was unverified.
- A pointer drag from Spark to Glass left the visible stack unchanged. The public stack demo shows successful reorder, so this local pointer attempt does not establish different behavior.

## Tide Books

- Low Water displayed Lock, High Water displayed Gate, and Tide Books (Series View) displayed Return on Bell arc. Each scope excluded both other scenes.
- Mira appeared with both book associations. Renaming the character to Mira Sedge reached the Gate card’s character link. Low Water’s Word export contained Lock and its Mira Sedge association. High Water’s Word export contained Gate and Mira Sedge. The series export contained Return and both story-bible characters. Verified by reading the document XML.
- Character deletion prompted for confirmation. Cancel left Mira Sedge available. Confirmed deletion removed the record from the list. Edit > Undo returned to the delete confirmation. Canceling there showed Mira Sedge restored in the character editor. Save cleared the unsaved marker. Reopening retained Mira Sedge and Lock’s association with her.

## Open questions

Verify successful local drag, duplicate-title outline editing and manual outline reorder, custom template application to a populated plan, book-filter persistence, and post-delete scene links across reopen. Scribbler’s generated outline edits use the shared card editor. Reordering uses Timeline controls. Plottr’s manual Outline order and additional export formats are reference behaviors outside Scribbler’s current acceptance cases.

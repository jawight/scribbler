# Generated outline verification

Run `cargo test --locked --bin scribbler planning_view::`. All ten timeline and outline tests passed in the isolated outline worktree, including three new outline tests.

- **O1.** The outline traverses headings in timeline order and reads each heading by stack position, then plotline order. The fixture yields Spark, Bill, Ash, Glass, Dawn. Two cards that reference the same manuscript both appear. Filtering to Debt shows Bill only. Pointer tests click a title to select its card in Timeline and an Open Manuscript button to open its Binder target.
- **O2.** The installed Plottr's outline title edit reached the same card in Timeline. Scribbler uses its shared scene editor from Outline. A pointer test opens and saves that editor with a duplicate-title fixture. Only the chosen scene changes by ID, including its description. Manuscript text stays intact. Chapter and plotline changes use the scene editor's existing move controls. Outline order is generated from the timeline.
- **O3.** The exported UTF-8 text matches the tested outline sequence, headings, titles, plotline names and descriptions. Cancellation and a declined replacement leave the prior export intact. When a plotline filter is active, the export includes the filtered scenes. Compile bytes match before and after the test.

For the native release smoke, open **Story Plan**, select **Outline**, click a scene title to return to its card, and reopen Outline to export. Open the exported text independently and compare it with the visible outline. Use **Open Manuscript** on a linked entry to check Binder navigation.

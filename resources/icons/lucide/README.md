# Lucide toolbar icons

The sprite uses the [Lucide 0.577.0 SVG icons](https://github.com/lucide-icons/lucide/tree/0.577.0/icons). The [square-arrow-up-right-exit icon](https://github.com/lucide-icons/lucide/blob/45aaec4b721c98aa86a2acd0ab7281bcf68b9c5e/icons/square-arrow-up-right-exit.svg) comes from a newer Lucide revision. The two line-dot icons come from [Lucide revision 92e9f31](https://github.com/lucide-icons/lucide/tree/92e9f3192b35c5ef10375626234e68bf29afde52/icons). Gap Vertical, Bookmark Off, Square Pen, and Pencil Sparkles use the current Lucide sources. Each group ID gives the source filename. The sprite uses white strokes on transparent backgrounds so Scribbler can apply the current theme color.

The bundled PNG sheets have 16-, 32-, and 48-pixel slots arranged in rows of 24. The first 42 slots were rendered with resvg, slots 43–46 with CairoSVG, and slots 47–75 with resvg. Keep the sprite slots in the same order as `ToolbarIcon` in `src/toolbar_icons.rs`.

See [LICENSE.txt](LICENSE.txt) for the Lucide and Feather license notices.

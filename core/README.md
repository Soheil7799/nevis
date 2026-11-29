# nevis-core

The toolkit-free core of [nevis](https://github.com/Soheil7799/nevis), shared by its GTK app
and by libnevis, its GPUI editor library:

- Markdown parsing and the spans Live Preview styles, with Obsidian's additions (wiki links,
  embeds, callouts, tags);
- Mermaid-style diagram parsing and layout;
- themes and palettes, settings, the session and other remembered state.

No GTK, GLib, Pango or GPUI here: one dependency, `pulldown-cmark`.

MIT licensed (`LICENSE`).

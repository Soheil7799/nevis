# Changelog

libnevis follows semantic versioning from 0.1.0. Each API change gets an entry here.

## 0.1.0 (unreleased)

The first version: nevis's GPUI editor as a library.

- `Editor`: one note's text, drawn and edited, as an `Entity<Editor>` (`Render`, `Focusable`,
  `EventEmitter<Event>`). `Editor::new(path, text, stamp, style, options, window, cx)`;
  `set_style`, `set_options`, `options`, `set_vault`; `text`, `text_now`, `is_modified`,
  `path`, `title`; `save_now`, `save_as_to`, `may_close`, `moved_to`; `select`, `move_to`,
  `go_to_place`, `jump_to_heading`.
- `Event` (`#[non_exhaustive]`): `Edited`, `DirtyChanged`, `SaveRequested`,
  `SaveAsRequested`, `OpenUrl`, `Link`, `Tag`, `Open`, `CloseRequested`, `FocusOut`,
  `AddWord`, `OptionsChanged`, `Scrolled`, `EditAt`, `Tick`. The library opens no URL and no
  other file itself.
- `Style`: `from_palette`, `from_colors`, `Default`, and the `with_*` builders (surface, quiet,
  line, error, warning, success, fonts, text size, line height, radius).
- `Options` (`#[non_exhaustive]`): `Default` plus `with_*` setters and getters; `MenuItem` for
  the right-click menu.
- `Vault` (optional, the `vault` feature): `root`, `listing`, `resolve`, `read`, `backlinks`;
  `Listing` and `Linked`.
- `init`, `bind_default_keys(cx, context)`, `keys::DEFAULT_KEYS`, `keys::DEFAULT_CONTEXT`,
  `keys::HOST_KEYS` (never bound), `keys::KeysError`.
- `Error` (`Io`, `Keys`): fallible functions return it, no panics on input.
- `file::save`, `file::stamp`, `file::rename_noreplace`, `file::move_noreplace`;
  `editor::add_word`; `fonts::load`.
- Cargo features `preview`, `diagrams`, `spell`, `syntax`, `vault` (default, additive) and
  `bench`.
- No globals, no environment reads (outside `bench`), no settings files: checked by
  `tests/host.rs`.
- `examples/embed.rs`: the smallest host.

Known: the editor's inner modules (`blocks`, `lines`, `markdown`, …) are still public from
the extraction; they are not part of the stable API and may become private.

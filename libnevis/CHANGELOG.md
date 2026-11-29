# Changelog

libnevis follows semantic versioning from 0.1.0. Each API change gets an entry here.

## 0.1.0 (2026-11-29)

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
- `input::Input`, a text input for any host: one line or
  several (`multi_line`, `auto_grow(min_rows, max_rows)`), `submit_on_enter`,
  `keep_on_submit`, `bare`, `label`, `placeholder`, `style`; `set_text`, `text`, `select`,
  `select_all`, `selection`, `cursor`, `collapse_selection`, `replace_range`, `submit`,
  `focus`, `is_focused`, `set_style`, `set_placeholder`. `InputEvent` (`#[non_exhaustive]`):
  `Changed`, `Submit`, `UpAtTop`, `DownAtBottom`, `PastePictures`. Its actions are
  `libnevis::Input…` under the `Input` key context (`keys::Scope::Input`).
  `examples/chat.rs`: a chat box on it.
- `input::Input`: a long line in one-line mode scrolls sideways to keep the caret in view
  (Persian lines too, overflowing to the left); clicks and the IME's window follow it. `Debug`.
- `tooltip`: `TooltipLayer` (one per window: `new`, `set_style`, `set_timing`, `shown`,
  `dismiss`), `Tooltip` (`new`, `keys`, `focus`), `Timing`, and `WithTooltip::with_tooltip`
  (`#[must_use]`): tooltips in an overlay with a show delay, a grace period, focus tooltips,
  Escape and right-to-left placement. A press puts away only the pressed element's tooltip.
- `select`: a selection over many read-only text segments (a chat's messages):
  `SelectableText`, `TextSelection`, `SharedSelection`, `Painted`, `Selection`, `Pos`,
  `Unit`, `Links`, `selected_text`, `word_at`. `TextSelection::release` returns a link's
  target unchecked: hosts check its scheme before opening it.
- Go to Line (the `libnevis::GoToLine` action, Ctrl+I): a one-line bar above the note taking "line" or
  "line:column" in Latin, Persian or Arabic-Indic digits; `Editor::go_to_centred`. Escape
  puts the caret, the scroll and the rendered view back; focus leaving it closes it.
- `keys::shortcut_text`: key bindings as people type them ("Ctrl+W"), for tooltips.
- Faster long paragraphs (vendored patches, vendor/PATCHES.md): cosmic-text looks only at the
  attribute spans each word overlaps, and GPUI wraps a paragraph in linear time (a 1 MB
  one-paragraph note opened in 9 to 11 s before).
- `history::History`: undo and redo grouped by `Intent` (typing, Backspace, Delete, or one step each),
  bounded by `MAX_STEPS` (1000) and `MAX_BYTES` (64 MB); `mark_saved` and `is_modified`.
- `autoscroll::Autoscroll`: scrolling while a drag selection is held past the view's edge.
- `caret`: `Caret` (blinking, paused while typing) and `CaretBlink` (`from_desktop`,
  `try_from_desktop`: the desktop's blink settings, clamped to 100 to 2500 ms).
- `scrollbar`: `vertical`, `Scrollbar::color`, `ScrollbarHandle`, `WIDTH`.
- `a11y::TextRuns`: the text a screen reader reads (`new`, `from_rope`, `push`,
  `with_bounds`, `byte_offset`), up to `FULL_TEXT_LIMIT`.
- `words`: `next_end`, `prev_start`, and double-click words with `around`, `around_glyph`
  and `around_hit` (Unicode word bounds; a Persian word with a zero-width non-joiner is one
  word).
- `bidi`: `Row`, `wrapped_rows`, `cluster_starts`, `index_for_x_in`, `selected_spans`,
  `align_offset`, `first_strong_rtl`, `strong_dir`.
- `keys::shortcut_aria`; `theme::focus_ring` and `theme::focus_button`.
- Editing: brackets and quotes close themselves, Enter between a pair opens an indented
  line, Tab renumbers ordered lists; find and replace takes whole words (Unicode),
  `$1`-style groups and Find in Selection (Alt+L).
- Truncated right-to-left text (`.truncate()`) keeps as much as fits, cut between graphemes,
  with the ellipsis at its left (vendored patches, vendor/PATCHES.md).
- Live Preview tables fill the text column; a right-to-left table runs right to left, and
  long cells wrap within their column.

- `pub use nevis_core`: the core crate whose types the API uses (`Style::from_palette`'s
  palette, `file::Stamp`), so a host needs no dependency of its own on it.
- The editor's inner modules (`blocks`, `lines`, `markdown`, `rendered`, `syntax`, `aids`,
  `gutter`, `clock`, `bench`, `diagrams`) stay public for nevis's own app but are hidden from
  the docs: they are not part of the stable API and may change in any version.

# libnevis

nevis's Markdown and text editor as a GPUI library: one note's text, drawn and edited, in a
window your app owns. It does bidi text and IME, Live Preview of Markdown (tables, pictures,
embeds, formulas, Mermaid diagrams), a rendered view, find and replace, completion, spell
checking and code colours.

The host supplies everything the editor does not own: colours and fonts (`Style`), behaviour
(`Options`), the notes around the open one (`Vault`, optional), and every effect outside the
editor (`Event`). The library has no globals, reads no settings file, no XDG folder and no
environment variable, and never opens a URL or another file itself.

## Install

libnevis is not on crates.io yet: it builds on a patched GPUI (`vendor/PATCHES.md`), and
crates.io takes no git or path dependencies. Until those patches are in Zed's and
cosmic-text's releases, depend on a tag of this repository. The host takes `gpui` from the
same tag (see [Sharing GPUI with the host](#sharing-gpui-with-the-host)):

```toml
[dependencies]
libnevis = { git = "https://github.com/Soheil7799/nevis", tag = "libnevis-v0.1.0" }
gpui = { git = "https://github.com/Soheil7799/nevis", tag = "libnevis-v0.1.0", default-features = false, features = ["font-kit", "wayland", "x11"] }
gpui_platform = { git = "https://github.com/Soheil7799/nevis", tag = "libnevis-v0.1.0", default-features = false, features = ["font-kit", "wayland", "x11"] }

[patch.crates-io]
calloop = { git = "https://github.com/zed-industries/calloop", rev = "3759371fee14c40066d64777e2a36b6ffcc22590" }
async-task = { git = "https://github.com/smol-rs/async-task", rev = "41fd3359c75e221bd8b187a8ee361aa309c1714c" }
khronos-egl = { git = "https://github.com/zed-industries/khronos-egl", rev = "42214b36347b108fd9630ca6254b96dde59e04fe" }
cosmic-text = { git = "https://github.com/Soheil7799/nevis", tag = "libnevis-v0.1.0" }
```

Rust 1.99 or later. Linux (Wayland and X11) is what it is built and tested on.

`examples/embed.rs` is the smallest host (about 100 lines):

```sh
cargo run -p libnevis --example embed -- some.md
```

## Init and keys

```rust
libnevis::init(cx);                              // once; registers nothing today
libnevis::bind_default_keys(cx, "Editor")?;      // optional
```

- Every action is `libnevis::…` (`libnevis::Save`, `libnevis::Find`, …).
- `bind_default_keys(cx, context)` binds `keys::DEFAULT_KEYS` under the key context you name.
  Each editor must carry the same context: `Options::default().with_key_context(context)`
  (`keys::DEFAULT_CONTEXT`, `"Editor"`, unless set). It returns `KeysError::InvalidContext`
  for a context that is not one identifier.
- Inside the editor's context are `Text`, `FindBar` (with `Replacement`), `GoToBar`, `SpellMenu`,
  `Complete` and `Input`. A host binding its own keys targets them as `"<context> > Text"`.
  `Input` (any `input::Input`, the find bar's or the host's own) is bound under `"Input"`
  alone, so it works outside the editor too.
- `keys::DEFAULT_KEYS` is the whole table (keys, action name, scope), so a host can show it or
  rebind it. A host may skip `bind_default_keys` and bind the actions itself.
- The defaults never bind `keys::HOST_KEYS`: Ctrl+N, Ctrl+J, Ctrl+P, Ctrl+B, Ctrl+E, Ctrl+,
  Ctrl+/, Ctrl+` and Alt+1 to Alt+4. They stay the host's.

## Style

All colours and fonts come from the host; the editor reads no theme global.

- `Style::from_palette(&palette)`: every colour from a nevis palette (`nevis_core::palettes`).
- `Style::from_colors(background, text, accent)`: every colour from three; the rest is derived
  (surface, quiet, lines, syntax hues).
- Builders replace one part each: `with_surface`, `with_quiet`, `with_line`, `with_error`,
  `with_warning`, `with_success`, `with_fonts(body, mono)`, `with_text_size`,
  `with_line_height`, `with_radius`.
- `Style::default()` is Adwaita's dark palette in Inter and JetBrains Mono at 16 px.
- Fonts are family names. The host loads font files; a missing family falls back to GPUI's
  default. `libnevis::fonts::load(cx)` adds the bundled Vazirmatn (the Persian and Arabic
  fallback).
- `editor.set_style(style, cx)` changes it live.
- The editor paints no background of its own: the host paints the page behind it in the
  style's background colour (as `examples/embed.rs` does).

loom's theme maps as: `pane` the background, `fg` the text, `accent` the accent, `sidebar` (or
`bubble`) `with_surface`, `quiet` `with_quiet`, `line` `with_line`, `err` `with_error`, `wait`
`with_warning`, `ok` `with_success`. `window` and `on_accent` have no part in the editor.

## Options

Behaviour, built from `Options::default()` with `with_*` setters and read back with getters:
Live Preview, opening Markdown rendered, line numbers, list continuation, autosave, a centred
column, spell checking (language, system locales, dictionary folders, the personal word list
folder), the key context and the right-click menu's items (`MenuItem::defaults()` plus your
own actions by name). Pass them to `Editor::new` and again to `editor.set_options` when they
change. No field is read from the environment: dictionary folders, for example, are listed by
the host.

## Vault (optional)

A `Vault` is the host's view of the notes around the open one. Without it
(`set_vault(None)`, the default) links complete to nothing, pictures and embeds are found only
beside the note, and no backlinks are listed. Needs the `vault` feature.

| Method | What for |
|---|---|
| `root(note)` | The vault's folder: files dropped from inside it are linked in place, not copied. UI thread; keep it cheap. |
| `listing(note)` | What `[[` and `#` complete from: files, notes (headings, tags, aliases), daily notes. |
| `resolve(link, note)` | The file a link points at, when it is not beside the note. |
| `read(path)` | An embedded note's text, or the note whose headings `[[Note#` completes. UI thread, once per drawing. |
| `backlinks(note, text)` | The notes linking here, listed under the rendered view. |

Threading: the trait is `Send + Sync + 'static`. `listing`, `resolve` and `backlinks` run on
GPUI's background executor and may block on disk or a network. `root` and `read` run on the UI
thread.

## Events

Subscribe with `cx.subscribe_in(&editor, window, …)`. `Event` is `#[non_exhaustive]`: keep a
`_ => {}` arm.

| Event | What the host does |
|---|---|
| `SaveRequested` | Ctrl+S. Call `editor.save_now(window, cx)` to write the file, or save it your own way and tell the editor. |
| `SaveAsRequested { dir, name }` | Ask for a path (starting in `dir`, `name` suggested), then call `editor.save_as_to(path, window, cx)`. Also sent by Save on a note with no file. |
| `OpenUrl(url)` | A web address was clicked. Open it if you want to; the library never does. |
| `Link { target, heading, new_tab }` | A link to a note or file was clicked. Find and open it (in a new tab for Ctrl+click). |
| `Tag(tag)` / `Open { path, new_tab }` | A #tag or a backlinked note was clicked: search for it, or open that file. |
| `CloseRequested` | Sent after `editor.may_close(window, cx)` returned `false` and the user then saved or discarded the changes: close the editor now. |
| `AddWord { language, word }` | Add to Dictionary. Call `editor::add_word(dir, language, word)` with `options().personal_dictionary_dir()`. Sent only when that folder is set. |
| `OptionsChanged` | The user changed options from the editor's own menus or keys. Read `editor.options()` and keep them (and pass them to other editors, if shared). |
| `Edited`, `DirtyChanged(bool)`, `FocusOut`, `Scrolled` | Notifications: update a title, a tab's dirty dot, and so on. |
| `EditAt`, `Tick` | Only from a rendered half of a side-by-side view (nevis's tabs). |

Read the state back with `editor.text()`, `editor.text_now()` (the rope and its version, cheap),
`editor.is_modified()`, `editor.path()` and `editor.title()`.

## Saving and data safety

`editor.save_now` and `editor.save_as_to` (and `file::save` for a host doing its own I/O):

- write a temporary file in the same folder, flush and `fsync` it, then rename it over the
  note, so a crash never leaves a half-written or empty note;
- keep the file's permissions and refuse a read-only file;
- ask before overwriting a file another program changed since it was loaded or saved;
- on failure show the error and keep the text in the editor, still unsaved.

The editor follows the note's folder on disk. A note with no unsaved changes reloads when
another program writes it; one with changes asks once. Before closing an editor, call
`may_close`: it asks about unsaved changes and returns `false` while asking.

Pass the file's `file::stamp(path)` to `Editor::new`, taken before reading the text, so a
change made in between is noticed.

## Features

All on by default and additive. With any one off the editor still edits text, plainer, and
that feature's crates are not built.

| Feature | What it adds |
|---|---|
| `preview` | Live Preview's drawing: blocks, pictures, embeds, the rendered view. |
| `diagrams` | Mermaid diagrams (turns on `preview`). |
| `spell` | Spell checking with Hunspell dictionaries, and its menu items. |
| `syntax` | Code colours. |
| `vault` | `Editor::set_vault`: links, completion and backlinks through the host's `Vault`. |
| `bench` | The `NEVIS_BENCH` timing runs: the only build that reads an environment variable. Off by default. |

The build matrix:

```sh
cargo build -p libnevis --no-default-features
cargo build -p libnevis --no-default-features --features preview
cargo build -p libnevis --no-default-features --features diagrams
cargo build -p libnevis --no-default-features --features spell
cargo build -p libnevis --no-default-features --features syntax
cargo build -p libnevis --no-default-features --features vault
cargo build -p libnevis --all-features
```

## Sharing GPUI with the host

GPUI types (`Window`, `Context`, `App`, `Entity`) are in the API, so the host and libnevis
must build against the **same `gpui` package**. Cargo treats two path dependencies in
different folders as two crates, even with identical files. The symptom is an error such as
``expected `gpui::Window`, found `gpui::Window` `` (or two `gpui` versions in `cargo tree`).

A host workspace needs:

1. `gpui` (and `gpui_platform`) from the same path or the same git URL and `rev` as
   libnevis's `Cargo.toml` (today `vendor/zed/crates/gpui` in this repo).
2. The `[patch.crates-io]` entries of this repo's root `Cargo.toml`. Cargo ignores `[patch]`
   in a dependency, so the host repeats them:

   ```toml
   [patch.crates-io]
   calloop = { git = "https://github.com/zed-industries/calloop", rev = "3759371fee14c40066d64777e2a36b6ffcc22590" }
   async-task = { git = "https://github.com/smol-rs/async-task", rev = "41fd3359c75e221bd8b187a8ee361aa309c1714c" }
   khronos-egl = { git = "https://github.com/zed-industries/khronos-egl", rev = "42214b36347b108fd9630ca6254b96dde59e04fe" }
   cosmic-text = { path = "<this repo>/vendor/cosmic-text" }
   ```

3. No second copy of the GPUI crates anywhere in the graph, even an identical one. A host
   whose `gpui` comes from another folder fails before compiling:
   `package collision in the lockfile: packages collections v0.1.0 (<one folder>) and
   collections v0.1.0 (<the other>) are different`. Neither `[patch]` nor a `.cargo/config.toml`
   `paths` override replaces a path dependency, so the fix is in the manifests: the host points
   at libnevis's folder, or libnevis's `Cargo.toml` is changed to the host's (or both depend on
   one git repo and `rev`).

A host crate outside this workspace (its own `[workspace]`) that does items 1 and 2 builds
against libnevis with `cargo build`, no change to this repo.

`vendor/PATCHES.md` records nevis's patches to GPUI and cosmic-text.

## Licences

libnevis is MIT (`LICENSE-MIT`), with parts adapted from Zed's GPUI and Longbridge's
gpui-component under Apache-2.0 (`LICENSE-APACHE`; each such file names its source and licence). The
vendored GPUI crates (`vendor/zed/crates/*`) are Apache-2.0; cosmic-text is MIT OR
Apache-2.0. libnevis uses none of Zed's GPL crates (`editor`,
`workspace`, `ui`, …), and must not. The bundled fonts are under the SIL Open Font License
(`fonts/OFL-*.txt`).

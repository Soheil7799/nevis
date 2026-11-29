# nevis

A simple, extremely fast GUI text editor, written in Rust with
[GPUI](https://www.gpui.rs). Inspired by Obsidian, Mousepad, Notepad and micro.

I wanted something to edit text without opening a heavy application like VS Code or Zed.

## Features

- Tabs, with unsaved notes kept
- Markdown with Live Preview, as in Obsidian
- `[[links]]`, callouts, tags, embeds, backlinks
- Math and Mermaid diagrams
- Folder sidebar, quick open, search
- Persian and right-to-left text
- Syntax highlighting
- Themes following your GTK colours, 21 built in, and your own (or matugen's) in
  `~/.config/nevis/themes` ([format](data/themes/README.md))

## Build and install

nevis runs on Linux x86_64 with Wayland or X11 and a Vulkan driver (Mesa is fine). Spell
checking needs a Hunspell dictionary.

From a release: download `nevis-<version>-x86_64-linux.tar.gz` from
[Releases](https://github.com/Soheil7799/nevis/releases), unpack it and run `./install.sh` in
it (`./install.sh --uninstall` removes it). It is built on Ubuntu 24.04, so it runs there and
on anything newer (Debian 13, Fedora 40, Arch…).

From source, with Rust installed: `JOBS=4 app/install.sh` in a checkout builds and installs it.

Either way you get `nevis` (the command) and `nevis-app` in `~/.local/bin`, a desktop entry and
a systemd user service that keeps nevis ready, and nevis as the default app for `.txt` and
`.md` files (`NEVIS_DEFAULT=0` leaves those alone). A release's `install.sh` restarts nevis on
the new version itself; after `app/install.sh`, `systemctl --user restart nevis.service`
switches to it. Your tabs come back either way.

Coming from an older nevis? This one takes its place: 0.4.0 (installed as `nevis-gpui`) is
removed and its tabs come back here. GTK nevis (0.3.0 or older) had the same names, so it is
replaced too, once you save its open tabs and drafts (they stay in `~/.local/state/nevis`)
and install with `NEVIS_REPLACE_GTK=1 ./install.sh`.

Its editor is [libnevis](https://github.com/Soheil7799/libnevis), a library of its own that
loom uses too; cargo fetches it from a tag of that repository.

The GTK 4 version (up to 0.3.0) is at the `v0.3.0` tag.

## Use

```
nevis notes.md      # open (or create) a file
nevis a.md b.md     # several files, a tab each
nevis ~/Notes       # a folder, its notes in a sidebar
nevis               # nevis as you left it
```

Ctrl+E switches a Markdown note between the rendered view and its source. Ctrl+Shift+P finds
any command by name, F1 lists the keyboard shortcuts, and Ctrl+, (or the gear at the end of the
tab bar) opens the settings: appearance, writing, windows and tabs, and About.

# GPUI parity checklist

Every user-visible feature of the GTK app (0.3.0), and where it stands in `nevis-gpui`. The
switch to GPUI needs each row `done`, or marked `later` or `dropped` by the maintainer.

Seeded from `src/help.rs` (every shortcut), the README's Features, `src/prefs.rs` (pages and
settings) and `src/devhooks.rs` (developer hooks).

- **GPUI module:** the ticket that builds it (`#05`) until the module exists.
- **Status:** `todo`, `wip`, `done`, `later` (after the switch) or `dropped`.
- **Checked by:** the test, flow or manual check that shows it works in `nevis-gpui`.
- Shared code lives in `core/` (`nevis-core`); a GTK module named `core/…` is used as is.

## File

| Feature | Keys / devhook | GTK module | GPUI module | Status | Checked by |
|---|---|---|---|---|---|
| New note (named, in a folder window) | Ctrl+N | window | tabs/notes, ask | done | `14-shots/flow3.sh` `41`–`43` (asks with a free name, makes and opens it, a taken name says why); the sidebar's "+" does the same; no templates yet (#20) |
| New note from a template | palette: `win.new-from-template` | window, core/templates | #20 | todo | |
| New tab | Ctrl+T | window | tabs | done | `12-shots/flow1.sh` `09` (named by its first line, kept as a draft) |
| New window | Ctrl+Shift+N | main, window | tabs | wip | code only: headless gamescope shows one window at a time; closing one of several asks once (Save / Don't Save / Cancel) |
| Open a file | Ctrl+O | window | tabs | wip | code only: the portal file dialog was not opened (gamescope has none) |
| Open a folder | Ctrl+Shift+O | window, sidebar | tabs/folder, sidebar | wip | bound to the folder dialog (portal); not driven (no portal in gamescope). `nevis-gpui <folder>`: `13-shots/flow1.sh` `01` |
| Go to a file, heading or #tag (quick open) | Ctrl+P | switcher, core/fuzzy | quick_open, finder | done | `quick_open::tests`, `core::fuzzy` tests (moved from GTK); `13-shots/flow1.sh` `05`–`08` (Persian name, alias, `#` tags), `flow2.sh`; files and vault index read in the background |
| Search in the folder | Ctrl+Shift+F | search, core/search | folder_search, finder | done | `core::search` tests (Persian/Arabic letters, digits, ZWNJ; moved from GTK); `13-shots/flow1.sh` `09`–`11` (`1403` finds `۱۴۰۳`, the hit opens selected), `flow2.sh` `23`–`25`; off the UI thread, a newer search stops the old. RTL snippets wrap and their match isn't tinted (shortcut) |
| Save | Ctrl+S | editor | editor, file | done | `file::tests` (atomic, mode kept, symlink, failure leaves the note); `04-shots/flow1.sh`, `flow2.sh` (new file, error shown in `24-…png`, save on quit) |
| Save as | Ctrl+Shift+S | editor | editor | wip | code only: the portal file dialog was not opened (gamescope has none) |
| Export as PDF | Ctrl+Shift+E | print | #19 | todo | |
| Export as HTML | palette: `win.export-html` | html | #19 | todo | |
| Print | Ctrl+Alt+P | print | #19 | todo | |
| Close tab | Ctrl+W | window | tabs | done | `12-shots/flow1.sh` `12`, `13` (asks, Cancel keeps it); `flow2.sh` `24`, `25` (Don't Save: file untouched, draft removed); × and middle click (`10`) |
| Reopen closed tab | Ctrl+Shift+T | window | tabs | done | `12-shots/flow1.sh` `11` |
| Note history: go back to an earlier version | palette: `win.history` | history, picker | #20 | todo | |
| Close window | Ctrl+Shift+W | window | tabs | wip | code only: same path as the window's close button (last window keeps everything, one of several asks) |
| Quit, keeping every tab | Ctrl+Q | main, window, core/session | tabs, core/session | done | `12-shots/flow1.sh`: Ctrl+Q asks nothing, session and drafts written (shown in its output), restart `14`, `15` |
| Warn when the file changed on disk | — | editor | editor, file | done | `file::tests`; `04-shots/flow2.sh`: quiet reload when unmodified (`20`), Keep Mine / Reload (`21`, `22`), Overwrite on save (`23`), deleted noted in the title |

## Tabs

| Feature | Keys / devhook | GTK module | GPUI module | Status | Checked by |
|---|---|---|---|---|---|
| Next / previous tab | Ctrl+Tab, Ctrl+Page Down / Ctrl+Shift+Tab, Ctrl+Page Up | window | tabs | done | `12-shots/flow1.sh` `02` (Ctrl+Tab wraps), `03` (Ctrl+Page Up); Ctrl+Shift+Tab and Ctrl+Page Down bound, not run |
| Tab 1 … 8, last tab | Alt+1 … Alt+8, Alt+9 | window | tabs | done | `12-shots/flow1.sh` `04` (Alt+2), Alt+1 throughout; Alt+9 and the numbers shown while Alt is held: code only |
| Move tab left / right | Ctrl+Shift+Page Up / Ctrl+Shift+Page Down | window | tabs | done | `12-shots/flow1.sh` `05` (Ctrl+Shift+Page Up), `06` (dragged along the bar) |
| Unsaved notes kept as drafts across restarts | — | window, core/session | tabs, core/session | done | `tabs::tests` (written once per change, let go once saved); `12-shots/flow1.sh`: a modified file and a new note back after a restart, the file on disk untouched (`15`); `flow2.sh`: draft removed on save and on Don't Save |
| Session restore (windows, tabs, views, cursor) | — | window, core/session | tabs, core/session | wip | tabs, tab in front, cursor: `12-shots/flow1.sh` `14`–`16` (files given join the session), `flow2.sh` `23` (scrolled to the caret); same file format as GTK; several windows come back as one (as GTK); rendered / side-by-side views kept in the file but not shown (#11); sidebar folder kept and shown again: `13-shots/flow1.sh` `13` |
| Cursor position remembered per file | — | editor, core/positions | tabs, core/positions | wip | written on close and quit (`12-shots/flow2.sh` output); recalled when a file opens: code only |

## Find

| Feature | Keys / devhook | GTK module | GPUI module | Status | Checked by |
|---|---|---|---|---|---|
| Find | Ctrl+F | find | editor/find | done | `editor::find::tests` (Persian, whole words with the ZWNJ, case, regex errors); `05-shots/flow1.sh`: matches highlighted in English and RTL Persian paragraphs, count, match case / whole words / regex toggles (Alt+C/W/R), regex error shown; `flow2.sh`: the 1 MB note (searched off the UI thread) |
| Replace | Ctrl+H | find | editor/find | done | `editor::find::tests` (Replace All is one undo step); `05-shots/flow1.sh`: Replace (Enter), Replace All, one Ctrl+Z takes it back; `flow2.sh`: Replace All on 1 MB, one undo gives the file back byte for byte |
| Next match | F3, Ctrl+G, Enter | find | editor/find | done | `05-shots/flow1.sh` (Enter, F3 twice), `flow3.sh` (Ctrl+G); wraps around (`editor::find::tests`) |
| Previous match | Shift+F3, Ctrl+Shift+G, Shift+Enter | find | editor/find | done | `05-shots/flow1.sh` (Shift+Enter), `flow3.sh` (Shift+F3, Ctrl+Shift+G) |
| Close the find bar | Esc | find | editor/find | done | `05-shots/flow1.sh`: the focus goes back to the note (text typed after Esc lands there) |

## Help

| Feature | Keys / devhook | GTK module | GPUI module | Status | Checked by |
|---|---|---|---|---|---|
| Keyboard shortcut cheat sheet | Ctrl+?, F1 | help | help, commands | done | read from the keymap itself: `commands::tests` (every action of the app has a name and a section; a key of an unnamed action still shows; every key of an action listed); `14-shots/flow1.sh` `01`, `02` (Esc closes); About nevis button at its foot; Ctrl+? bound but not driven |
| Command palette: run any command by name | Ctrl+Shift+P | palette, help | palette, commands | done | `commands::tests` (filtering, keys shown, caret moves left out); `14-shots/flow1.sh` `03`–`07` (keycaps, "tbl" narrows to the table commands, "add col" adds a column, "next tab" switches tab), `10`, `11` (About by name, Enter closes); fuzzy ranking shared in `core/fuzzy` |
| Context menu | Right-click, Shift+F10 | editor, window | #14 | wip | sidebar rows: done (row below); editor: spelling's menu only (#18), no cut/copy/paste/link menu yet |
| Prompts (name a note, confirm) | — | prompt | prompt, ask | done | every `window.prompt` is nevis's themed dialog (`cx.set_prompt_builder`): `prompt::tests` (Esc = Cancel or the first answer, Tab and arrows go round); `14-shots/flow2.sh` `20`–`30` (unsaved changes: Save focused, Tab, Esc cancels, ← Enter = Don't Save; a save error in full; changed on disk: Esc keeps mine; overwrite: Esc, then Enter overwrites); name question: `ask::tests`, `flow3.sh` `41`, `43`, `45` |

## View

| Feature | Keys / devhook | GTK module | GPUI module | Status | Checked by |
|---|---|---|---|---|---|
| Rendered view ⇄ source | Ctrl+E | render, window | #11 | todo | |
| Source and rendered view side by side | Ctrl+Alt+E | window | #11 | todo | |
| Folder sidebar | Ctrl+B | sidebar, core/listing | sidebar, tabs/folder | done | `sidebar::tests`; `13-shots/flow1.sh` `01`–`04` (folders first, hidden and non-text files left out, open file highlighted with its folders opened, Up/Left keys), `14`–`15` (Ctrl+B), `16` (follows the disk). Fixed width (GTK's pane drags) |
| Sidebar: new note here, rename (links follow), move to trash, show in file manager | right-click a file | sidebar, window, core/vault | tabs/notes, menu, core/trash | wip | `14-shots/flow3.sh` `44`–`48` (menu by right-click, rename with the tab following, trash asks and moves it to the freedesktop trash: `core::trash::tests`); Shift+F10 on a row bound, not driven; links don't follow a rename yet; no Show in File Manager |
| Focus mode: only the paragraph being written | F11 | editor, window | #08 | todo | |
| Settings | Ctrl+, | prefs | #17 | todo | |
| About nevis | palette: `win.about` | prefs | #17 | todo | |
| Pick a theme | palette: `win.theme` | window, picker | #17 | todo | |
| Line numbers | Ctrl+Shift+L | editor | gutter, editor | done | setting read at start, Ctrl+Shift+L toggles and saves it: `06-shots/09`, `10`; numbers on every file as in GTK: `06`, `07` |
| Word wrap | Alt+Z | editor | #04 | todo | |
| Larger text | Ctrl++, Ctrl+=, Ctrl+scroll | window, core/settings | #03 | todo | |
| Smaller text | Ctrl+− | window, core/settings | #03 | todo | |
| Default text size | Ctrl+0 | window, core/settings | #03 | todo | |

## Notes

| Feature | Keys / devhook | GTK module | GPUI module | Status | Checked by |
|---|---|---|---|---|---|
| Go to a heading (outline) | Ctrl+R | outline, core/outline | palette | done | `14-shots/flow1.sh` `08` (headings by level, the caret's heading selected), `09` ("sec" Enter jumps to it) |
| Today's note (in a folder window) | Ctrl+D | window, core/daily | #20 | todo | |
| Make a link (or paste an address over words) | Ctrl+K | editor, core/links | editor, aids | done | `aids::tests` (Ctrl+K, pasted address); `07-shots/flow.sh` `12`; the paste half not driven (no clipboard in gamescope) |
| Paste a screenshot (saved in attachments/) | Ctrl+V | editor, core/attachments | #20 | todo | |
| Drop a file to attach it | drag and drop | editor, core/attachments | #20 | todo | |
| Complete `[[links]]`, #tags, `> [!callouts]` | Enter / Tab | complete, core/names | #20 | todo | |
| Next / previous table cell, new row | Tab / Shift+Tab / Enter | editor, core/tables | editor, aids | done | `aids::tests` (cells, new row, leaving on an empty row, indent kept, off in code); `07-shots/05`–`07`; table commands are actions for the palette (#14) |
| Lists, checklists and quotes continue on Enter | Enter | editor, core/lists | editor, aids | done | `aids::tests` (continue, end, outdent nested, off in code and front matter, setting off); `07-shots/01`–`04`, `08` (Persian), one undo step (`03`) |
| GtkSourceView aids: auto-indent, Tab to a stop / indent lines, Shift+Tab, smart Backspace and Ctrl+Backspace, Alt+↑ ↓ move lines, Shift+Enter plain break | Enter, Tab, Shift+Tab, Backspace, Alt+↑ ↓ | editor (GtkSourceView) | editor, aids | done | `aids::tests`; `07-shots/04`, `09`–`11`; Alt+← → (move words), Ctrl+Shift+A/X (numbers), Ctrl+% (bracket) not ported |
| Backlinks under the rendered note | — | render, core/backlinks | #11 | todo | |
| Spell checking, corrections and language on right-click | right-click a word, Shift+F10, Menu | spelling, style | editor/spelling (#18) | done | `editor::spelling::tests`, `style::tests::spell_checking_skips_code_addresses_and_persian`; `18-shots/flow1.sh` (code, addresses, front matter, tags skipped; Persian with a test `fa_IR`), `flow2.sh` (menu, correction is one undo step, Add to Dictionary, comments and strings in code), `flow3.sh` (no dictionary message) |

## Editing

| Feature | Keys / devhook | GTK module | GPUI module | Status | Checked by |
|---|---|---|---|---|---|
| Undo / redo | Ctrl+Z / Shift+Ctrl+Z | editor | editor, history | done | `history::tests` (GTK word grouping, Persian, Backspace/Delete, saved point); `04-shots/07`–`10` |
| Select all | Ctrl+A | editor | editor | wip | bound; not driven in a flow yet |
| Cut / copy / paste | Ctrl+X / Ctrl+C / Ctrl+V | editor | editor | wip | bound, plus Shift+Delete/Ctrl+Insert/Shift+Insert and middle-click primary; in gamescope Ctrl+X cuts but Ctrl+V and middle-click paste nothing (no clipboard there?), `flow4.sh`, `38`; check on the desktop |
| Emoji | Ctrl+. | editor (GTK built-in) | #04 | todo | |
| Word and line moves, selection | arrows, Ctrl+arrows, Home/End | editor | editor, words | done | `words::tests` (ZWNJ words); `04-shots/01`–`06` (double/triple click, drag, shift-click, Ctrl+← in RTL), `31`–`39` (wheel, Page Up/Down, Ctrl+Home/End, Home/End of a wrapped row, ↓ keeps x); Ctrl+← → follow the screen in RTL as GtkSourceView 5.22's `move_cursor_words` does (checked in its source) |
| Input methods (IME) | — | editor | editor | wip | composition is one undo step in code; no real input method used yet |
| Persian and right-to-left text: direction per paragraph | — | editor, render | editor, lines, bidi | wip | `04-shots/01`–`11`; open bug: digits at the start of an RTL line are not drawn (cosmic-text 0.19, `bidi::leading_digits`, ignored test) |
| Syntax highlighting of code files | — | editor (GtkSourceView) | syntax | done | `syntax::tests`; `06-shots/01`–`08` (5 languages, 5 themes, a user theme), `11`–`12` (typing), `15`–`16` (large files); typing, scrolling and open gates on a 1 MB `.rs`: `06-shots/gates.jsonl`. No TOML grammar in syntect's set; TypeScript is read as JavaScript |

## Rendered view

| Feature | Keys / devhook | GTK module | GPUI module | Status | Checked by |
|---|---|---|---|---|---|
| Follow a link | Click | render, core/links, core/vault | #11 | todo | |
| Tick a checkbox | Click | render | #11 | todo | |
| Search for a #tag | Click | render | #11 | todo | |
| Fold or unfold a callout | Click its title | render, paper | #11 | todo | |
| Copy a code block | Click | render | #11 | todo | |
| Edit the source | Double-click | render, window | #11 | todo | |
| Embeds (`![[Note]]`, `![[Note#Heading]]`) | — | render, core/markdown | blocks (Live Preview), #11 | wip | Live Preview: bar, name and the note's paragraphs styled (`09-shots/08`); blocks inside it, and the rendered view: #11 |
| Coloured code blocks | — | render (GtkSourceView) | #11 | todo | Live Preview: box and left to right done (`09-shots/08`); colours not yet (`syntax.rs` colours whole code files only) |

## Markdown and Live Preview

| Feature | Keys / devhook | GTK module | GPUI module | Status | Checked by |
|---|---|---|---|---|---|
| Headings, bold, italic, strike, highlight, inline code styled | — | style, core/style | markdown, editor | done | `markdown::tests`; `08-shots/flow1.sh` (`02-…png`; `03-…png`: Persian, right-to-left colours). Persian italic stays upright (Vazirmatn has no italic; Pango slants it) |
| Markup hidden except on the lines being edited | — | style, core/style | markdown, editor | done | `style::hidden`/`fences` themselves; `markdown::tests` (selection lines, code block, RTL caret and clicks); `08-shots/flow1.sh` `03`–`08`; gates in `08-shots/gates.jsonl` |
| Links, tags and colour chips styled | — | style, paper, core/style | markdown, editor | done | `markdown::tests`; `08-shots/02-…png`. Following a link: `flow1.sh` `09`–`10` (Ctrl+click, asks to save first), `flow2.sh` `20`–`22` (click off the caret's line, lands on the heading); found through the folder's vault by path, name or alias (`core::vault` `find` test; `13-shots/flow2.sh` `21`–`22`: `[[Sicily]]` opens `Trips/Sicily.md`, Ctrl+click in a new tab); a #tag click opens the folder search on it (`flow2.sh` `23`) |
| Obsidian comments and block ids | — | core/obsidian | markdown | done | `08-shots/02-…png` (`%%comment%%` dim italic, `^block-id` hidden) |
| Callouts and quotes drawn (box, bar, title) | — | paper, core/style | blocks, markdown, editor | done | `09-shots/flow1.sh` `01` (callout box and bold title, quote bar, a Persian quote's bar on the right); `flow2.sh` `07` (caret in the callout: its source shows); gates in `09-shots/gates.jsonl` |
| Checkboxes, bullets and rules drawn | — | paper, core/style | blocks, markdown, editor | done | `blocks::tests` (box on its brackets in either direction, hit-testing, the tick); `09-shots/flow2.sh` `02`–`05`: a click toggles, the caret stays, each toggle one undo step. A ticked Persian task reads left to right, as in GTK (`20-gtk-persian-tasks.png`) |
| Tables drawn | — | paper, render, core/tables | blocks, editor | done | `blocks::tests::table_columns_…` (widths, column alignment, Persian cells to the right); `09-shots/01` (bold header, rules), `06` (caret in the table: source). Cells show formulas and pictures as written (#11) |
| Pictures drawn, with Obsidian sizes | — | paper, render, core/markdown | blocks, editor | done | `blocks::tests::pictures_…` (720 px cap, `\|300`, `\|WxH`, shrunk in a row, web pictures not loaded, as GTK); `09-shots/01`, `08` (a block picture, a picture under its line). Loaded off the UI thread (GPUI's image loader); found beside the note only (vault: #13) |
| Formulas (`$…$`, `$$…$$`) | — | math via core/math, paper | blocks, markdown, editor | done | `09-shots/01` (inline, its source squeezed to the drawing's width; a centred formula block), raised and lowered runs from `core/math` |
| Mermaid flowcharts and state diagrams | — | flowchart, core/flowchart, core/state | diagrams/flowchart | done | `10-shots/flow1.sh` `01`–`04` (every shape and line, subgraphs, Persian labels) beside GTK's `20`, `21`, `23`; `flow2.sh` `11` (a wide chart shrunk to fit, a wrapped Persian label); `flow1.sh` `10` (the caret entering shows the source); `diagrams::tests`, `diagrams::flowchart::tests` |
| Mermaid sequence diagrams | — | sequence, core/sequence | diagrams/sequence | done | `10-shots/flow1.sh` `02`–`03` (an actor, every arrow, notes, frames, numbers) beside GTK's `22`; `flow2.sh` `11` (Persian names) |
| Mermaid Gantt charts | — | gantt, core/gantt | diagrams/gantt | done | `10-shots/flow1.sh` `04`–`05` beside GTK's `25`; `flow3.sh` `31` (a dark theme) |
| Mermaid class diagrams | — | classes, core/classes | diagrams/classes | done | `10-shots/flow1.sh` `04` (compartments, every UML end, counts, a note, a namespace) beside GTK's `24`; other Mermaid kinds (`pie`) stay code, as in GTK (`05`) |
| Front matter kept as written | — | core/markdown | markdown | done | `markdown::tests::front_matter_stays_as_written` |

## Themes and look

| Feature | Keys / devhook | GTK module | GPUI module | Status | Checked by |
|---|---|---|---|---|---|
| 21 built-in themes | — | theme, core/palettes | theme | done | `theme::tests`; `03-shots/1-nord-serif.png` |
| System theme: follows the GTK colours | — | theme, core/gtkcolors | theme | done | `theme::tests`; `03-shots/3-system-gtk.png`, `4d-system-gtk-rewritten.png` (live) |
| User themes in `~/.config/nevis/themes`, followed live | — | theme, core/palettes | theme | done | `theme::tests`; `03-shots/4a`–`4c` (rewritten by rename, added, chosen) |
| Body and code fonts from settings | — | theme | theme, editor | done | `theme::tests`; `03-shots/1-nord-serif.png`, `2-txt-mono.png` |

## Settings: Appearance

| Feature | Keys / devhook | GTK module | GPUI module | Status | Checked by |
|---|---|---|---|---|---|
| Mode: dark or light | Settings | prefs, theme | #17 | todo | |
| Theme tiles, Open folder (themes folder with README) | Settings | prefs | #17 | todo | |
| Text color, kept readable | Settings | prefs, core/color | #17 | todo | |
| Font | Settings | prefs | #17 | todo | |
| Code font | Settings | prefs | #17 | todo | |
| Size | Settings | prefs, core/settings | #17 | todo | |
| Width: full or centered | Settings | prefs, core/settings | #17 | todo | |

## Settings: Writing

| Feature | Keys / devhook | GTK module | GPUI module | Status | Checked by |
|---|---|---|---|---|---|
| Wrap long lines | Settings | prefs, core/settings | #17 | todo | |
| Line numbers | Settings | prefs, core/settings | #17 | todo | |
| Continue lists on Enter | Settings | prefs, core/settings | #17 | todo | |
| Check spelling | Settings | prefs, spelling | #17, #18 | wip | `spelling::ToggleSpellCheck` and `Editor::set_spell_check` (`18-shots/flow1.sh` `02`, `03`); the Settings switch is #17 |
| Save automatically | Settings | prefs, editor | #17 | todo | |
| Files open: rendered or as source | Settings | prefs, core/settings | #17 | todo | |
| Edit as: Live Preview or source | Settings | prefs, core/settings | #17 | todo | |
| Single line breaks: shown or joined | Settings | prefs, render | #17 | todo | |

## Settings: Windows and tabs, About

| Feature | Keys / devhook | GTK module | GPUI module | Status | Checked by |
|---|---|---|---|---|---|
| Files opened from outside go in a tab or a window | Settings | prefs, window | #17 | todo | |
| Show the tab bar with two tabs or always | Settings | prefs, window | #17 | todo | |
| Settings window: side menu, click-to-close, × button, Esc | Settings | prefs | #17 | todo | |
| About page: version, links, credits | Settings | prefs | #17 | todo | |

## Running nevis

| Feature | Keys / devhook | GTK module | GPUI module | Status | Checked by |
|---|---|---|---|---|---|
| One nevis per app id; files go to the running one | `nevis <file>` | launcher, main | #15 | todo | |
| systemd user service keeps nevis ready | `nevis.service` | main | #15 | todo | |
| Separate test instance | `NEVIS_APP_ID` | main | main | done | `dev.shirvani.NevisFirstLight` on a workspace out of view, unfocused; settings away from the real ones with `XDG_CONFIG_HOME`, as GTK |
| Accessibility: roles and names, editor read by Orca | — | all | #21 | todo | |

## Developer hooks

| Feature | Keys / devhook | GTK module | GPUI module | Status | Checked by |
|---|---|---|---|---|---|
| Time to first frame, then quit | `NEVIS_BENCH=1`, `NEVIS_T0` | devhooks | #03 | todo | |
| Timing runs | `NEVIS_BENCH=open\|type\|type-frames\|scroll\|idle` (`--features bench`) | devhooks | app/bench (#01) | todo | |
| Open the 1 MB note rendered in timing runs | `NEVIS_BENCH_RENDERED` | devhooks | #03 | todo | |
| Picture of the window, then quit | `NEVIS_SNAPSHOT=out.png` | devhooks | devhooks | done | `03-shots/run.sh` (headless gamescope only) |
| Actions to run first | `NEVIS_ACTIONS=win.reading,…` | devhooks | #03 | todo | |
| Type text and keys | `NEVIS_TYPE=text` (`{Tab}`, `{Enter}`, `{Line:N}`…) | devhooks | #03 | todo | |
| Paste an image | `NEVIS_PASTE_IMAGE=file.png` | devhooks | #03 | todo | |
| Wait before typing / settle before the picture | `NEVIS_WAIT=ms`, `NEVIS_SETTLE=ms` | devhooks | devhooks | wip | before the picture only; defaults exercised |
| Keep the session in test runs | `NEVIS_SESSION=1` | devhooks, core/session | #03 | todo | |
| Checkpoints and time to text on screen | `NEVIS_TRACE=1` | devhooks | #03 | todo | |
| Control file: quit, picture (GPUI only, loom's protocol) | `NEVIS_CONTROL=file` (`quit`, `snap:<png>`) | — | devhooks | done | `03-shots/run.sh` step 4 |

# GPUI parity checklist

Every user-visible feature of the GTK app (0.3.0), and where it stands in nevis on GPUI (`nevis-app`; `nevis-gpui` up to 0.4.0). The
switch to GPUI needs each row `done`, or marked `later` or `dropped` by the maintainer.

Seeded from GTK nevis at v0.3.0: `src/help.rs` (every shortcut), the README's Features, `src/prefs.rs` (pages and
settings) and `src/devhooks.rs` (developer hooks).

- **GPUI module:** the ticket that builds it (`#05`) until the module exists.
- **Status:** `todo`, `wip`, `done`, `later` (after the switch) or `dropped`.
- **Checked by:** the test, flow or manual check that shows it works in `nevis-app`.
- Shared code lives in `core/` (`nevis-core`); a GTK module named `core/…` is used as is.
  `core/`, `libnevis/` and `vendor/` (with `vendor/PATCHES.md`) now live in the libnevis
  repository (<https://github.com/Soheil7799/libnevis>); the paths below are into it.

## File

| Feature | Keys / devhook | GTK module | GPUI module | Status | Checked by |
|---|---|---|---|---|---|
| New note (named, in a folder window) | Ctrl+N | window | tabs/notes, ask | done | `14-shots/flow3.sh` `41`–`43` (asks with a free name, makes and opens it, a taken name says why); the sidebar's "+" does the same; templates come from their own command, as in GTK (row below) |
| New note from a template | palette: `win.new-from-template` | window, core/templates | tabs/extras, palette, tabs/notes | done | `tabs::extras::tests` (templates folder from Obsidian's settings or a templates subfolder, three levels down, sorted; `{{title}}`/`{{date}}`/`{{time}}` filled, caret at `{{cursor}}`); `20-shots/flow1.sh` `03`–`06` (listed in a picker, name asked, made in the open note's folder, caret at `{{cursor}}`) |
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
| Session restore (windows, tabs, views, cursor) | — | window, core/session | tabs, core/session | wip | tabs, tab in front, cursor: `12-shots/flow1.sh` `14`–`16` (files given join the session), `flow2.sh` `23` (scrolled to the caret); same file format as GTK; several windows come back as one (as GTK); rendered and side-by-side views restored: `11-shots/flow1.sh` `14`; sidebar folder kept and shown again: `13-shots/flow1.sh` `13` |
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
| Context menu | Right-click, Shift+F10 | editor, window | editor/spelling, tabs/notes | done | sidebar rows: row below; editor: one menu, spelling's corrections, Add and Ignore first on a misspelled word, then Cut/Copy (with a selection), Paste, Select All, Make Link (Markdown), New Tab, Open, Open Folder, Save, Save As, Find, Keyboard Shortcuts, About, and the languages with spelling on: `20-shots/flow2.sh` `22`–`24` (Select All run from it). Cut/Copy left out rather than greyed; Export, Print and the views join with #11, #19 |
| Prompts (name a note, confirm) | — | prompt | prompt, ask | done | every `window.prompt` is nevis's themed dialog (`cx.set_prompt_builder`): `prompt::tests` (Esc = Cancel or the first answer, Tab and arrows go round); `14-shots/flow2.sh` `20`–`30` (unsaved changes: Save focused, Tab, Esc cancels, ← Enter = Don't Save; a save error in full; changed on disk: Esc keeps mine; overwrite: Esc, then Enter overwrites); name question: `ask::tests`, `flow3.sh` `41`, `43`, `45` |

## View

| Feature | Keys / devhook | GTK module | GPUI module | Status | Checked by |
|---|---|---|---|---|---|
| Rendered view ⇄ source | Ctrl+E | render, window | editor/reading, rendered, tabs/views | done | Live Preview with no line edited, read-only, no caret; the same text and scroll serve both, so the place is kept: `11-shots/flow1.sh` `07`–`08`, `flow2.sh` `20`–`22` (10k-line note); a caret scrolled away comes to the top line (`rendered::tests::leaving_…`). Markdown files open rendered (as GTK; `01`). ↑ ↓ Page Up/Down scroll. Ctrl+E on the 1 MB note paints in 11–39 ms (release, `flow2.sh`, 12 switches); scrolling the rendered 10k-line notes: 0.00–0.26 % of frames > 25 ms (`gates.py`, `11-shots/gates.jsonl`) |
| Source and rendered view side by side | Ctrl+Alt+E | window | tabs/views, editor/reading | done | `11-shots/flow1.sh` `12`, `13` (the rendered half takes the typing 300 ms after it pauses, only what changed: `reading::tests::the_rendered_half_…`; follows the source's top paragraph), `13b` (a box ticked there ticks the source), `14` (restored), `15` (Ctrl+E: rendered alone, as GTK) |
| Folder sidebar | Ctrl+B | sidebar, core/listing | sidebar, tabs/folder | done | `sidebar::tests`; `13-shots/flow1.sh` `01`–`04` (folders first, hidden and non-text files left out, open file highlighted with its folders opened, Up/Left keys), `14`–`15` (Ctrl+B), `16` (follows the disk). Fixed width (GTK's pane drags) |
| Sidebar: new note here, rename (links follow), move to trash, show in file manager | right-click a file | sidebar, window, core/vault | tabs/notes, tabs/extras, menu, core/trash | done | `14-shots/flow3.sh` `44`–`48` (menu by right-click, rename with the tab following, trash asks and moves it to the freedesktop trash: `core::trash::tests`); links follow after asking, as GTK: `tabs::extras::tests::the_notes_linking_to_a_renamed_one_are_found_and_follow_it`, `20-shots/flow2.sh` `27`, `28` (open tabs with unsaved changes get it in the tab: code only); Show in File Manager is GPUI's `reveal_path` (the portal's OpenDirectory, the file selected, as GTK's `open_containing_folder`): `tabs::notes::tests::show_in_file_manager_reveals_the_row_itself` and `26` (shown, never run in a test); Shift+F10 on a row bound, not driven |
| Focus mode: only the paragraph being written | F11 | editor, window | #08 | todo | |
| Settings | Ctrl+, | prefs | prefs | done | its own 860 × 640 window, opened by Ctrl+, and the tab bar's gear: `17-shots/flow1.sh` `02`, `10` (reopens on the page it was on) |
| About nevis | palette: `win.about` | prefs | prefs, #14 | wip | the About page, and `prefs::open(Some(3), cx)` for the palette: `17-shots/x05-about.png`; the palette entry is #14 |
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
| Today's note (in a folder window) | Ctrl+D | window, core/daily | tabs/extras, clock | done | `tabs::extras::tests` (Obsidian's daily-notes folder and format, else a Daily/Journal subfolder), `core::daily::tests`; `20-shots/flow1.sh` `02` (made in Daily/ and opened); outside a folder window it says to open one |
| Make a link (or paste an address over words) | Ctrl+K | editor, core/links | editor, aids | done | `aids::tests` (Ctrl+K, pasted address); `07-shots/flow.sh` `12`; the paste half not driven (no clipboard in gamescope) |
| Paste a screenshot (saved in attachments/) | Ctrl+V | editor, core/attachments | editor/attach | done | `core::attachments::tests`; `20-shots/flow2.sh` `20` (devhook `clip-image:`: headless gamescope hands an app nothing it copied itself, so the real clipboard read is code only); a note with no file keeps it aside until its first save (`settle`, code only: the save dialog isn't driven) |
| Drop a file to attach it | drag and drop | editor, core/attachments | editor/attach | done | new here (GTK nevis only pasted): copied into attachments/ under a free name, linked as a picture or by name: `core::attachments::tests::a_dropped_file_is_copied_in_under_a_free_name_and_linked_by_kind`; `20-shots/flow2.sh` `21` (devhooks `drag-file:`/`drop-file:`, right after typing: needed a GPUI fix, `vendor/PATCHES.md`); linked at the caret, not where dropped |
| Complete `[[links]]`, #tags, `> [!callouts]` | Enter / Tab | complete, core/names | editor/complete, core/complete | done | `core::complete::tests` (what is typed; notes ranked with folders for a shared name, aliases, today's note by its word, tags most used first, callouts, headings); `20-shots/flow1.sh` `07`–`15` (`[[`, closed with `]]`, `[[note#`, alias, `#tag`, ↓, Esc, `> [!`) |
| Next / previous table cell, new row | Tab / Shift+Tab / Enter | editor, core/tables | editor, aids | done | `aids::tests` (cells, new row, leaving on an empty row, indent kept, off in code); `07-shots/05`–`07`; table commands are actions for the palette (#14) |
| Lists, checklists and quotes continue on Enter | Enter | editor, core/lists | editor, aids | done | `aids::tests` (continue, end, outdent nested, off in code and front matter, setting off); `07-shots/01`–`04`, `08` (Persian), one undo step (`03`) |
| GtkSourceView aids: auto-indent, Tab to a stop / indent lines, Shift+Tab, smart Backspace and Ctrl+Backspace, Alt+↑ ↓ move lines, Shift+Enter plain break | Enter, Tab, Shift+Tab, Backspace, Alt+↑ ↓ | editor (GtkSourceView) | editor, aids | done | `aids::tests`; `07-shots/04`, `09`–`11`; Alt+← → (move words), Ctrl+Shift+A/X (numbers), Ctrl+% (bracket) not ported |
| Backlinks under the rendered note | — | render, core/backlinks | rendered, editor/reading | done | `rendered::tests::backlinks_…` (aliases, Persian, the lines); `11-shots/flow1.sh` `02` ("Linked from 2 notes", in a folder window as GTK), `03` (a click opens the note), `05` |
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
| Follow a link | Click | render, core/links, core/vault | editor, tabs/folder | done | `11-shots/flow1.sh` `04` (a wiki link, through the vault), `05` (an embed's box opens its note at the heading). Web links not clicked in flows |
| Tick a checkbox | Click | render | editor | done | `11-shots/flow1.sh` `10`, `13b` |
| Search for a #tag | Click | render | editor, tabs/folder | done | `11-shots/flow1.sh` `10c` |
| Fold or unfold a callout | Click its title | render, paper | #11 | todo | |
| Copy a code block | Click | render | #11 | todo | |
| Edit the source | Double-click | render, window | editor/reading | done | `11-shots/flow1.sh` `09` (caret where clicked) |
| Embeds (`![[Note]]`, `![[Note#Heading]]`) | — | render, core/markdown | blocks, editor/reading | done | Found beside the note, else through the vault (`rendered::tests::embeds_and_pictures_…`); tables, formulas and pictures drawn inside (`11-shots/c0-opened`, `flow1.sh` `01`); two deep: its name only (as GTK). Checkboxes and inline formulas inside show as written |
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
| Pictures drawn, with Obsidian sizes | — | paper, render, core/markdown | blocks, editor | done | `blocks::tests::pictures_…` (720 px cap, `\|300`, `\|WxH`, shrunk in a row, web pictures not loaded, as GTK); `09-shots/01`, `08` (a block picture, a picture under its line). Loaded off the UI thread (GPUI's image loader); found beside the note, else through the vault (`rendered::tests::embeds_and_pictures_…`, `11-shots/c0-opened`) |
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
| The page as a rounded panel in the frame (0.3.0's look) | — | theme, window | tabs | done | `16-shots/look.sh`: `01-gtk-0.3.0` beside `02-gpui-island`; `smoke.sh` `27` (Gruvbox Dark), `30c` (find bar side by side) |

## Settings: Appearance

| Feature | Keys / devhook | GTK module | GPUI module | Status | Checked by |
|---|---|---|---|---|---|
| Mode: dark or light | Settings | prefs, theme | prefs/look | done | `prefs::look::tests` (partner and back, the last chosen of each mode, Adwaita for others); `17-shots/flow1.sh` `03` |
| Theme tiles, Open folder (themes folder with README) | Settings | prefs | prefs | done | `prefs::look::tests` (listing order, copies named apart, README written when the folder is made; never opened in tests); `17-shots/flow1.sh` `04`; `flow2.sh` `26` (themes added while open show at once), `27` (the choice moves between two themes of the same colours) |
| Text color, kept readable | Settings | prefs, core/color | prefs | done | a card with the theme's colours and a #rrggbb field (GPUI has no colour dialog): `17-shots/flow1.sh` `05`, `07`, `08` |
| Font | Settings | prefs | prefs | done | a card listing the system's families, found by typing: `17-shots/flow2.sh` `29`–`31` |
| Code font | Settings | prefs | prefs | done | monospaced families only (measured: GPUI tells no spacing): `17-shots/flow1.sh` `06`, `07`, `09` (the code block) |
| Size | Settings | prefs, core/settings | prefs, editor | done | every open editor follows: `17-shots/flow1.sh` `04`, `08`, `09`; `flow2.sh` `31` (7 pt) |
| Width: full or centered | Settings | prefs, core/settings | prefs, editor | done | 60 ems of the text size, as GTK's `side_margin`: `17-shots/flow2.sh` `31` |

## Settings: Writing

| Feature | Keys / devhook | GTK module | GPUI module | Status | Checked by |
|---|---|---|---|---|---|
| Wrap long lines | Settings | prefs, core/settings | prefs | wip | the switch saves it; the GPUI editor always wraps (no horizontal scroll yet) |
| Line numbers | Settings | prefs, core/settings | prefs, editor | done | every editor follows, Ctrl+Shift+L too: `17-shots/flow1.sh` `11`, `12` |
| Continue lists on Enter | Settings | prefs, core/settings | prefs, aids | done | read at each Enter (`aids::tests`, setting off); the switch: `17-shots/x03-writing.png` |
| Check spelling | Settings | prefs, spelling | prefs, spelling | done | `spelling::ToggleSpellCheck` and `Editor::set_spell_check` (`18-shots/flow1.sh` `02`, `03`); the Settings switch, every editor following: `17-shots/flow1.sh` `11`, `12`, `17` (after a restart) |
| Save automatically | Settings | prefs, editor | prefs, editor | done | a second after the text last changed, new notes left alone: `17-shots/flow2.sh` `24` (the flow prints the file) |
| Files open: rendered or as source | Settings | prefs, core/settings | prefs, #11 | wip | the choice saves it; the rendered view is #11 |
| Edit as: Live Preview or source | Settings | prefs, core/settings | prefs, editor | done | every editor restyles: `17-shots/flow2.sh` `23`, `24` |
| Single line breaks: shown or joined | Settings | prefs, render | prefs, #11 | wip | the choice saves it; it applies to the rendered view, #11 |

## Settings: Windows and tabs, About

| Feature | Keys / devhook | GTK module | GPUI module | Status | Checked by |
|---|---|---|---|---|---|
| Files opened from outside go in a tab or a window | Settings | prefs, window | prefs, main | done | the choice saves it (`17-shots/x04-windows.png`), read when files arrive (`main.rs`; from a running nevis: #15) |
| Show the tab bar with two tabs or always | Settings | prefs, window | prefs, tabs | done | `17-shots/flow2.sh` `20`, `21` |
| Settings window: side menu, click-to-close, × button, Esc | Settings | prefs | prefs | done | a click in a nevis window closes it and goes on (capture phase, never on focus): `17-shots/flow1.sh` `08`; Esc `12`; × `16`; Ctrl+PgDn/PgUp `13`, `15`; Alt+1…4 `x03`–`x05`; Tab through the controls, ring visible `14`; saved in GTK nevis's files and read back `17`, `core::settings::tests` |
| About page: version, links, credits | Settings | prefs | prefs | done | `17-shots/x05-about.png`; the links are never clicked in flows |

## Running nevis

| Feature | Keys / devhook | GTK module | GPUI module | Status | Checked by |
|---|---|---|---|---|---|
| One nevis per app id; files go to the running one | `nevis <file>` | launcher, main | instance, service, tabs/outside, launch (`nevis`) | done | `instance.rs` tests (protocol, oversize, bad paths, stale socket, timeout, 0700 folder); `15-shots/flow1.sh` `01`–`07`: hand-over in ~1.5 ms (debug), relative paths, `nevis-app` again hands over and exits, bad requests refused, crash's socket replaced. Front window: `activate_window` without the launcher's activation token (see `tabs/outside.rs`) |
| systemd user service keeps nevis ready | `nevis.service` | main | service (`--service`), `data/nevis.service.in`, `app/install.sh` | wip | `15-shots/flow1.sh` `08`–`12`: starts with no window, a plain launch restores the session, closing the window keeps it running, SIGTERM keeps tabs and unsaved text, the next start brings them back. Unit and install script not run here (no systemctl) |
| Separate test instance | `NEVIS_APP_ID` | main | main | done | `dev.shirvani.NevisFirstLight` on a workspace out of view, unfocused; settings away from the real ones with `XDG_CONFIG_HOME`, as GTK |
| Accessibility: roles and names, editor read by Orca | — | all | #21 | todo | |

## Developer hooks

| Feature | Keys / devhook | GTK module | GPUI module | Status | Checked by |
|---|---|---|---|---|---|
| Time to first frame, then quit | `NEVIS_BENCH=1`, `NEVIS_T0` | devhooks | #03 | todo | |
| Timing runs | `NEVIS_BENCH=open\|type\|type-frames\|scroll\|idle` (`--features bench`) | devhooks | app/bench (#01) | todo | |
| Open the 1 MB note rendered in timing runs | `NEVIS_BENCH_RENDERED` | devhooks | devhooks | done | `11-shots/gates.py` (open and scroll rendered) |
| Picture of the window, then quit | `NEVIS_SNAPSHOT=out.png` | devhooks | devhooks | done | `03-shots/run.sh` (headless gamescope only) |
| Actions to run first | `NEVIS_ACTIONS=win.reading,…` | devhooks | #03 | todo | |
| Type text and keys | `NEVIS_TYPE=text` (`{Tab}`, `{Enter}`, `{Line:N}`…) | devhooks | #03 | todo | |
| Paste an image | `NEVIS_PASTE_IMAGE=file.png` | devhooks | #03 | todo | |
| Wait before typing / settle before the picture | `NEVIS_WAIT=ms`, `NEVIS_SETTLE=ms` | devhooks | devhooks | wip | before the picture only; defaults exercised |
| Keep the session in test runs | `NEVIS_SESSION=1` | devhooks, core/session | #03 | todo | |
| Checkpoints and time to text on screen | `NEVIS_TRACE=1` | devhooks | #03 | todo | |
| Control file: quit, picture (GPUI only, loom's protocol) | `NEVIS_CONTROL=file` (`quit`, `snap:<png>`) | — | devhooks | done | `03-shots/run.sh` step 4 |

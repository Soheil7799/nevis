//! The prose editor: one rope buffer, soft wrap to the window's width, a direction per paragraph,
//! a caret and selection through mixed Persian and English, IME input, and Live Preview of
//! Markdown inline (styled as GTK nevis, markup hidden away from the lines being edited, links
//! followed; `markdown.rs`) and its blocks (`blocks.rs`): panels behind, marks over the text,
//! and whole blocks drawn in place of their lines, which keep no height of their own.
//!
//! Only the paragraphs in view are shaped and drawn (plus one above and one below, so ↑ and ↓
//! always land on a laid-out row). Scrolling keeps an anchor (the top paragraph and how far it
//! is scrolled into), so a 1 MB note is never laid out whole; wrapped heights are cached per
//! paragraph for the scroll walk. Caret and hit-testing come from `lines::Lines` (bidi-aware),
//! one paragraph at a time.
//!
//! The input handling follows Zed's GPUI `examples/input.rs` by way of loom's
//! `ui/src/text_input.rs` (loom commit c8f5995; Apache-2.0 for Zed's part, Copyright Zed
//! Industries, Inc., licence in `vendor/zed/LICENSE-APACHE`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use futures::StreamExt;
use gpui::EventEmitter;
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, Font, FontStyle, FontWeight, GlobalElementId,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad,
    Pixels, Point, PromptLevel, ScrollEvent, ShapedLine, StrikethroughStyle, Style, Subscription,
    Task, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, WrappedLine, actions, div,
    fill, point, prelude::*, px, relative, size,
};
use notify::Watcher;
use ropey::Rope;
use unicode_segmentation::UnicodeSegmentation;

use crate::autoscroll;
use crate::bench::Bench;
use crate::blocks::{self, Drawing, Formula, Paint};
use crate::file::{self, Disk, Stamp};
use crate::history::{History, Intent, Selection};
use crate::lines::Lines;
use crate::markdown::{self, Styling, View};
use crate::syntax::Highlights;
use crate::theme::{self, hsla};
use crate::Options;
use crate::{aids, bidi, fonts, gutter, motion, words};
use nevis_core::color::Rgb;
use nevis_core::links;
use nevis_core::style::{self, Block, Kind, Mark};
use nevis_core::tables;

mod attach;
mod caret;
#[cfg(test)]
mod pointer_tests;
#[cfg(test)]
mod motion_tests;
mod complete;
mod find;
mod goto;
mod kept;
mod reading;
mod scroll;
mod spelling;
#[cfg(all(test, feature = "vault", feature = "preview"))]
mod vault_tests;
#[cfg(feature = "spell")]
pub use spelling::add_word;

actions!(
    libnevis,
    [
        /// Deletes the selection, or the character before the caret.
        Backspace,
        /// Deletes the selection, or the character after the caret.
        Delete,
        /// Deletes from the caret to the start of the word before it.
        DeleteWordBack,
        /// Deletes from the caret to the end of the word after it, or only the line break or
        /// the blanks there.
        DeleteWordForward,
        /// One character left on screen.
        Left,
        /// One character right on screen.
        Right,
        /// One row up.
        Up,
        /// One row down.
        Down,
        /// Extends the selection one character left.
        SelectLeft,
        /// Extends the selection one character right.
        SelectRight,
        /// Extends the selection one row up.
        SelectUp,
        /// Extends the selection one row down.
        SelectDown,
        /// One word left on screen (forward in a right-to-left paragraph).
        WordLeft,
        /// One word right on screen.
        WordRight,
        /// Extends the selection one word left.
        SelectWordLeft,
        /// Extends the selection one word right.
        SelectWordRight,
        /// To the start of the paragraph, or of the one before.
        ParagraphUp,
        /// To the end of the paragraph, or of the one after.
        ParagraphDown,
        /// To the start of the wrapped row.
        Home,
        /// To the end of the wrapped row.
        End,
        /// Extends the selection to the start of the wrapped row.
        SelectHome,
        /// Extends the selection to the end of the wrapped row.
        SelectEnd,
        /// To the start of the note.
        NoteStart,
        /// To the end of the note.
        NoteEnd,
        /// Extends the selection to the start of the note.
        SelectNoteStart,
        /// Extends the selection to the end of the note.
        SelectNoteEnd,
        /// One screen up.
        PageUp,
        /// One screen down.
        PageDown,
        /// Extends the selection one screen up.
        SelectPageUp,
        /// Extends the selection one screen down.
        SelectPageDown,
        /// Selects the whole note.
        SelectAll,
        /// A line break; in Markdown it continues a list or quote, or adds a table row.
        Enter,
        /// A line break only: no list continued, no indent.
        Newline,
        /// The next table cell, a list item nested, spaces to the next tab stop, or the selected
        /// lines indented.
        Tab,
        /// The previous table cell, or one indent off the lines.
        Outdent,
        /// The caret's lines (or the selected ones) swap with the line above.
        MoveLinesUp,
        /// The caret's lines (or the selected ones) swap with the line below.
        MoveLinesDown,
        /// Makes a Markdown link of the selection, or an empty one.
        MakeLink,
        /// Adds a column to the caret's table.
        TableAddColumn,
        /// Deletes the caret's table column.
        TableDeleteColumn,
        /// Aligns the caret's table column left.
        TableAlignLeft,
        /// Centers the caret's table column.
        TableAlignCenter,
        /// Aligns the caret's table column right.
        TableAlignRight,
        /// Undoes the last edit.
        Undo,
        /// Redoes the last undone edit.
        Redo,
        /// Copies the selection.
        Copy,
        /// Cuts the selection.
        Cut,
        /// Pastes the clipboard at the caret.
        Paste,
        /// Asks the host to save the note (`Event::SaveRequested`).
        Save,
        /// Saves under a new name, asked for in the file dialog.
        SaveAs,
        /// Shows or hides the line numbers (Settings → Line numbers).
        ToggleLineNumbers,
    ]
);

/// Space left and right of the text column, and above the first paragraph.
const PAD: Pixels = px(40.);

/// How much larger a heading of each level is drawn (index 0: a paragraph), as GTK nevis's.
pub const HEADING_SCALE: [f32; 7] = [1.0, 1.6, 1.3, 1.12, 1.0, 1.0, 0.9];
/// Notes up to this size are styled before the frame that shows an edit; larger ones in the
/// background (a 1 MB note takes about 20 ms to parse), their styling moved along meanwhile.
const STYLED_AT_ONCE: usize = 128 * 1024;

/// One paragraph as last laid out, in screen coordinates.
struct Shown {
    line: usize,
    /// Its first byte in the buffer, and its length there (without the '\n').
    start: usize,
    len: usize,
    top: Pixels,
    height: Pixels,
    line_height: Pixels,
    view: Rc<View>,
    lines: Rc<Lines>,
    /// GPUI's shaping it was laid out from: one while its glyphs stay where they are.
    shaped: Arc<gpui::LineLayout>,
    /// In a block drawn whole: no text shows.
    drawn: bool,
}

/// A paragraph shaped for drawing.
struct Shaped {
    view: Rc<View>,
    line: WrappedLine,
    line_height: Pixels,
    /// Room under its text: for the pictures under it, or (with no text) its block's drawing.
    extra: Pixels,
    /// The first line of a block drawn whole: the drawing (its other lines have no height).
    drawing: Option<Rc<Drawing>>,
    drawn: bool,
    /// Pictures drawn in a row under its text, as big as they are drawn.
    pictures: Vec<(Arc<gpui::RenderImage>, gpui::Size<Pixels>)>,
    /// Room under it all: under the rendered note's last line, the notes linking to it.
    under: Pixels,
}

impl Shaped {
    fn height(&self) -> Pixels {
        self.line.size(self.line_height).height + self.extra + self.under
    }
}

/// Drawings by a block's kind and source (none where it can't be drawn).
type Drawings = HashMap<(Block, String), Option<Rc<Drawing>>>;

/// A picture Live Preview shows, loaded in the background (GPUI's image loader).
enum Picture {
    Loading,
    Loaded(Arc<gpui::RenderImage>),
    Failed,
}

/// What the editor asks of its host (the window around it). The editor never opens URLs or
/// other files, picks paths or writes settings itself: it sends one of these and the host acts.
///
/// ```
/// use gpui::{Context, Entity, Window};
/// use libnevis::editor::{Editor, Event};
///
/// struct Host;
///
/// impl Host {
///     // Subscribed with `cx.subscribe_in(&editor, window, Host::on_event)`.
///     fn on_event(&mut self, editor: &Entity<Editor>, event: &Event, window: &mut Window, cx: &mut Context<Self>) {
///         match event {
///             Event::SaveRequested => {
///                 editor.update(cx, |editor, cx| editor.save_now(window, cx));
///             }
///             Event::OpenUrl(url) => println!("the host opens {url}, if it wants to"),
///             _ => {}
///         }
///     }
/// }
/// ```
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Event {
    /// The text changed (typing, undo, a reload from disk).
    Edited,
    /// The text now differs from its file (`true`), or matches it again (`false`).
    DirtyChanged(bool),
    /// Ctrl+S: the host saves (nevis-editor calls `save_now`, which writes the file safely).
    SaveRequested,
    /// Save As (or Save of a note with no file yet): the host picks a path, starting in `dir`
    /// with `name` suggested, and hands it to `save_as_to`.
    SaveAsRequested {
        /// The folder the dialog starts in.
        dir: PathBuf,
        /// The file name suggested.
        name: String,
    },
    /// A web address (it has a scheme) was clicked: the host opens it, if it wants to.
    OpenUrl(String),
    /// The editor lost focus.
    FocusOut,
    /// Add to Dictionary: the host adds `word` to the personal word list of `language`, in
    /// `options().personal_dictionary_dir()` (`add_word` does it as GTK nevis did). Sent only
    /// when the options name that folder.
    AddWord {
        /// The dictionary's name (`en_GB`).
        language: String,
        /// The word to add.
        word: String,
    },
    /// Follow a link to a note or file (its path part, decoded: `Plans`, `Trips/Sicily.md`),
    /// found by the host (through its vault): in a tab of its own when `new_tab`.
    Link {
        /// The link's path part, decoded.
        target: String,
        /// The heading after `#`, if any.
        heading: Option<String>,
        /// Ctrl+click: in a tab of its own.
        new_tab: bool,
    },
    /// A #tag was clicked: search the folder for it.
    Tag(String),
    /// Open this file (a note linking here, under the rendered one): in a tab of its own when
    /// `new_tab`.
    Open {
        /// The file.
        path: PathBuf,
        /// Ctrl+click: in a tab of its own.
        new_tab: bool,
    },
    /// The rendered half of a side-by-side view, double-clicked here (a byte of its text, the
    /// source's too): the source to edit there.
    EditAt(usize),
    /// The rendered half of a side-by-side view: this checkbox (its "[ ]"'s bytes) clicked, to
    /// tick in the source.
    Tick(Range<usize>),
    /// The view scrolled (a rendered half beside it follows).
    Scrolled,
    /// The tab may close now (its unsaved changes were saved or let go).
    CloseRequested,
    /// The user changed this editor's options from its own menus or keys (line numbers, spell
    /// checking, the spelling language): `options()` has them. A host that shares options
    /// keeps them and passes them on.
    OptionsChanged,
}

impl EventEmitter<Event> for Editor {}

/// The editor: one note's text, drawn and edited. Hosted as an `Entity<Editor>` (`Render`,
/// `Focusable`, `EventEmitter<Event>`), in a window the host opens:
///
/// ```no_run
/// use std::path::PathBuf;
/// use gpui::{App, AppContext, WindowOptions};
/// use libnevis::editor::Editor;
/// use libnevis::{Options, Style};
///
/// fn open(cx: &mut App) {
///     let opened = cx.open_window(WindowOptions::default(), |window, cx| {
///         cx.new(|cx| Editor::new(PathBuf::new(), "# A new note", None, Style::default(), Options::default(), window, cx))
///     });
///     if let Err(err) = opened {
///         eprintln!("no window: {err}");
///     }
/// }
/// ```
pub struct Editor {
    focus: FocusHandle,
    /// The text.
    pub rope: Rope,
    /// Empty for a note not saved yet (no file).
    path: PathBuf,
    /// The selection, in bytes (empty: the caret).
    pub sel: Range<usize>,
    reversed: bool,
    /// The caret's offset when a click put it after the last letter of a row broken inside a
    /// word: drawn at that row's end, not the next row's start (the same offset).
    row_end: Option<usize>,
    marked: Option<Range<usize>>,
    /// An IME composition under way: where it started, the text it replaced and the selection
    /// before it, so the committed text is one undo step.
    compose: Option<(usize, String, Selection)>,
    history: History,
    /// Where ↑ ↓ and Page Up/Down aim, until another move or an edit.
    goal: Option<motion::Goal>,
    keep_goal: bool,
    /// The paragraph at the top of the view and how far it is scrolled up past the top.
    top_line: usize,
    top_offset: Pixels,
    /// Scrolling asked for since the last layout.
    pub pending_scroll: Pixels,
    /// Scroll so the caret shows on the next layout.
    reveal: bool,
    /// With `reveal`: the caret's row centred in the view (Go to Line).
    center: bool,
    /// With `reveal`: rows kept around the caret's (a match found).
    reveal_padded: bool,
    /// Page Up/Down: the screen point the caret goes to once the page has scrolled, and whether
    /// it selects, and whether it goes down.
    page_caret: Option<(Point<Pixels>, bool, bool)>,
    view_height: Pixels,
    /// The view's bottom on screen, at the last layout.
    view_bottom: Pixels,
    /// Each paragraph's wrapped height with its markup hidden, at `heights_width`, as last
    /// measured, and the shaping of those in view (`scroll.rs`).
    heights: scroll::Heights,
    heights_width: Pixels,
    /// The scrollbar's handle on the note's height and scroll.
    bar: scroll::NoteScroll,
    /// Long paragraphs' rows, kept while their shaping is (`kept.rs`).
    kept: kept::KeptLines,
    /// The bracket and quote pairs auto-close typed, whose closers a closer typed steps over.
    auto_closed: aids::AutoClosed,
    shown: Vec<Shown>,
    /// The text's version `shown` was laid out for: its offsets are stale once they differ.
    shown_version: u64,
    text_left: Pixels,
    selecting: bool,
    /// A drag held near or past the top or bottom edge: the point it selects to, the scroll
    /// per tick, and the timer scrolling.
    autoscroll: Option<(Point<Pixels>, Pixels, Task<()>)>,
    /// The point an autoscroll tick selects to once the layout has scrolled (as `page_caret`).
    drag_after_layout: Option<Point<Pixels>>,
    /// The caret on screen as the IME was last told it (kept while scrolled away). `None`
    /// until focused.
    ime_caret: Option<Bounds<Pixels>>,
    /// The caret's blink and its text runs for screen readers (`editor/caret.rs`).
    caret: caret::CaretState,
    /// What a drag selects by (1 characters, 2 words, 3 paragraphs) and the first click's range.
    drag: (usize, Range<usize>),
    /// The timing run under way, if any (`bench` feature).
    pub bench: Option<Bench>,
    /// The host's options, as last set (`set_options`); the fields below follow them.
    options: Options,
    /// Text size in pixels (the style's).
    font_size: f32,
    theme: theme::Style,
    /// Markdown is in Live Preview, in the text font; anything else is source, in the code font.
    markdown: bool,
    /// Live Preview hides markup away from the lines being edited (the setting; else Markdown
    /// is styled with its markup shown).
    live: bool,
    /// Markdown's styling (`None` until first parsed); the text's version, counted up by every
    /// change; the background parse under way, and the edits made since it started (moved
    /// onto its result).
    styled: Option<Styling>,
    version: u64,
    parsing: Option<Task<()>>,
    edits: Vec<(usize, usize, usize)>,
    /// The pointer is on a link a click follows.
    hand: bool,
    /// The file as last loaded or saved (`None`: not on disk yet).
    disk: Option<Stamp>,
    /// The user kept their version over a newer one on disk: not asked again until a save.
    kept_mine: bool,
    /// A question is on screen.
    asking: bool,
    /// Shown after the name in the title ("new file", "deleted on disk").
    note: Option<&'static str>,
    find: find::FindState,
    /// The go-to-line bar.
    go_to: goto::GoTo,
    spell: spelling::SpellState,
    complete: complete::CompleteState,
    /// The notes around this one, as the host knows them (`set_vault`): none, and links
    /// complete to nothing and are found only beside the note.
    vault: Option<Arc<dyn crate::vault::Vault>>,
    /// Live Preview's drawings of blocks by kind and source (none for one that can't be drawn,
    /// shown as written), the pictures by file, formulas by LaTeX and size; and where each
    /// checkbox was last drawn, with its "[ ]".
    drawings: RefCell<Drawings>,
    pictures: RefCell<HashMap<PathBuf, Picture>>,
    picture_wait: Option<Task<()>>,
    formulas: RefCell<HashMap<(String, u32), Rc<Formula>>>,
    dollar_width: Cell<Option<Pixels>>,
    tasks: blocks::Tasks,
    /// Code colours, line by line (none for Markdown and plain text).
    pub syntax: Highlights,
    /// Line numbers show beside the text.
    line_numbers: bool,
    /// The rendered view (`reading.rs`) and what it keeps.
    reading: reading::Reading,
    _watch: Option<(notify::RecommendedWatcher, Task<()>)>,
    /// Text is centred in a readable column (Settings → Width).
    centered: bool,
    /// With autosave on: the save waiting for typing to stop, and the text's version it is for.
    autosave_due: Option<(u64, Task<()>)>,
    /// The text's version and whether it was unsaved, as last told (`Event::Edited`,
    /// `Event::DirtyChanged`).
    told: (u64, bool),
    /// Tells the host of edits and of focus leaving (`tell`, `Event::FocusOut`).
    _events: [Subscription; 3],
}

/// The characters of lines `lines` of `rope`, without their line breaks.
fn line_chars(rope: &Rope, lines: Range<usize>) -> Vec<usize> {
    lines
        .map(|ix| {
            let line = rope.line(ix);
            let n = line.len_chars();
            n - usize::from(n > 0 && line.char(n - 1) == '\n')
        })
        .collect()
}

fn is_markdown(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e, "md" | "markdown" | "mdown" | "mkd" | "mkdn"))
}

impl Editor {
    /// `disk`: the file's stamp, taken before `text` was read from it; `style`: how it looks
    /// (`set_style` changes it); `options`: what it does (`set_options` changes them).
    pub fn new(
        path: PathBuf,
        text: &str,
        disk: Option<Stamp>,
        style: theme::Style,
        options: Options,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let rope = Rope::from_str(text);
        let lines = rope.len_lines();
        let heights = scroll::Heights::new(line_chars(&rope, 0..lines));
        // A tab stop: Tab from the window's controls (a host's) comes to the text.
        let focus = cx.focus_handle().tab_stop(true);
        let mut editor = Editor {
            focus: focus.clone(),
            rope,
            sel: 0..0,
            reversed: false,
            row_end: None,
            marked: None,
            compose: None,
            history: History::new(),
            goal: None,
            keep_goal: false,
            top_line: 0,
            top_offset: px(0.),
            pending_scroll: px(0.),
            reveal: false,
            center: false,
            page_caret: None,
            reveal_padded: false,
            view_height: px(0.),
            view_bottom: px(0.),
            heights,
            heights_width: px(0.),
            bar: scroll::NoteScroll::default(),
            kept: kept::KeptLines::default(),
            auto_closed: aids::AutoClosed::default(),
            shown: Vec::new(),
            shown_version: 0,
            text_left: px(0.),
            selecting: false,
            autoscroll: None,
            drag_after_layout: None,
            ime_caret: None,
            caret: caret::CaretState::new(cx),
            drag: (1, 0..0),
            // Timing runs: only the `bench` feature's build reads NEVIS_BENCH.
            bench: Bench::from_env(),
            font_size: style.text_size.into(),
            theme: style.clone(),
            // A new note is a Markdown note.
            markdown: is_markdown(&path) || path.as_os_str().is_empty(),
            // Without the `preview` feature markup always shows and no block is drawn.
            live: options.live_preview() && cfg!(feature = "preview"),
            styled: None,
            version: 0,
            parsing: None,
            edits: Vec::new(),
            hand: false,
            disk,
            kept_mine: false,
            asking: false,
            note: (disk.is_none() && !path.as_os_str().is_empty()).then_some("new file"),
            find: find::FindState::new(&style, cx),
            go_to: goto::GoTo::new(&style, window, cx),
            spell: spelling::SpellState::new(options.spell_check()),
            complete: complete::CompleteState::default(),
            vault: None,
            drawings: RefCell::default(),
            pictures: RefCell::default(),
            picture_wait: None,
            formulas: RefCell::default(),
            dollar_width: Cell::new(None),
            tasks: Vec::new(),
            syntax: Highlights::new(&path, lines, is_markdown(&path)),
            line_numbers: options.line_numbers(),
            reading: reading::Reading::default(),
            _watch: None,
            centered: options.centered(),
            options,
            autosave_due: None,
            told: (0, false),
            // Every change notifies: compared there, so no edit path can forget to tell.
            _events: [
                cx.observe_self(Self::tell),
                cx.on_focus_out(&focus, window, |editor, _, _, cx| {
                    editor.end_drag(cx);
                    cx.emit(Event::FocusOut);
                }),
                // A compositor gesture can take the release with the window: the drag ends
                // there too, or autoscroll would run on to the end.
                cx.observe_window_activation(window, |editor, window, cx| {
                    if !window.is_window_active() {
                        editor.end_drag(cx);
                    }
                    // The current-line highlight shows in the active window only.
                    cx.notify();
                }),
            ],
            path,
        };
        editor.watch(window, cx);
        editor.reading.on = editor.opens_rendered(text);
        editor
    }

    /// Follows the file's folder (a file is often replaced by a rename, which a watch on the
    /// file itself would lose), and looks at the file 200 ms after the last change there.
    fn watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._watch = None;
        let target = file::target(&self.path);
        let (Some(dir), Some(name)) = (target.parent(), target.file_name()) else {
            return;
        };
        let name = name.to_owned();
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            if event.is_ok_and(|e| {
                !matches!(e.kind, notify::EventKind::Access(_))
                    && e.paths.iter().any(|p| p.file_name() == Some(&name))
            }) {
                // The receiver is gone only with the editor.
                tx.unbounded_send(()).ok();
            }
        });
        let watcher = watcher.and_then(|mut w| w.watch(dir, notify::RecursiveMode::NonRecursive).map(|()| w));
        let watcher = match watcher {
            Ok(watcher) => watcher,
            Err(err) => {
                eprintln!("libnevis: {} not followed: {err}", dir.display());
                return;
            }
        };
        let task = cx.spawn_in(window, async move |this, cx| {
            while rx.next().await.is_some() {
                // Programs often write a file in several steps; look once they are done.
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(200))
                    .await;
                while rx.try_recv().is_ok() {}
                if this
                    .update_in(cx, |editor, window, cx| editor.check_disk(window, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        self._watch = Some((watcher, task));
    }

    /// Selects bytes `anchor..caret` (either way round, clamped to the text) and shows the caret.
    pub fn select(&mut self, anchor: usize, caret: usize, cx: &mut Context<Self>) {
        self.sel = self.snap(anchor.min(caret))..self.snap(anchor.max(caret));
        self.reversed = caret < anchor;
        self.moved();
        cx.notify();
    }

    /// The paragraph at the top of the view.
    pub fn at_line(&self) -> usize {
        self.top_line
    }

    /// How far into the top paragraph the view is scrolled (the timing runs' scroll end).
    pub(crate) fn top_offset(&self) -> Pixels {
        self.top_offset
    }

    /// The whole text, as a `String` (`text_now` gives the rope, cheaply).
    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    /// The caret's byte offset.
    pub fn cursor(&self) -> usize {
        if self.reversed {
            self.sel.start
        } else {
            self.sel.end
        }
    }

    /// Paragraph `ix`'s text, without its '\n' (empty past the last one).
    pub fn line_text(&self, ix: usize) -> String {
        let mut text = self.rope.get_line(ix).map(|line| line.to_string()).unwrap_or_default();
        if text.ends_with('\n') {
            text.pop();
        }
        text
    }

    fn line_start(&self, ix: usize) -> usize {
        self.rope.line_to_byte(ix)
    }

    /// `offset` (bytes, from the host or a stale event) clamped to the text and moved back to
    /// a character boundary, so no rope call on it panics.
    fn snap(&self, offset: usize) -> usize {
        self.rope.char_to_byte(self.rope.byte_to_char(offset.min(self.rope.len_bytes())))
    }

    /// The start and end of the paragraph holding `offset`.
    fn line_bounds(&self, offset: usize) -> (usize, usize) {
        let ix = self.rope.byte_to_line(offset);
        let start = self.line_start(ix);
        (start, start + self.line_text(ix).len())
    }

    fn prev_boundary(&self, offset: usize) -> usize {
        let (start, _) = self.line_bounds(offset);
        if offset == start {
            return offset.saturating_sub(1);
        }
        let text = self.line_text(self.rope.byte_to_line(offset));
        let local = offset - start;
        start
            + text
                .grapheme_indices(true)
                .rev()
                .find_map(|(i, _)| (i < local).then_some(i))
                .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        let (start, end) = self.line_bounds(offset);
        if offset >= end {
            return (offset + 1).min(self.rope.len_bytes());
        }
        let text = self.line_text(self.rope.byte_to_line(offset));
        let local = offset - start;
        start
            + text
                .grapheme_indices(true)
                .find_map(|(i, _)| (i > local).then_some(i))
                .unwrap_or(text.len())
    }

    /// Replaces `range` (bytes) with `text`, the caret after it.
    pub fn replace(&mut self, range: Range<usize>, text: &str) {
        // The composed text's underline goes with `marked`, as in `end_composition`.
        self.forget_marked();
        let len = self.rope.len_bytes();
        let range = range.start.min(len)..range.end.min(len).max(range.start.min(len));
        let first = self.rope.byte_to_line(range.start);
        let last = self.rope.byte_to_line(range.end);
        let (from, to) = (
            self.rope.byte_to_char(range.start),
            self.rope.byte_to_char(range.end),
        );
        let start = self.rope.char_to_byte(from);
        let edit = start..self.rope.char_to_byte(to);
        self.auto_closed.adjust(&edit, text.len());
        self.find.follow_edit(&edit, text.len());
        self.rope.remove(from..to);
        self.rope.insert(from, text);
        self.keep_layout_through(first, last, range.end - start, text);
        self.version += 1;
        let edit = (from, to - from, text.chars().count());
        if let Some(styled) = &mut self.styled {
            styled.edited(edit.0, edit.1, edit.2);
        }
        if self.parsing.is_some() {
            self.edits.push(edit);
        }
        let added = text.bytes().filter(|&b| b == b'\n').count();
        self.heights.splice(first, last, line_chars(&self.rope, first..first + added + 1));
        self.syntax.edited(first, last, added);
        if self.top_line > last {
            self.top_line = self.top_line - (last - first) + added;
        } else if self.top_line > first {
            self.top_line = first;
            self.top_offset = px(0.);
        }
        let at = start + text.len();
        self.sel = at..at;
        self.reversed = false;
        self.marked = None;
        self.row_end = None;
        self.goal = None;
        self.reveal = true;
    }

    /// Replaces `range` with `text` as an undo step, or as part of the last one when `single`
    /// (one character typed or deleted by a key).
    /// Returns whether it was an undo step (it changed the text).
    pub fn apply(&mut self, range: Range<usize>, text: &str, single: bool) -> bool {
        let start = self.snap(range.start);
        let range = start..self.snap(range.end).max(start);
        let old = self.rope.byte_slice(range.clone()).to_string();
        let intent = match (single, text.is_empty()) {
            (true, false) if range.is_empty() => Intent::Typing,
            (true, true) if range.end == self.cursor() => Intent::Backspace,
            (true, true) => Intent::DeleteForward,
            _ => Intent::Atomic,
        };
        let recorded = self.history.record(range.start, old, text.to_owned(), self.selection(), intent);
        let pairs = recorded.then(|| self.auto_closed.clone());
        self.replace(range, text);
        if let Some(before) = pairs {
            self.history.set_pairs(before, self.auto_closed.clone());
        }
        recorded
    }

    /// The selection and the end the caret is on, as undo keeps it.
    fn selection(&self) -> Selection {
        Selection { range: self.sel.clone(), reversed: self.reversed }
    }

    /// Puts back a selection undo kept, clamped to the text.
    fn restore(&mut self, s: &Selection) {
        let len = self.rope.len_bytes();
        self.sel = s.range.start.min(len)..s.range.end.min(len);
        self.reversed = s.reversed;
    }

    /// A caret move: ends the undo step and, unless it is ↑ ↓, forgets the goal x.
    fn moved(&mut self) {
        self.row_end = None;
        self.history.seal();
        self.auto_closed.keep_around(self.cursor());
        if !std::mem::take(&mut self.keep_goal) {
            self.goal = None;
        }
        self.reveal = true;
    }

    /// Puts the caret at `offset` and shows it.
    pub fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.place(offset, false);
        cx.notify();
    }

    /// The caret to `offset`, the selection running from its other end when `select`.
    fn place(&mut self, offset: usize, select: bool) {
        let offset = self.snap(offset);
        if !select {
            self.sel = offset..offset;
            self.reversed = false;
        } else {
            if self.reversed {
                self.sel.start = offset;
            } else {
                self.sel.end = offset;
            }
            if self.sel.end < self.sel.start {
                self.reversed = !self.reversed;
                self.sel = self.sel.end..self.sel.start;
            }
        }
        self.moved();
    }

    fn move_or_select(&mut self, offset: usize, select: bool, cx: &mut Context<Self>) {
        if select {
            self.select_to(offset, cx);
            self.own_primary(cx);
        } else {
            self.move_to(offset, cx);
        }
    }

    /// The selection becomes the primary selection (middle-click pastes it), as in GTK.
    fn own_primary(&self, cx: &mut Context<Self>) {
        if !self.sel.is_empty() {
            cx.write_to_primary(ClipboardItem::new_string(self.copied_text()));
        }
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.place(offset, true);
        cx.notify();
    }

    fn caret_rtl(&self) -> bool {
        let ix = self.rope.byte_to_line(self.cursor());
        // As drawn: a code line reads left to right whatever it holds.
        match self.laid_out().iter().find(|s| s.line == ix) {
            Some(s) => bidi::first_strong_rtl(&s.view.text),
            None => bidi::first_strong_rtl(&self.line_text(ix)),
        }
    }

    /// The offset one visual row up (`-1`) or down (`1`) from the caret, at the goal. Without
    /// `select`, a selection is left from its top or bottom edge with a new goal (gpui-kit
    /// `move_vertical`); off screen, the goal's column is kept (gpui-kit `vertical_target`).
    fn vertical(&mut self, dir: i32, select: bool) -> usize {
        let from = match (select || self.sel.is_empty(), dir < 0) {
            (true, _) => self.cursor(),
            (false, true) => self.sel.start,
            (false, false) => self.sel.end,
        };
        if !select && !self.sel.is_empty() {
            self.goal = None;
        }
        self.keep_goal = true;
        let Some((at, line_height)) = self.caret_point(from) else {
            let column = motion::column(&self.rope, from);
            let column = self.goal.get_or_insert(motion::Goal { x: None, column }).column;
            let ix = self.rope.byte_to_line(from);
            let target = (ix as i64 + dir as i64).clamp(0, self.rope.len_lines() as i64 - 1);
            return motion::at_column(&self.rope, target as usize, column);
        };
        let y = if dir < 0 {
            at.y - px(1.)
        } else {
            at.y + line_height + px(1.)
        };
        let x = self.goal_x(from, at.x);
        self.index_at(point(x, y)).unwrap_or(from)
    }

    /// The goal's x, taken from the caret at `from` (drawn at `x`) when no move set it.
    fn goal_x(&mut self, from: usize, x: Pixels) -> Pixels {
        let column = motion::column(&self.rope, from);
        *self.goal.get_or_insert(motion::Goal { x: None, column }).x.get_or_insert(x)
    }

    /// The caret's top-left corner on screen and its row's height, when it is laid out.
    /// The find bar's matches in the paragraphs laid out, drawn under the selection.
    fn match_quads(&self) -> Vec<PaintQuad> {
        let mut out = Vec::new();
        if !self.find.open {
            return out;
        }
        let color = hsla(self.theme.colors.search_match);
        let matches = &self.find.matches;
        for s in self.laid_out().iter().filter(|s| !s.drawn) {
            let end = s.start + s.len;
            let first = matches.partition_point(|m| m.end <= s.start);
            for m in matches[first..].iter().take_while(|m| m.start < end) {
                let (lo, hi) = (m.start.max(s.start) - s.start, m.end.min(end) - s.start);
                for b in s.lines.spans(s.view.to_view(lo), s.view.to_view(hi)) {
                    out.push(fill(Bounds::new(point(self.text_left, s.top) + b.origin, b.size), color));
                }
            }
        }
        out
    }

    fn caret_point(&self, offset: usize) -> Option<(Point<Pixels>, Pixels)> {
        let ix = self.rope.byte_to_line(offset);
        let s = self.laid_out().iter().find(|s| s.line == ix && !s.drawn)?;
        let local = s.view.to_view(offset - s.start);
        // A caret clicked past a row broken inside a word stays at that row's end.
        let p = if self.row_end == Some(offset) && self.sel == (offset..offset) {
            s.lines.caret_at_row_end(local)
        } else {
            s.lines.caret(local)
        };
        Some((point(self.text_left + p.x, s.top + p.y), s.line_height))
    }

    /// An edit inside one paragraph (typing, a word deleted) leaves the last layout usable
    /// until the next frame: the paragraphs after it shift by the bytes added, and its own
    /// rows are close enough for ↑ ↓ and Home/End. Any other edit makes it stale.
    fn keep_layout_through(&mut self, first: usize, last: usize, removed: usize, text: &str) {
        if self.shown_version != self.version || first != last || text.contains('\n') {
            return;
        }
        for s in &mut self.shown {
            if s.line == first {
                s.len = s.len + text.len() - removed;
            } else if s.line > first {
                s.start = s.start + text.len() - removed;
            }
        }
        self.shown_version = self.version + 1;
    }

    /// The paragraphs as last laid out; none once the text changed since in a way their
    /// offsets do not follow (a paste above moved them, and `offset - start` would underflow).
    fn laid_out(&self) -> &[Shown] {
        if self.shown_version == self.version { &self.shown } else { &[] }
    }

    /// The buffer offset under screen point `p`, from what was last laid out; `None` while
    /// that is stale (the pointer waits for the next frame rather than act somewhere else).
    fn index_at(&self, p: Point<Pixels>) -> Option<usize> {
        self.hit_at(p).map(|hit| hit.index)
    }

    /// As `index_at`, with the buffer offsets of the glyph under `p` if it is on one, and of
    /// the row's end past a row broken inside a word.
    fn hit_at(&self, p: Point<Pixels>) -> Option<crate::lines::Hit> {
        let shown = self.laid_out();
        let (first, last) = (shown.first()?, shown.last()?);
        let at = |index| crate::lines::Hit { index, glyph: None, row_end: None };
        if p.y < first.top {
            return Some(at(first.start));
        }
        if p.y >= last.top + last.height {
            return Some(at(last.start + last.len));
        }
        let s = shown
            .iter()
            .find(|s| p.y < s.top + s.height)
            .unwrap_or(last);
        let local = point(p.x - self.text_left, p.y - s.top);
        let hit = s.lines.index_and_side_at(local);
        let source = |i: usize| s.start + s.view.to_source(i).min(s.len);
        Some(crate::lines::Hit { index: source(hit.index), glyph: hit.glyph.map(source), row_end: hit.row_end.map(source) })
    }

    /// Paragraph `ix` shaped at `width`, styled as Live Preview shows it now: shaped again
    /// only once its height was dropped (`heights` drops both whenever either changes).
    fn shape(&mut self, ix: usize, width: Pixels, window: &Window) -> Rc<Shaped> {
        if let Some(shaped) = self.heights.shaped(ix) {
            return shaped;
        }
        let started = std::time::Instant::now();
        let shaped = Rc::new(self.shape_inner(ix, width, window));
        crate::bench::part(0, started);
        self.heights.set(ix, shaped.clone());
        shaped
    }

    fn shape_inner(&self, ix: usize, width: Pixels, window: &Window) -> Shaped {
        let text = self.line_text(ix);
        let first = self.rope.line_to_char(ix);
        let row = px((self.font_size * self.theme.line_height).round());
        // In a block drawn whole, its first line holds the drawing and the others nothing.
        let block = self.styled.as_ref().and_then(|styled| {
            let (range, block) = styled.block_at(first)?.clone();
            let drawing = self.drawing(block, &range, width, window)?;
            let (top, bottom) = (self.rope.char_to_line(range.start), self.rope.char_to_line(range.end));
            Some((top == ix).then(|| {
                let tall = drawing.size(width).height + blocks::ABOVE + blocks::BELOW;
                // A diagram takes its own height only, as in GTK nevis (its source is often longer).
                let written = if block == Block::Chart { px(0.) } else { row * (bottom + 1 - top) };
                (drawing, tall.max(written))
            }))
        });
        let view = match (&self.styled, &block) {
            (_, Some(_)) => View::plain(""),
            (Some(styled), None) => styled.view(&text, first, &|latex| self.formula_keep(latex, window)),
            (None, None) => View::plain(&text),
        };
        let pictures = match (&self.styled, &block) {
            (Some(styled), None) => self.row_pictures(styled.row_at(first).unwrap_or_default(), width),
            _ => Vec::new(),
        };
        let scale = HEADING_SCALE[view.heading as usize];
        let font_size = px(self.font_size * scale);
        // A hidden code fence's line keeps (nearly) no height, as in GTK nevis; a drawn block's
        // lines none (its first has the drawing's). Beside line numbers a fence keeps its height, as
        // there: its number would sit on the next one's.
        let line_height = if block.is_some() {
            px(0.)
        } else if view.fence && !self.numbered() {
            px(1.)
        } else {
            px((self.font_size * scale * self.theme.line_height).round())
        };
        // The IME's text being composed is underlined.
        let marked = self.marked.as_ref().and_then(|m| {
            let start = self.line_start(ix);
            (m.start >= start && m.end <= start + text.len())
                .then(|| view.to_view(m.start - start)..view.to_view(m.end - start))
        });
        let runs = match self.syntax.tokens(ix) {
            Some(tokens) => crate::syntax::runs(&view.text, tokens, marked, &self.theme),
            None => runs_for(&view, marked, &self.theme, self.markdown),
        };
        let line = window
            .text_system()
            .shape_text(
                view.text.clone().into(),
                font_size,
                &runs,
                Some(width),
                None,
            )
            .ok()
            .and_then(|mut lines| (!lines.is_empty()).then(|| lines.remove(0)))
            .unwrap_or_default();
        let tallest = pictures.iter().map(|(_, s)| s.height).fold(px(0.), Pixels::max);
        let drawn = block.is_some();
        let (drawing, extra) = match block {
            Some(Some((drawing, height))) => (Some(drawing), height),
            Some(None) => (None, px(0.)),
            None if !pictures.is_empty() => (None, tallest + blocks::ABOVE + blocks::BELOW),
            None => (None, px(0.)),
        };
        let under = if self.reading.on && ix + 1 == self.rope.len_lines() {
            self.backlinks_drawing(width, window).map_or(px(0.), |b| b.height)
        } else {
            px(0.)
        };
        Shaped {
            view: Rc::new(view),
            line,
            line_height,
            extra,
            drawn,
            drawing,
            pictures,
            under,
        }
    }

    /// The folder the note is in (pictures and embeds are looked for beside it).
    fn folder(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new("."))
    }

    /// The drawing of the block at character range `range`, made once; `None` while it can't be
    /// drawn (a picture still loading, or a block that isn't valid): it shows as written then.
    fn drawing(&self, block: Block, range: &Range<usize>, width: Pixels, window: &Window) -> Option<Rc<Drawing>> {
        let end = range.end.min(self.rope.len_chars());
        let source = self.rope.slice(range.start.min(end)..end).to_string();
        let read = |path: &Path| self.vault.as_ref()?.read(path);
        let finder = blocks::Finder { find: &|target| self.find(target), read: &read, picture: &|path| self.picture(path) };
        let make = |source: &str| blocks::make(block, source, &finder, width, px(self.font_size), 0, &self.theme, window).map(Rc::new);
        // Pictures load in the background: not kept until they have.
        if block == Block::Image {
            return make(&source);
        }
        let key = (block, source);
        if let Some(found) = self.drawings.borrow().get(&key) {
            return found.clone();
        }
        let made = make(&key.1);
        let mut drawings = self.drawings.borrow_mut();
        // Old versions of edited blocks pile up: start afresh now and then.
        if drawings.len() > 1024 {
            drawings.clear();
        }
        drawings.insert(key, made.clone());
        made
    }

    /// The picture in `path` if it is loaded; else asks for it (`poll_pictures` loads it).
    fn picture(&self, path: &Path) -> Option<Arc<gpui::RenderImage>> {
        let mut pictures = self.pictures.borrow_mut();
        match pictures.get(path) {
            Some(Picture::Loaded(image)) => Some(image.clone()),
            Some(_) => None,
            None => {
                pictures.insert(path.to_owned(), Picture::Loading);
                None
            }
        }
    }

    /// The loaded ones of the pictures (`sources`, character ranges) in a line, sized to fit
    /// in a row `width` wide.
    fn row_pictures(&self, sources: &[Range<usize>], width: Pixels) -> Vec<(Arc<gpui::RenderImage>, gpui::Size<Pixels>)> {
        let found: Vec<_> = sources
            .iter()
            .filter_map(|range| {
                let end = range.end.min(self.rope.len_chars());
                let source = self.rope.slice(range.start.min(end)..end).to_string();
                let (path, asked) = blocks::picture_source(&source, &|target| self.find(target))?;
                let image = self.picture(&path)?;
                let s = image.size(0);
                let pixels = gpui::Size { width: s.width.0 as f32, height: s.height.0 as f32 };
                Some((image, blocks::picture_size(pixels, asked)))
            })
            .collect();
        let sizes: Vec<_> = found.iter().map(|(_, s)| *s).collect();
        found.into_iter().zip(blocks::row(&sizes, width)).map(|((image, _), s)| (image, s)).collect()
    }

    /// Pictures asked for go on loading in the background; true once one has loaded or failed
    /// (the view is drawn again when one does).
    fn poll_pictures(&mut self, window: &mut Window, cx: &mut App) -> bool {
        let mut changed = false;
        for (path, picture) in self.pictures.get_mut().iter_mut() {
            if !matches!(picture, Picture::Loading) {
                continue;
            }
            let resource = gpui::Resource::Path(path.as_path().into());
            match window.use_asset::<gpui::ImageAssetLoader>(&resource, cx) {
                None => {}
                Some(Ok(image)) => (*picture, changed) = (Picture::Loaded(image), true),
                Some(Err(err)) => {
                    eprintln!("libnevis: picture {}: {err}", path.display());
                    (*picture, changed) = (Picture::Failed, true);
                }
            }
        }
        changed
    }

    /// While pictures load, looks again every 50 ms: GPUI's word that one has loaded doesn't
    /// always come (a picture asked for after the first frames, found through the vault, was
    /// drawn only at the next key).
    fn wait_for_pictures(&mut self, cx: &mut Context<Self>) {
        let loading = self.pictures.get_mut().values().any(|p| matches!(p, Picture::Loading));
        if loading && self.picture_wait.is_none() {
            self.picture_wait = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(50)).await;
                // Fails only when the editor is gone.
                this.update(cx, |editor, cx| {
                    editor.picture_wait = None;
                    cx.notify();
                })
                .ok();
            }));
        }
    }

    /// Drawings made again (new colours, fonts or width); pictures stay loaded.
    fn forget_drawings(&mut self) {
        self.drawings.get_mut().clear();
        self.reading.forget_drawing();
        self.formulas.get_mut().clear();
        self.dollar_width.set(None);
    }

    /// A formula laid out at `size` (once).
    fn formula(&self, latex: &str, size: Pixels, window: &Window) -> Rc<Formula> {
        let key = (latex.to_owned(), f32::from(size).to_bits());
        if let Some(found) = self.formulas.borrow().get(&key) {
            return found.clone();
        }
        let made = Rc::new(Formula::new(latex, true, size, hsla(self.theme.colors.text), window));
        let mut formulas = self.formulas.borrow_mut();
        if formulas.len() > 1024 {
            formulas.clear();
        }
        formulas.insert(key, made.clone());
        made
    }

    /// How many characters of a formula's source (from its "$") stay to draw it over: as many as
    /// it is wide, as GTK nevis's `squeeze_formulas`.
    fn formula_keep(&self, latex: &str, window: &Window) -> usize {
        let size = px(self.font_size);
        let dollar = self.dollar_width.get().unwrap_or_else(|| {
            let font = fonts::font(self.theme.body.clone(), FontWeight::NORMAL);
            let run = TextRun { len: 1, font, color: hsla(self.theme.colors.text), background_color: None, underline: None, strikethrough: None };
            let width = window.text_system().shape_line("$".into(), size, &[run], None).width.max(px(1.));
            self.dollar_width.set(Some(width));
            width
        });
        let wide = self.formula(latex, size, window).size().width + px(2.);
        (wide / dollar).ceil().max(1.) as usize
    }

    /// Paragraph `ix`'s height (cached until its text or styling changes).
    fn height(&mut self, ix: usize, width: Pixels, window: &Window) -> Pixels {
        match self.heights.get(ix) {
            Some(h) => h,
            None => self.shape(ix, width, window).height(),
        }
    }

    /// The paragraph the current-line highlight is on (GTK nevis's, gpui-kit's active line):
    /// the caret's, all its rows, across the editor, unless the selection spans lines, as
    /// GtkSourceView (`gtk_source_view_paint_current_line_highlight`). Focus does not matter
    /// there, the window being active does: `EditorElement::paint` checks that.
    fn current_line(&self) -> Option<usize> {
        let lines = self.editing_lines();
        (self.options.highlight_current_line() && !self.reading.on && lines.start() == lines.end())
            .then(|| *lines.start())
    }

    /// The first and last lines of the selection (or the caret's line): those being edited.
    fn editing_lines(&self) -> std::ops::RangeInclusive<usize> {
        if self.reading.on {
            return blocks::NOWHERE;
        }
        self.rope.byte_to_line(self.sel.start)..=self.rope.byte_to_line(self.sel.end)
    }

    /// Brings Markdown's styling up to the text and the lines being edited: parsed again after
    /// an edit (at once, or in the background for a large note), the markup hidden again when
    /// other lines are edited. While a selection is dragged or text composed, what is hidden
    /// stays (as in GTK nevis: text moving under the pointer would be a mess).
    fn restyle(&mut self, cx: &mut Context<Self>) {
        if !self.markdown {
            self.styled = None;
            return;
        }
        let editing = self.editing_lines();
        let current = self.styled.as_ref().is_some_and(|s| s.version == self.version);
        if !current {
            if self.parsing.is_some() {
                return;
            }
            let text = self.rope.to_string();
            let (live, version) = (self.hides(), self.version);
            if text.len() <= STYLED_AT_ONCE {
                self.styled = Some(Styling::parse(text, editing, live, version));
                self.heights.forget_all();
                return;
            }
            self.edits.clear();
            self.parsing = Some(cx.spawn(async move |this, cx| {
                let styled = cx
                    .background_spawn(async move { Styling::parse(text, editing, live, version) })
                    .await;
                // Fails only when the editor is gone, and its text with it.
                this.update(cx, |editor, cx| {
                    let mut styled = styled;
                    for (at, removed, added) in editor.edits.drain(..) {
                        styled.edited(at, removed, added);
                    }
                    editor.styled = Some(styled);
                    editor.parsing = None;
                    editor.heights.forget_all();
                    cx.notify();
                })
                .ok();
            }));
            return;
        }
        if self.selecting || self.marked.is_some() {
            return;
        }
        if let Some(styled) = &mut self.styled
            && styled.editing != editing
        {
            // Only the lines drawn differently now are shaped again (the old and new
            // editing lines, and any block or code fence that shows with them).
            let chars = self.rope.len_chars();
            for changed in styled.rehide(editing) {
                let first = self.rope.char_to_line(changed.start.min(chars));
                let last = self.rope.char_to_line(changed.end.min(chars));
                self.heights.forget(first..last + 1);
            }
        }
    }

    /// Moves the scroll anchor so `offset` is a distance into paragraph `ix`, `0 <= offset <
    /// height`, without passing the first paragraph or the last one's top.
    fn normalize(&mut self, width: Pixels, window: &Window) {
        let last = self.rope.len_lines() - 1;
        while self.top_offset < px(0.) && self.top_line > 0 {
            self.top_line -= 1;
            let h = self.height(self.top_line, width, window);
            self.top_offset += h;
        }
        if self.top_offset < px(0.) {
            self.top_offset = px(0.);
        }
        while self.top_line < last {
            let h = self.height(self.top_line, width, window);
            if self.top_offset < h {
                break;
            }
            self.top_offset -= h;
            self.top_line += 1;
        }
        if self.top_line == last {
            let h = self.height(last, width, window);
            self.top_offset = self.top_offset.min((h - px(1.)).max(px(0.)));
        }
    }

    /// Lays out the paragraphs in view inside `bounds`; returns what to paint.
    fn layout(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Painted {
        if let Some(bench) = self.bench.as_mut() {
            bench.layout_started = Some(std::time::Instant::now());
        }
        let numbers_family = if self.markdown {
            self.theme.body.clone()
        } else {
            self.theme.mono.clone()
        };
        let numbers_width = if self.numbered() {
            gutter::width(self.rope.len_lines(), &numbers_family, px(self.font_size), window)
        } else {
            px(0.)
        };
        // Centred text keeps to 60 ems of the text size, as GTK nevis's `side_margin`.
        let side = if self.centered {
            ((bounds.size.width - numbers_width - px(self.font_size * 60.)) / 2.).max(PAD)
        } else {
            PAD
        };
        let width = (bounds.size.width - side * 2. - numbers_width).max(px(80.));
        if width != self.heights_width {
            self.heights.forget_all();
            self.heights_width = width;
            self.forget_drawings();
        }
        self.text_left = bounds.left() + side + numbers_width;
        let caret = self.cursor();
        let caret_line = self.rope.byte_to_line(caret);
        self.restyle(cx);
        let view_top = bounds.top() + PAD;
        let view_height = bounds.size.height - PAD;
        self.view_height = view_height;
        self.top_offset += std::mem::take(&mut self.pending_scroll);
        // The scrollbar's drag or page, from the note's top as it estimated it.
        if let Some(y) = self.bar.take_wanted() {
            (self.top_line, self.top_offset) = self.heights.anchor_at(y);
        }
        self.normalize(width, window);

        if std::mem::take(&mut self.reveal) {
            let shaped = self.shape(caret_line, width, window);
            let start = self.line_start(caret_line);
            let lines = self.kept.lines(&shaped.view.text, &shaped.line, width, shaped.line_height);
            let row_top = lines.caret(shaped.view.to_view(caret - start)).y;
            let row_bottom = row_top + shaped.line_height;
            // A match found is shown with rows around it (gpui-kit `ScrollPadding::SurroundingLines`,
            // `cursor_surrounding_padding`: 3 rows, 1 in a view under 24 rows, at most half of it).
            let pad = if std::mem::take(&mut self.reveal_padded) {
                let row = shaped.line_height;
                let rows = (view_height / row).floor();
                let pad = if rows < 24. { row } else { row * 3. };
                pad.min(row * rows / 2.)
            } else {
                px(0.)
            };
            if std::mem::take(&mut self.center) {
                self.top_line = caret_line;
                self.top_offset = row_top + shaped.line_height / 2. - view_height / 2.;
            } else if caret_line < self.top_line {
                self.top_line = caret_line;
                self.top_offset = row_top - pad;
            } else {
                // From the view's top down to the caret paragraph, or past the view's bottom.
                let mut y = -self.top_offset;
                let mut ix = self.top_line;
                while ix < caret_line && y < view_height {
                    y += self.height(ix, width, window);
                    ix += 1;
                }
                if ix == caret_line && y + row_top < pad {
                    self.top_offset -= pad - y - row_top;
                } else if ix == caret_line && y + row_bottom + pad <= view_height {
                    // In view already.
                } else if ix == caret_line {
                    self.top_offset += y + row_bottom + pad - view_height;
                } else {
                    self.top_line = caret_line;
                    self.top_offset = row_bottom + pad - view_height;
                }
            }
            self.normalize(width, window);
        }

        // One paragraph above the view and one below it are laid out too.
        let n = self.rope.len_lines();
        let mut ix = self.top_line.saturating_sub(1);
        let mut y = view_top - self.top_offset;
        if ix < self.top_line {
            y -= self.height(ix, width, window);
        }
        let bottom = bounds.bottom();
        self.view_bottom = bottom;
        let mut shown = Vec::new();
        let mut paint = Vec::new();
        let mut backgrounds = Vec::new();
        let mut over = Vec::new();
        let mut tasks = Vec::new();
        let mut below = 0;
        while ix < n && below < 2 {
            let shaped = self.shape(ix, width, window);
            let height = shaped.height();
            if let Some(drawing) = &shaped.drawing {
                let tall = drawing.size(width).height;
                let top = (y + (height - tall) / 2.).round();
                over.push(Paint::Drawing(drawing.clone(), point(self.text_left, top), width));
            }
            let text_bottom = y + height - shaped.extra;
            let mut x = self.text_left;
            for (image, s) in &shaped.pictures {
                let at = point(x.round(), text_bottom + blocks::ABOVE);
                over.push(Paint::Picture(image.clone(), Bounds::new(at, *s)));
                x += s.width + blocks::PICTURE_GAP;
            }
            let started = std::time::Instant::now();
            let lines = self.kept.lines(&shaped.view.text, &shaped.line, width, shaped.line_height);
            crate::bench::part(1, started);
            if self.styled.is_some() {
                backgrounds.extend(chips(&shaped.view, &lines, point(self.text_left, y), &self.theme));
            }
            if !shaped.drawn {
                let scale = HEADING_SCALE[shaped.view.heading as usize];
                let para = blocks::Para {
                    view: &shaped.view,
                    lines: &lines,
                    origin: point(self.text_left, y),
                    width,
                    font_size: px(self.font_size * scale),
                };
                let (marks, boxes) = self.marks(ix, &para, window);
                over.extend(marks);
                tasks.extend(boxes);
            }
            let align = lines.paras.first().map_or(TextAlign::Left, |p| p.align);
            let start = self.line_start(ix);
            paint.push((
                shaped.clone(),
                point(self.text_left, y),
                align,
                shaped.line_height,
            ));
            shown.push(Shown {
                line: ix,
                start,
                len: self.line_text(ix).len(),
                top: y,
                height,
                line_height: shaped.line_height,
                view: shaped.view.clone(),
                lines,
                shaped: shaped.line.unwrapped_layout.clone(),
                drawn: shaped.drawn,
            });
            y += height;
            if y >= bottom {
                below += 1;
            }
            ix += 1;
        }
        self.kept.frame_done();
        self.heights.frame_done(shown.first().map_or(0..0, |s: &Shown| s.line..s.line + shown.len()));
        self.shown = shown;
        self.shown_version = self.version;
        self.place_runs(window);
        let row = px((self.font_size * self.theme.line_height).round());
        // Text runs about half an em a character.
        let per_row = f32::from(width) / (self.font_size * 0.5);
        let (scrolled, height) = self.heights.measure(self.top_line, self.top_offset, row, per_row);
        let viewport = Bounds::new(point(bounds.left(), view_top), size(bounds.size.width, view_height));
        self.bar.laid_out(viewport, scrolled, height);
        self.check_spelling(cx);
        self.tasks = tasks;
        let behind = self.panels(bounds, width);
        if self.poll_pictures(window, cx) {
            // Embedded notes with pictures in them are drawn again with them.
            self.drawings.get_mut().retain(|(block, _), _| *block != Block::Embed);
            self.heights.forget_all();
            cx.notify();
        }
        self.wait_for_pictures(cx);
        self.look_up(cx);
        self.under_note(width, &mut over, window, cx);
        if let Some(last) = self.shown.last() {
            self.highlight_to(last.line, cx);
        }
        let numbers = if self.numbered() {
            self.shown
                .iter()
                // A drawn block's lines have no height: no numbers for them.
                .filter(|s| !s.drawn)
                .map(|s| {
                    let (line, at) = gutter::number(
                        s.line,
                        s.line == caret_line,
                        self.text_left,
                        s.top,
                        (&numbers_family, px(self.font_size)),
                        &self.theme,
                        window,
                    );
                    (line, at, s.line_height)
                })
                .collect()
        } else {
            Vec::new()
        };
        // Page Up/Down: the caret goes where the page has scrolled to (its paragraph shows its
        // markup from the next frame on).
        if let Some((at, select, down)) = self.page_caret.take() {
            let before = self.cursor();
            let mut to = self.index_at(at).unwrap_or(before);
            if to == before {
                to = if down { self.rope.len_bytes() } else { 0 };
            }
            self.keep_goal = true;
            self.place(to, select);
            self.reveal = false;
            cx.notify();
        }
        // A drag that scrolled: it selects in the text as it is now laid out, not a tick behind.
        if let Some(at) = self.drag_after_layout.take()
            && self.selecting
        {
            self.drag_to(at, cx);
            self.reveal = false;
        }
        let caret = self.cursor();

        let selection_color = hsla(self.theme.colors.selection);
        let mut selection = self.match_quads();
        for s in self.shown.iter().filter(|s| !s.drawn) {
            let (lo, hi) = (
                self.sel.start.max(s.start),
                self.sel.end.min(s.start + s.len),
            );
            if lo >= hi {
                continue;
            }
            let (lo, hi) = (s.view.to_view(lo - s.start), s.view.to_view(hi - s.start));
            for b in s.lines.spans(lo, hi) {
                selection.push(fill(
                    Bounds::new(point(self.text_left, s.top) + b.origin, b.size),
                    selection_color,
                ));
            }
        }
        let cursor = (self.sel.is_empty() && !self.reading.on)
            .then(|| self.caret_point(caret))
            .flatten()
            .map(|(at, h)| {
                // On the side the text runs to, so it never hides a thin letter (an alef at the
                // end of a Persian paragraph).
                let x = if self.caret_rtl() { at.x - px(2.) } else { at.x };
                fill(Bounds::new(point(x, at.y), size(px(2.), h)), hsla(self.theme.colors.accent))
            });
        let current_line = self
            .current_line()
            .and_then(|line| self.shown.iter().find(|s| s.line == line && !s.drawn && s.height > px(0.)))
            .map(|s| {
                let at = Bounds::new(point(bounds.left(), s.top), size(bounds.size.width, s.height));
                fill(at, hsla(self.theme.colors.current_line))
            });
        Painted {
            lines: paint,
            current_line,
            behind,
            chips: backgrounds,
            squiggles: self.squiggles(),
            numbers,
            selection,
            over,
            cursor,
        }
    }

    /// The marks over paragraph `ix` (laid out as `para`), and its checkboxes' squares with
    /// their "[ ]"s' bytes.
    fn marks(&self, ix: usize, para: &blocks::Para, window: &Window) -> (Vec<Paint>, blocks::Tasks) {
        let Some(styled) = &self.styled else {
            return (Vec::new(), Vec::new());
        };
        let start = self.line_start(ix);
        let first = self.rope.line_to_char(ix);
        let last = first + self.line_text(ix).chars().count();
        let mut found: Vec<(Range<usize>, &Mark)> = Vec::new();
        let mut sources = Vec::new();
        for (range, mark) in styled.marks_in(first..last) {
            if range.start < first || range.end > last {
                continue;
            }
            let (a, b) = (self.rope.char_to_byte(range.start), self.rope.char_to_byte(range.end));
            if matches!(mark, Mark::Task(_)) {
                sources.push(a..b);
            }
            // A formula's drawing covers what is kept of its source, the rest being hidden.
            found.push((para.view.to_view(a - start)..para.view.to_view(b - start), mark));
        }
        let (paints, squares) = blocks::marks(para, &found, &self.theme, &|latex, size| self.formula(latex, size, window), window);
        (paints, squares.into_iter().zip(sources).collect())
    }

    /// The panels behind the blocks in view (`bounds`, its text column `width` wide): a panel
    /// running on above or below the paragraphs laid out reaches past the view.
    fn panels(&self, bounds: Bounds<Pixels>, width: Pixels) -> Vec<Paint> {
        let (Some(styled), Some(top), Some(bottom)) = (&self.styled, self.shown.first(), self.shown.last()) else {
            return Vec::new();
        };
        let chars = self.rope.len_chars();
        let first = self.rope.line_to_char(top.line);
        let last = self.rope.line_to_char(bottom.line) + self.line_text(bottom.line).chars().count();
        let mut out = Vec::new();
        for (range, look) in styled.panels.iter().take_while(|(r, _)| r.start <= last) {
            if range.end < first || range.end > chars {
                continue;
            }
            let (a, b) = (self.rope.char_to_line(range.start), self.rope.char_to_line(range.end));
            let shown = |line: usize| self.shown.iter().find(|s| s.line == line);
            // A code block drawn whole (a Mermaid diagram) has no box behind it, as in GTK nevis.
            if matches!(look, crate::markdown::Panel::Code) && self.shown.iter().any(|s| s.drawn && (a..=b).contains(&s.line)) {
                continue;
            }
            let y0 = shown(a).map_or(bounds.top() - px(100.), |s| s.top);
            let y1 = shown(b).map_or(bounds.bottom() + px(100.), |s| s.top + s.height);
            // Its direction: its first strong letter's, as Pango's base direction.
            let rtl = self.rope.slice(range.clone()).chunks().find_map(|c| c.chars().find_map(bidi::strong_dir)) == Some(true);
            out.push(Paint::Quad(blocks::panel(*look, rtl, y0, y1, self.text_left, width, &self.theme)));
        }
        out
    }

    /// Ticks a task's box or empties it (`task`: its "[ ]"'s bytes), as one undo step, the
    /// caret staying where it is.
    fn toggle_task(&mut self, task: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mark) = self.rope.byte_slice(task.start + 1..task.end).chars().next() else {
            return;
        };
        let (range, text) = blocks::tick(mark, task.start + 1);
        let (sel, reversed) = (self.sel.clone(), self.reversed);
        let recorded = self.apply(range.clone(), text, false);
        let moved = |p: usize| if p >= range.end { p + text.len() - range.len() } else { p };
        self.sel = moved(sel.start)..moved(sel.end);
        self.reversed = reversed;
        if recorded {
            self.history.set_after(self.selection());
        }
        self.reveal = false;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    /// Lines `changed` got new colours: redrawn if they are in view.
    pub fn highlighted(&mut self, changed: Range<usize>, cx: &mut Context<Self>) {
        if changed.is_empty() {
            return;
        }
        // Bold or italic may wrap differently.
        self.heights.forget(changed.clone());
        let in_view = self.shown.first().zip(self.shown.last()).is_some_and(|(first, last)| {
            changed.start <= last.line && changed.end > first.line
        });
        if in_view {
            cx.notify();
        }
    }

    fn toggle_line_numbers(&mut self, _: &ToggleLineNumbers, _: &mut Window, cx: &mut Context<Self>) {
        let options = self.options.clone().with_line_numbers(!self.line_numbers);
        self.set_options(options, cx);
        cx.emit(Event::OptionsChanged);
    }

    /// After every notify: tells the host if the text changed, or became saved or unsaved.
    fn tell(&mut self, cx: &mut Context<Self>) {
        let now = (self.version, self.history.is_modified());
        if now.0 != self.told.0 {
            cx.emit(Event::Edited);
        }
        if now.1 != self.told.1 {
            cx.emit(Event::DirtyChanged(now.1));
        }
        self.told = now;
    }

    /// Draws in `style` from now on (the host's theme changed).
    pub fn set_style(&mut self, style: theme::Style, cx: &mut Context<Self>) {
        if style == self.theme {
            return;
        }
        self.find.set_style(&style, cx);
        self.set_go_to_style(&style, cx);
        self.font_size = style.text_size.into();
        self.theme = style;
        // The fonts and sizes may have changed with it, and the drawings' colours.
        self.heights.forget_all();
        self.forget_drawings();
        cx.notify();
    }

    /// The editor's options, as last set (by the host, or by its own menus and keys).
    pub fn options(&self) -> &Options {
        &self.options
    }

    /// Follows new options (the host's settings changed): only what changed is redone.
    pub fn set_options(&mut self, options: Options, cx: &mut Context<Self>) {
        let now = &options;
        if now.centered() != self.centered {
            self.centered = now.centered();
            self.heights.forget_all();
        }
        let live = now.live_preview() && cfg!(feature = "preview");
        if live != self.live {
            self.live = live;
            // Styled again with the markup hidden, or shown.
            self.styled = None;
            self.parsing = None;
            self.edits.clear();
            self.heights.forget_all();
        }
        if now.line_numbers() != self.line_numbers {
            self.line_numbers = now.line_numbers();
            // Fence lines keep their height beside numbers, and lose it without.
            self.heights.forget_all();
        }
        if now.spell_check() != self.spell.on {
            self.spell.follow(now.spell_check());
        }
        if spelling::dictionaries_differ(&self.options, now) {
            self.spell.reload();
        }
        if !now.autosave() {
            self.autosave_due = None;
        }
        self.options = options;
        cx.notify();
    }

    /// With autosave on, saves a file a second after its text last changed (as GTK nevis). New
    /// notes are left alone: they ask for a name first.
    fn queue_autosave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.history.is_modified() && !self.path.as_os_str().is_empty() && self.options.autosave();
        if !wanted {
            self.autosave_due = None;
            return;
        }
        if self.autosave_due.as_ref().is_some_and(|(version, _)| *version == self.version) {
            return;
        }
        let task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
            // Kept as done for this version: a save that fails is not tried again until the
            // text changes.
            this.update_in(cx, |editor, window, cx| {
                if editor.is_modified() && !editor.asking {
                    editor.write(false, window, cx);
                }
            })
            .ok();
        });
        self.autosave_due = Some((self.version, task));
    }

    fn scroll(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let dy = e.delta.pixel_delta(px(self.font_size * self.theme.line_height)).y;
        self.pending_scroll -= dy;
        cx.notify();
    }

    /// The file's name; for a note not saved yet, its first line (`names::of_text`).
    pub fn display_name(&self) -> String {
        if self.path.as_os_str().is_empty() {
            let head = self.rope.line_to_byte(self.rope.len_lines().min(6));
            return nevis_core::names::of_text(&self.rope.byte_slice(..head).to_string());
        }
        self.path
            .file_name()
            .map_or_else(|| self.path.display().to_string(), |n| n.to_string_lossy().into_owned())
    }

    /// "● notes.md (new file)": the name, whether it has unsaved changes, and any note.
    pub fn title(&self) -> String {
        format!(
            "{}{}{}",
            if self.history.is_modified() { "● " } else { "" },
            self.display_name(),
            self.note.map(|n| format!(" ({n})")).unwrap_or_default()
        )
    }

    /// The file shown; `None` for a note not saved yet.
    pub fn path(&self) -> Option<&std::path::Path> {
        Some(self.path.as_path()).filter(|p| !p.as_os_str().is_empty())
    }

    /// The text differs from the file's (or a new note has text).
    pub fn is_modified(&self) -> bool {
        self.history.is_modified()
    }

    /// Counted up by every change of the text.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The file as last loaded or saved (`None`: not on disk yet).
    pub fn disk(&self) -> Option<Stamp> {
        self.disk
    }

    /// Text that isn't the file's (a draft brought back): unsaved until saved.
    pub fn set_unsaved(&mut self) {
        self.history.forget_saved();
    }

    /// The caret's line and column (in characters), as GTK nevis keeps them.
    pub fn caret_place(&self) -> (u32, u32) {
        let caret = self.cursor();
        let line = self.rope.byte_to_line(caret);
        let column = self.rope.byte_to_char(caret) - self.rope.line_to_char(line);
        (line as u32, column as u32)
    }

    /// The caret to `line`, `column` (clamped to the note), and shown.
    pub fn go_to_place(&mut self, line: u32, column: u32, cx: &mut Context<Self>) {
        let line = (line as usize).min(self.rope.len_lines() - 1);
        let (start, end) = self.line_bounds(self.line_start(line));
        let chars = self.rope.byte_to_char(start) + column as usize;
        let at = self.rope.char_to_byte(chars.min(self.rope.byte_to_char(end)));
        self.move_to(at, cx);
    }

    /// As `go_to_place`, that line at the top of the view: pictures above it, sized only once
    /// loaded, can't push it out of view.
    pub fn go_to_place_on_top(&mut self, line: u32, column: u32, cx: &mut Context<Self>) {
        self.go_to_place(line, column, cx);
        (self.top_line, self.top_offset) = (self.rope.byte_to_line(self.cursor()), px(0.));
    }

    /// Asks `(message, detail)` with `answers` (in the window), then runs `then` with the one
    /// picked.
    fn ask(
        &mut self,
        level: PromptLevel,
        (message, detail): (&str, &str),
        answers: &[&str],
        then: impl FnOnce(&mut Self, usize, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.asking = true;
        // The host's own dialog: `window.prompt` shows what the host's prompt builder draws.
        let answer = window.prompt(level, message, Some(detail), answers, cx);
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await.ok();
            let done = this.update_in(cx, |editor, window, cx| {
                editor.asking = false;
                window.focus(&editor.focus, cx);
                if let Some(choice) = choice {
                    then(editor, choice, window, cx);
                }
            });
            if let Err(err) = done {
                eprintln!("libnevis: no editor for the answer: {err}");
            }
        })
        .detach();
    }

    /// Shows `message` and `detail` in the host's dialog (and on stderr); the editor has the focus
    /// again once it is closed.
    pub fn alert(&mut self, message: &str, detail: &str, window: &mut Window, cx: &mut Context<Self>) {
        eprintln!("libnevis: {message}: {detail}");
        self.ask(PromptLevel::Critical, (message, detail), &["OK"], |_, _, _, _| {}, window, cx);
    }

    fn save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        // The host decides (nevis-editor calls `save_now`); from a rendered half, for its source.
        cx.emit(Event::SaveRequested);
    }

    /// Saves to the file; true if saved. Asks first if another program changed the file since
    /// it was loaded or saved (unless `overwrite`); a failed save is shown, and keeps the text.
    /// shortcut: written on the UI thread (a 1 MB note takes a few ms with the flush); move it
    /// to the background if slow disks make typing stutter.
    fn write(&mut self, overwrite: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.asking {
            return false;
        }
        if self.path.as_os_str().is_empty() {
            self.save_as(&SaveAs, window, cx);
            return false;
        }
        if !overwrite && file::compare(self.disk, file::stamp(&self.path)) == Disk::Changed {
            self.ask(
                PromptLevel::Warning,
                (
                    "The file changed on disk",
                    "Saving will overwrite the changes made outside nevis.",
                ),
                &["Cancel", "Overwrite"],
                |editor, choice, window, cx| {
                    if choice == 1 {
                        editor.write(true, window, cx);
                    }
                },
                window,
                cx,
            );
            return false;
        }
        let path = self.path.clone();
        let Some(stamp) = self.save_to(&path, window, cx) else { return false };
        self.disk = stamp;
        self.saved(cx);
        true
    }

    /// Writes the text to `path`: its new stamp, or `None` once the user is told why not.
    fn save_to(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) -> Option<Option<Stamp>> {
        match file::save(path, &self.rope) {
            Ok(stamp) => Some(stamp),
            Err(err) => {
                // The reason first: a narrow box cuts the rest.
                let detail = format!("{err}. Your text is still here, not saved. ({})", path.display());
                self.alert("Could not save the file", &detail, window, cx);
                None
            }
        }
    }

    /// The text is in its file now.
    fn saved(&mut self, cx: &mut Context<Self>) {
        self.history.mark_saved();
        self.kept_mine = false;
        self.note = None;
        cx.notify();
    }

    fn save_as(&mut self, _: &SaveAs, _: &mut Window, cx: &mut Context<Self>) {
        // The rendered half of a side-by-side view: the source is saved under a new name.
        if self.reading.mirror {
            return;
        }
        let target = file::target(&self.path);
        let dir = target
            .parent()
            .filter(|d| d.is_dir())
            .map_or_else(|| PathBuf::from("."), |d| d.to_owned());
        cx.emit(Event::SaveAsRequested { dir, name: self.display_name() });
    }

    /// Saves to `path`, the host's answer to `Event::SaveAsRequested` (its dialog already asked
    /// before replacing a file); the tab follows the file there.
    pub fn save_as_to(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // Written first: if that fails, the tab stays on its old file and no attachment moves.
        if self.save_to(&path, window, cx).is_none() {
            return;
        }
        let first = self.path.as_os_str().is_empty();
        self.moved_to(path, window, cx);
        self.saved(cx);
        if first {
            // Pasted images move beside the note now it has a folder; their links follow, saved
            // again.
            self.settle_attachments(window, cx);
            if self.is_modified() {
                self.write(true, window, cx);
            }
        }
    }

    /// The file was renamed or moved to `path` (from the sidebar): the tab follows it, unsaved
    /// changes kept.
    pub fn moved_to(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.markdown = is_markdown(&path);
        self.heights.forget_all();
        self.syntax = Highlights::new(&path, self.rope.len_lines(), self.markdown);
        self.path = path;
        self.disk = file::stamp(&self.path);
        self.watch(window, cx);
        cx.notify();
    }

    /// Saves now (Save as for a new note); true if saved.
    pub fn save_now(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.write(false, window, cx)
    }

    /// Before the tab closes: true if it may close now; otherwise asks about the unsaved
    /// changes and sends `Event::Close` once they are saved or let go.
    pub fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.unless_unsaved(|_, _, cx| cx.emit(Event::CloseRequested), window, cx)
    }

    /// True if nothing is unsaved; otherwise asks to save, and runs `then` once the changes are
    /// saved or let go.
    fn unless_unsaved(
        &mut self,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.history.is_modified() {
            return true;
        }
        if self.asking {
            return false;
        }
        let message = format!("Save changes to “{}”?", self.display_name());
        self.ask(
            PromptLevel::Warning,
            (&message, "Your changes will be lost if you don't save them."),
            &["Cancel", "Don't Save", "Save"],
            move |editor, choice, window, cx| match choice {
                1 => then(editor, window, cx),
                2 if editor.write(false, window, cx) => then(editor, window, cx),
                _ => {}
            },
            window,
            cx,
        );
        false
    }

    /// The character at screen point `p` if a click there follows a link, as in GTK nevis: in
    /// Live Preview on a line not being edited, or anywhere with `ctrl`. Its buffer offset.
    fn followable_at(&self, p: Point<Pixels>, ctrl: bool) -> Option<usize> {
        let styled = self.styled.as_ref()?;
        let at = self.index_at(p)?;
        let line = self.rope.byte_to_line(at);
        // Past a line's end isn't on it.
        if at == self.line_bounds(at).1 || !(ctrl || (self.hides() && !self.editing_lines().contains(&line))) {
            return None;
        }
        styled
            .span_at(&[Kind::LinkText, Kind::Url, Kind::Tag], self.rope.byte_to_char(at))
            .map(|_| at)
    }

    /// Follows the link at byte `at`: web addresses through the host, a heading of this note
    /// there, other notes and files through the window (a new tab with `new_tab`: Ctrl+click);
    /// a #tag there is searched for in the folder.
    fn follow(&mut self, at: usize, new_tab: bool, cx: &mut Context<Self>) {
        let tag = self.styled.as_ref().and_then(|s| s.span_at(&[Kind::Tag], self.rope.byte_to_char(at)));
        if let Some(tag) = tag {
            let (start, end) = (self.rope.char_to_byte(tag.start), self.rope.char_to_byte(tag.end));
            return cx.emit(Event::Tag(self.rope.byte_slice(start..end).to_string()));
        }
        let Some(url) = links::at(&self.rope.to_string(), at) else {
            return;
        };
        if links::has_scheme(&url) {
            return cx.emit(Event::OpenUrl(url));
        }
        let target = links::split(&url);
        if target.path.is_empty() {
            if let Some(heading) = target.heading {
                self.jump_to_heading(&heading, cx);
            }
            return;
        }
        cx.emit(Event::Link { target: target.path, heading: target.heading, new_tab });
    }

    /// Selects bytes `in_line` of `line` (a search hit), that line shown.
    pub fn select_on_line(&mut self, line: usize, in_line: Range<usize>, cx: &mut Context<Self>) {
        let line = line.min(self.rope.len_lines() - 1);
        let (start, end) = self.line_bounds(self.line_start(line));
        let rope = &self.rope;
        let clamp = |at: usize| rope.char_to_byte(rope.byte_to_char((start + at).min(end)));
        let (from, to) = (clamp(in_line.start), clamp(in_line.end));
        self.move_to(from, cx);
        self.place(to, true);
    }

    /// Shows `path` in this editor instead (a new note if it isn't there yet), at `heading`.
    pub fn open(&mut self, path: PathBuf, heading: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let disk = file::stamp(&path);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(err) => {
                let detail = format!("{err} ({})", path.display());
                return self.alert("Could not open the note", &detail, window, cx);
            }
        };
        // Before `reload`: it picks the language from them.
        self.markdown = is_markdown(&path);
        self.path = path;
        self.reload(&text, disk, window, cx);
        self.reading_reset(&text);
        self.note = disk.is_none().then_some("new file");
        self.sel = 0..0;
        (self.top_line, self.top_offset) = (0, px(0.));
        self.hand = false;
        self.watch(window, cx);
        if let Some(heading) = heading {
            self.jump_to_heading(&heading, cx);
        }
    }

    /// The caret to the heading a `#heading` link names, that heading at the top of the view.
    /// shortcut: not `#^block` ids yet (GTK nevis follows them too).
    pub fn jump_to_heading(&mut self, target: &str, cx: &mut Context<Self>) {
        let headings = nevis_core::outline::headings(&self.rope.to_string());
        if let Some(heading) = headings.iter().find(|h| nevis_core::anchors::points_at(target, &h.text)) {
            self.go_to_heading_line(heading.line, cx);
        }
    }

    /// The caret to the start of the heading on `line`, that line at the top of the view.
    pub fn go_to_heading_line(&mut self, line: usize, cx: &mut Context<Self>) {
        let line = line.min(self.rope.len_lines() - 1);
        (self.top_line, self.top_offset) = (line, px(0.));
        self.move_to(self.line_start(line), cx);
    }

    /// Another program may have written or deleted the file: as GTK nevis, a note with no
    /// unsaved changes reloads, one with changes asks (once, until the next save).
    fn check_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking {
            return;
        }
        let now = file::stamp(&self.path);
        match file::compare(self.disk, now) {
            Disk::Same => {}
            Disk::Deleted => {
                self.note = Some("deleted on disk");
                cx.notify();
            }
            Disk::Changed => {
                let text = match std::fs::read_to_string(&self.path) {
                    Ok(text) => text,
                    Err(err) => {
                        eprintln!("libnevis: {}: {err}", self.path.display());
                        self.note = Some("changed on disk, unreadable");
                        cx.notify();
                        return;
                    }
                };
                if self.rope == text.as_str() {
                    // Touched, or written with the same text.
                    self.disk = now;
                    self.note = None;
                    cx.notify();
                } else if !self.history.is_modified() {
                    self.reload(&text, now, window, cx);
                } else if !self.kept_mine {
                    let message = format!("“{}” changed on disk", self.display_name());
                    self.ask(
                        PromptLevel::Warning,
                        (
                            &message,
                            "Reload it and lose your unsaved changes here, or keep your version?",
                        ),
                        // Keep Mine last: Enter (and Esc) keep the unsaved changes.
                        &["Reload", "Keep Mine"],
                        move |editor, choice, window, cx| {
                            if choice == 0 {
                                // As it is now, which may be newer than when asked.
                                let now = file::stamp(&editor.path);
                                match std::fs::read_to_string(&editor.path) {
                                    Ok(text) => editor.reload(&text, now, window, cx),
                                    Err(err) => {
                                        let detail = format!("{}: {err}", editor.path.display());
                                        editor.alert("Could not reload the file", &detail, window, cx);
                                    }
                                }
                            } else {
                                // Their version seen and turned down: saves write over it
                                // without asking again.
                                editor.kept_mine = true;
                                editor.disk = now;
                            }
                        },
                        window,
                        cx,
                    );
                }
            }
        }
    }

    /// The text replaced by the file's (as GTK nevis: a fresh undo history), the caret and the
    /// scroll kept about where they were.
    fn reload(&mut self, text: &str, stamp: Option<Stamp>, window: &mut Window, cx: &mut Context<Self>) {
        let caret = self.cursor();
        self.rope = Rope::from_str(text);
        self.version += 1;
        self.styled = None;
        self.parsing = None;
        let lines = self.rope.len_lines();
        self.heights = scroll::Heights::new(line_chars(&self.rope, 0..lines));
        self.goal = None;
        self.auto_closed = aids::AutoClosed::default();
        self.syntax = Highlights::new(&self.path, lines, self.markdown);
        self.top_line = self.top_line.min(lines - 1);
        let caret = self.rope.char_to_byte(self.rope.byte_to_char(caret.min(self.rope.len_bytes())));
        self.sel = caret..caret;
        self.reversed = false;
        self.marked = None;
        self.compose = None;
        self.history = History::new();
        self.disk = stamp;
        self.kept_mine = false;
        self.note = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        let forward = self.caret_rtl();
        self.step(forward, cx);
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        let forward = !self.caret_rtl();
        self.step(forward, cx);
    }

    /// Moves the caret one character forward (in reading order) or back, or to the
    /// selection's edge.
    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let to = match (self.sel.is_empty(), forward) {
            (true, true) => self.next_boundary(self.cursor()),
            (true, false) => self.prev_boundary(self.cursor()),
            (false, true) => self.sel.end,
            (false, false) => self.sel.start,
        };
        self.move_to(to, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        let to = if self.caret_rtl() {
            self.next_boundary(self.cursor())
        } else {
            self.prev_boundary(self.cursor())
        };
        self.move_or_select(to, true, cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        let to = if self.caret_rtl() {
            self.prev_boundary(self.cursor())
        } else {
            self.next_boundary(self.cursor())
        };
        self.move_or_select(to, true, cx);
    }

    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        if self.read_scroll(-1., cx) {
            return;
        }
        let to = self.vertical(-1, false);
        self.move_to(to, cx);
    }

    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        if self.read_scroll(1., cx) {
            return;
        }
        let to = self.vertical(1, false);
        self.move_to(to, cx);
    }

    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        let to = self.vertical(-1, true);
        self.move_or_select(to, true, cx);
    }

    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        let to = self.vertical(1, true);
        self.move_or_select(to, true, cx);
    }

    /// The end of the next word (`forward`, in reading order) or the start of the one before,
    /// from `at`; across paragraph ends.
    fn word_from(&self, at: usize, forward: bool) -> usize {
        let ix = self.rope.byte_to_line(at);
        let (start, end) = self.line_bounds(at);
        if forward {
            if at >= end {
                if ix + 1 >= self.rope.len_lines() {
                    return at;
                }
                return self.line_start(ix + 1) + words::next_end(&self.line_text(ix + 1), 0);
            }
            start + words::next_end(&self.line_text(ix), at - start)
        } else {
            if at <= start {
                if ix == 0 {
                    return 0;
                }
                let text = self.line_text(ix - 1);
                return self.line_start(ix - 1) + words::prev_start(&text, text.len());
            }
            start + words::prev_start(&self.line_text(ix), at - start)
        }
    }

    /// Ctrl+← →: by words, following the screen as ← → do (in a right-to-left paragraph ←
    /// goes forward), as GTK nevis: GtkSourceView 5.22's `move_cursor_words` flips the count
    /// when the line's first strong character is right-to-left.
    fn word_move(&mut self, left: bool, select: bool, cx: &mut Context<Self>) {
        let forward = left == self.caret_rtl();
        let to = self.word_from(self.cursor(), forward);
        self.move_or_select(to, select, cx);
    }

    /// Ctrl+↑ ↓: the start of the paragraph (or the one before), the end (or the one after).
    fn paragraph_move(&mut self, down: bool, cx: &mut Context<Self>) {
        let at = self.cursor();
        let (start, end) = self.line_bounds(at);
        let to = match (down, at) {
            (false, at) if at > start => start,
            (false, _) => self.line_bounds(start.saturating_sub(1)).0,
            (true, at) if at < end => end,
            (true, _) => self.line_bounds((end + 1).min(self.rope.len_bytes())).1,
        };
        self.move_to(to, cx);
    }

    /// Home / End: the start or end of the caret's wrapped row (on a wrapped row, the end is
    /// before the space it wraps at); pressed again there, of its paragraph (gpui-kit
    /// `start_of_line_at`, `end_of_line_at`).
    fn row_edge(&mut self, end: bool, select: bool, cx: &mut Context<Self>) {
        let caret = self.cursor();
        let ix = self.rope.byte_to_line(caret);
        let to = match self.laid_out().iter().find(|s| s.line == ix) {
            Some(s) => {
                let (a, b) = s.lines.row_range(s.view.to_view(caret - s.start));
                let b = if b < s.view.text.len()
                    && s.view.text[..b].chars().next_back().is_some_and(char::is_whitespace)
                {
                    b - 1
                } else {
                    b
                };
                s.start + s.view.to_source(if end { b } else { a }).min(s.len)
            }
            None => caret,
        };
        let to = if to == caret {
            let (a, b) = self.line_bounds(caret);
            if end { b } else { a }
        } else {
            to
        };
        self.move_or_select(to, select, cx);
    }

    fn note_edge(&mut self, end: bool, select: bool, cx: &mut Context<Self>) {
        let to = if end { self.rope.len_bytes() } else { 0 };
        self.move_or_select(to, select, cx);
    }

    /// Page Up/Down: scrolls a page (less a row) and takes the caret along, at the same place on
    /// screen.
    fn page(&mut self, down: bool, select: bool, cx: &mut Context<Self>) {
        let row = px(self.font_size * self.theme.line_height);
        let page = (self.view_height - row).max(row);
        if !select && self.read_scroll(if down { page / row } else { -page / row }, cx) {
            return;
        }
        match self.caret_point(self.cursor()) {
            Some((at, h)) => {
                let x = self.goal_x(self.cursor(), at.x);
                self.page_caret = Some((point(x, at.y + h / 2.), select, down));
            }
            None => self.reveal = true,
        }
        self.pending_scroll += if down { page } else { -page };
        cx.notify();
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.sel = 0..self.rope.len_bytes();
        self.reversed = false;
        self.history.seal();
        self.goal = None;
        self.own_primary(cx);
        cx.notify();
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.sel.is_empty() {
            let at = self.cursor();
            if let Some(change) = aids::backspace(&self.rope, at, self.options.auto_close()) {
                return self.aid(change, window, cx);
            }
            let prev = self.prev_boundary(at);
            if prev == at {
                return window.play_system_bell();
            }
            self.edit(prev..at, "", true, window, cx);
            return;
        }
        self.edit(self.sel.clone(), "", false, window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.sel.is_empty() {
            let at = self.cursor();
            let next = self.next_boundary(at);
            if next == at {
                return window.play_system_bell();
            }
            self.edit(at..next, "", true, window, cx);
            return;
        }
        self.edit(self.sel.clone(), "", false, window, cx);
    }

    /// Ctrl+Backspace / Ctrl+Delete: to the word's start before the caret, or its end after it
    /// (in reading order); a selection is deleted as it is.
    fn delete_word(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let range = if self.sel.is_empty() {
            let at = self.cursor();
            let to = self.word_from(at, forward);
            // From a line's edge, its indent or blanks: only the line break or those spaces.
            let edge = if forward { aids::word_forward(&self.rope, at) } else { aids::word_back(&self.rope, at) };
            edge.unwrap_or(at.min(to)..at.max(to))
        } else {
            self.sel.clone()
        };
        if range.is_empty() {
            return window.play_system_bell();
        }
        self.edit(range, "", false, window, cx);
    }

    /// A writing aid's change, as one undo step (a lone line break typed may join the typing).
    fn aid(&mut self, change: aids::Change, window: &mut Window, cx: &mut Context<Self>) {
        if self.reading.on {
            return;
        }
        let single = change.range.is_empty() && change.text == "\n";
        let recorded = self.apply(change.range, &change.text, single);
        self.restore(&Selection { range: change.sel, reversed: change.reversed });
        if recorded {
            self.history.set_after(self.selection());
        }
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    /// An aid of a key typed: one undo step, or a caret move when it changes no text (a closer
    /// typed over).
    fn type_aid(&mut self, change: aids::Change, window: &mut Window, cx: &mut Context<Self>) {
        if change.range.is_empty() && change.text.is_empty() {
            return self.move_to(change.sel.start, cx);
        }
        self.aid(change, window, cx);
    }

    fn enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        let lists = self.options.continue_lists();
        let change = aids::enter(&self.rope, self.sel.clone(), self.cursor(), self.markdown, self.syntax.is_known_code(), lists);
        self.aid(change, window, cx);
    }

    fn newline(&mut self, _: &Newline, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(self.sel.clone(), "\n", self.sel.is_empty(), window, cx);
    }

    fn tab(&mut self, _: &Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.indent(false, window, cx);
    }

    fn outdent(&mut self, _: &Outdent, window: &mut Window, cx: &mut Context<Self>) {
        self.indent(true, window, cx);
    }

    fn indent(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(change) = aids::tab(&self.rope, self.sel.clone(), self.reversed, self.markdown, back) {
            self.aid(change, window, cx);
        }
    }

    fn move_lines(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(change) = aids::move_lines(&self.rope, self.sel.clone(), down) {
            self.aid(change, window, cx);
        }
    }

    fn make_link(&mut self, _: &MakeLink, window: &mut Window, cx: &mut Context<Self>) {
        if self.markdown {
            let change = aids::make_link(&self.selected_text(), self.sel.clone());
            self.aid(change, window, cx);
        }
    }

    /// A table command on the caret's cell; a bell when the caret is not in a table.
    fn table_command(&mut self, how: tables::Edit, window: &mut Window, cx: &mut Context<Self>) {
        let caret = self.cursor();
        let change = (self.markdown && !aids::in_code(&self.rope, self.rope.byte_to_line(caret)))
            .then(|| aids::table(&self.rope, caret, how))
            .flatten();
        match change {
            Some(change) => self.aid(change, window, cx),
            None => window.play_system_bell(),
        }
    }

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked.is_some() || self.reading.on {
            return;
        }
        let Some(e) = self.history.undo() else {
            return window.play_system_bell();
        };
        self.replace(e.start..e.start + e.new.len(), &e.old);
        self.restore(&e.before);
        // A step without pairs (an IME's) keeps them as `replace` moved them.
        if let Some(pairs) = e.pairs_before {
            self.auto_closed = pairs;
        }
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked.is_some() || self.reading.on {
            return;
        }
        let Some(e) = self.history.redo() else {
            return window.play_system_bell();
        };
        self.replace(e.start..e.start + e.old.len(), &e.new);
        self.restore(&e.after);
        // A step without pairs (an IME's) keeps them as `replace` moved them.
        if let Some(pairs) = e.pairs_after {
            self.auto_closed = pairs;
        }
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn selected_text(&self) -> String {
        self.rope.byte_slice(self.sel.clone()).to_string()
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.sel.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.copied_text()));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sel.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.selected_text()));
            self.edit(self.sel.clone(), "", false, window, cx);
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = cx.read_from_clipboard() {
            self.paste_item(item, window, cx);
        }
    }

    /// Pastes `item` as if from the clipboard (a picture becomes an attachment).
    pub fn paste_item(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut Context<Self>) {
        if self.paste_attachment(&item, window, cx) {
            return;
        }
        if let Some(text) = item.text() {
            if self.markdown
                && let Some(change) = aids::paste_link(&self.selected_text(), &text, self.sel.clone())
            {
                return self.aid(change, window, cx);
            }
            self.edit(self.sel.clone(), &text.replace("\r\n", "\n"), false, window, cx);
        }
    }

    fn edit(
        &mut self,
        range: Range<usize>,
        text: &str,
        single: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.reading.on {
            return false;
        }
        self.change(range, text, single, window, cx)
    }

    /// `edit`, in the rendered view too: for changes nevis makes itself (links settled or
    /// followed, files dropped), which must not be lost there; only typing is kept out.
    /// Both return whether an undo step was recorded.
    fn change(
        &mut self,
        range: Range<usize>,
        text: &str,
        single: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let recorded = self.apply(range, text, single);
        window.notify_text_input_changed(&self.focus);
        cx.notify();
        recorded
    }

    /// The word (on the glyph at `glyph`, if known) or paragraph (with its line break) under
    /// `at`, for double and triple clicks.
    fn unit_at(&self, at: usize, glyph: Option<usize>, unit: usize) -> Range<usize> {
        let (start, end) = self.line_bounds(at);
        match unit {
            2 => {
                let glyph = glyph.filter(|g| (start..end).contains(g)).map(|g| g - start);
                let r = words::around_hit(&self.line_text(self.rope.byte_to_line(at)), at - start, glyph);
                start + r.start..start + r.end
            }
            _ => start..(end + 1).min(self.rope.len_bytes()),
        }
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if self.reading.on && self.read_click(e, cx) {
            return;
        }
        if e.click_count == 1
            && !e.modifiers.shift
            && !e.modifiers.alt
            && !e.modifiers.control
            && let Some(task) = blocks::task_at(&self.tasks, e.position)
        {
            if self.reading.mirror {
                return cx.emit(Event::Tick(task));
            }
            return self.toggle_task(task, window, cx);
        }
        if e.click_count == 1
            && !e.modifiers.shift
            && !e.modifiers.alt
            && let Some(at) = self.followable_at(e.position, e.modifiers.control)
        {
            return self.follow(at, e.modifiers.control, cx);
        }
        let Some(hit) = self.hit_at(e.position) else { return };
        let (at, glyph) = (hit.index, hit.glyph);
        self.selecting = true;
        let unit = e.click_count.clamp(1, 3);
        if unit == 1 {
            // Past a row broken inside a word: after its last letter, drawn on that row.
            let at = hit.row_end.unwrap_or(at);
            self.drag = (1, at..at);
            self.move_or_select(at, e.modifiers.shift, cx);
            self.row_end = hit.row_end.filter(|&end| self.sel == (end..end));
        } else {
            let range = self.unit_at(at, glyph, unit);
            self.drag = (unit, range.clone());
            self.sel = range;
            self.reversed = false;
            self.moved();
            cx.notify();
        }
    }

    /// The drag selection ends: on the button's release anywhere, on a move with it up (its
    /// release went elsewhere), on focus leaving.
    fn end_drag(&mut self, cx: &mut Context<Self>) {
        self.autoscroll = None;
        self.drag_after_layout = None;
        if std::mem::take(&mut self.selecting) {
            self.own_primary(cx);
            // The markup of the lines now being edited shows.
            cx.notify();
        }
        self.pressed_go_to(cx);
    }

    /// The pointer over the editor, no drag under way: the hand over what a click follows.
    fn mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            return;
        }
        let hand = blocks::task_at(&self.tasks, e.position).is_some()
            || self.followable_at(e.position, e.modifiers.control).is_some()
            || self.read_target_at(e.position).is_some();
        if hand != self.hand {
            self.hand = hand;
            cx.notify();
        }
    }

    /// A move while dragging, inside the editor or out of it (a window-level listener, as
    /// gpui-kit's `on_drag_move`): the selection follows the pointer, held to the text in view,
    /// and near or past its top or bottom edge the text scrolls on a timer.
    fn drag_move(&mut self, e: &MouseMoveEvent, bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        if e.pressed_button != Some(MouseButton::Left) {
            return self.end_drag(cx);
        }
        let at = point(e.position.x, e.position.y.min(bounds.bottom() - px(1.)).max(bounds.top()));
        self.drag_to(at, cx);
        if self.drag_after_layout.is_some() {
            self.drag_after_layout = Some(at);
        }
        let Some(delta) = autoscroll::delta(e.position.y, bounds) else {
            self.autoscroll = None;
            return;
        };
        if let Some((to, by, _)) = &mut self.autoscroll {
            (*to, *by) = (at, delta);
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(autoscroll::TICK).await;
                let scrolled = this.update(cx, |editor, cx| {
                    let Some((at, delta, _)) = &editor.autoscroll else { return false };
                    let (at, delta) = (*at, *delta);
                    let step = editor.autoscroll_step(delta);
                    if step != px(0.) {
                        // At the point held, in the text as the next layout scrolls it.
                        editor.pending_scroll += step;
                        editor.drag_after_layout = Some(at);
                        cx.notify();
                    } else if editor.drag_after_layout.is_none() {
                        editor.drag_to(at, cx);
                    }
                    true
                });
                if !scrolled.unwrap_or(false) {
                    break;
                }
            }
        });
        self.autoscroll = Some((at, delta, task));
    }

    /// How far one autoscroll tick scrolls: `delta`, short of the text's ends, as gpui-kit
    /// stops at its scroll range. Nothing until the last tick is laid out, which also keeps
    /// the selection from running ahead of the text drawn.
    fn autoscroll_step(&self, delta: Pixels) -> Pixels {
        if self.pending_scroll != px(0.) {
            return px(0.);
        }
        if delta < px(0.) {
            return if self.top_line == 0 { delta.max(-self.top_offset) } else { delta };
        }
        let Some(s) = self.laid_out().last() else { return px(0.) };
        // The last paragraph's bottom stops at the view's: what is left below the view is
        // the last one laid out plus the known heights after it (a drawn block's lines are 0).
        let mut left = s.top + s.height - self.view_bottom;
        for h in self.heights.heights_from(s.line + 1) {
            if left >= delta {
                break;
            }
            match h {
                Some(h) => left += h,
                // Not measured yet: at least a paragraph's worth more, so a full step.
                None => return delta,
            }
        }
        delta.min(left.max(px(0.)))
    }

    /// The selection of a drag extended to screen point `at`.
    /// Redrawn only when it changed, so a drag held still costs no frames.
    fn drag_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let before = (self.sel.clone(), self.reversed);
        let Some(hit) = self.hit_at(at) else { return };
        let (at, glyph) = (hit.index, hit.glyph);
        match &self.drag {
            (1, _) => self.place(hit.row_end.unwrap_or(at), true),
            (unit, first) => {
                // By whole words or paragraphs, from the first one clicked.
                let r = self.unit_at(at, glyph, *unit);
                self.reversed = r.start < first.start;
                self.sel = first.start.min(r.start)..first.end.max(r.end);
                self.moved();
            }
        }
        if (&self.sel, self.reversed) != (&before.0, before.1) {
            cx.notify();
        }
    }

    /// Middle-click: the primary selection pasted where clicked, as in GTK.
    fn middle_click(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if self.reading.on {
            return;
        }
        let Some(text) = cx.read_from_primary().and_then(|item| item.text()) else {
            return;
        };
        let Some(at) = self.index_at(e.position) else { return };
        self.place(at, false);
        self.edit(at..at, &text.replace("\r\n", "\n"), false, window, cx);
    }

    /// Tells the IME where the caret is on screen when it moved (typing, scrolling, a moved
    /// window), as gpui-kit's `ime_anchor` does, so the candidate panel follows the caret.
    /// Text and selection changes are told where they happen.
    fn tell_ime(&mut self, window: &mut Window) {
        if !self.focus.is_focused(window) {
            // Focused again, it tells again.
            self.ime_caret = None;
            return;
        }
        let caret = self.caret_point(self.cursor()).map(|(p, h)| Bounds::new(p, size(px(1.), h)));
        if let Some(caret) = caret
            && self.ime_caret != Some(caret)
        {
            self.ime_caret = Some(caret);
            window.invalidate_character_coordinates();
        }
    }

    /// The composition stops as it is (or was cancelled): what it left is one undo step.
    fn end_composition(&mut self) {
        // The composed text's underline goes with it.
        self.forget_marked();
        if let Some((start, old, sel_before)) = self.compose.take() {
            let now = self.marked.take().map_or(String::new(), |m| {
                self.rope.byte_slice(m).to_string()
            });
            let _ = self.history.record(start, old, now, sel_before, Intent::Atomic);
        }
        self.marked = None;
    }

    /// The lines of the text being composed are shaped again (without its underline).
    fn forget_marked(&mut self) {
        if let Some(m) = &self.marked {
            let len = self.rope.len_bytes();
            let lines = self.rope.byte_to_line(m.start.min(len))..self.rope.byte_to_line(m.end.min(len)) + 1;
            self.heights.forget(lines);
        }
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let offset = offset.min(self.rope.len_bytes());
        self.rope.char_to_utf16_cu(self.rope.byte_to_char(offset))
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let offset = offset.min(self.rope.len_utf16_cu());
        self.rope.char_to_byte(self.rope.utf16_cu_to_char(offset))
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)
            ..self
                .offset_from_utf16(range.end)
                .max(self.offset_from_utf16(range.start))
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }
}

/// The text runs of a paragraph's view, each kind looking as GTK nevis's tag for it (where
/// kinds overlap, the later one's look wins, as tag priority does there): Persian in
/// Vazirmatn (named per run, so bold stays bold), the rest in the text font, code in the code
/// font (all of a file that isn't Markdown); the IME's `marked` range underlined.
pub fn runs_for(view: &View, marked: Option<Range<usize>>, theme: &theme::Style, markdown: bool) -> Vec<TextRun> {
    let c = &theme.colors;
    let mut out = Vec::new();
    let mut at = 0;
    for &(len, kinds) in &view.runs {
        let (mut mono, mut weight, mut italic, mut color) = (!markdown, FontWeight::NORMAL, false, c.text);
        let (mut underline, mut strike) = (false, false);
        for kind in style::ALL.into_iter().filter(|&k| markdown::has(kinds, k)) {
            match kind {
                Kind::Quote => color = c.quote,
                Kind::CodeBlock => (mono, color) = (true, c.code),
                Kind::Frontmatter | Kind::Html => (mono, color) = (true, c.dim),
                Kind::Table => mono = true,
                Kind::H1 | Kind::H2 | Kind::H3 | Kind::H4 | Kind::H5 | Kind::H6 => {
                    (weight, color) = (FontWeight(650.), c.heading);
                }
                Kind::Strong => weight = FontWeight::BOLD,
                Kind::Emphasis => italic = true,
                Kind::Strike => (strike, color) = (true, c.dim),
                // Their backgrounds are drawn behind them (see `chips`).
                Kind::Highlight => {}
                Kind::Code => (mono, color) = (true, c.code),
                Kind::LinkText => (color, underline) = (c.link, true),
                Kind::Tag => color = c.accent,
                Kind::ListMarker => (color, weight) = (c.bullet, FontWeight::BOLD),
                Kind::Task => (mono, color, weight) = (true, c.accent, FontWeight::BOLD),
                Kind::Url => color = c.dim,
                Kind::Comment => (color, italic) = (c.dim, true),
                Kind::Marker => color = c.marker,
            }
        }
        // Drawn over (`markdown::CLEAR`): there, unseen.
        let color = if kinds & markdown::CLEAR != 0 { gpui::transparent_black() } else { hsla(color) };
        let mut piece_at = at;
        for (piece, persian) in fonts::by_script(&view.text[at..at + len]) {
            let family = match (persian, mono) {
                (true, _) => fonts::PERSIAN.into(),
                (false, false) => theme.body.clone(),
                (false, true) => theme.mono.clone(),
            };
            let line = |color| UnderlineStyle {
                color: Some(color),
                thickness: px(1.),
                wavy: false,
            };
            let run = TextRun {
                len: 0,
                font: Font {
                    style: if italic { FontStyle::Italic } else { FontStyle::Normal },
                    ..fonts::font(family, weight)
                },
                color,
                background_color: None,
                underline: underline.then(|| line(color)),
                strikethrough: strike.then(|| StrikethroughStyle {
                    thickness: px(1.),
                    color: Some(color),
                }),
            };
            let end = piece_at + piece;
            let mut cuts = vec![piece_at, end];
            if let Some(m) = &marked {
                cuts.extend(
                    [m.start, m.end]
                        .into_iter()
                        .filter(|&c| c > piece_at && c < end),
                );
            }
            cuts.sort_unstable();
            for w in cuts.windows(2) {
                let underlined = marked
                    .as_ref()
                    .is_some_and(|m| w[0] >= m.start && w[1] <= m.end);
                out.push(TextRun {
                    len: w[1] - w[0],
                    underline: if underlined { Some(line(color)) } else { run.underline },
                    ..run.clone()
                });
            }
            piece_at = end;
        }
        at += len;
    }
    out.retain(|r| r.len > 0);
    out
}

/// The backgrounds in a paragraph's `view`, its rows laid out as `lines` from `origin`, a piece
/// on each row: highlights' (GTK nevis's tag background), and the rounded chips behind inline
/// code and #tags (as its `chips`). Drawn here rather than by GPUI's text runs, which go
/// wrong in right-to-left text.
fn chips(view: &View, lines: &Lines, origin: Point<Pixels>, theme: &theme::Style) -> Vec<PaintQuad> {
    let c = &theme.colors;
    let mut out = Vec::new();
    let kinds = [
        (Kind::Highlight, Rgb { a: 0.32, ..c.changed }, px(0.), px(0.)),
        (Kind::Code, c.code_background, px(2.), px(4.)),
        (Kind::Tag, Rgb { a: 0.10, ..c.accent }, px(2.), px(4.)),
    ];
    for (kind, color, pad, radius) in kinds {
        for range in view.stretches(kind) {
            for b in lines.spans(range.start, range.end) {
                let b = Bounds::new(
                    origin + b.origin + point(-pad, px(1.)),
                    size(b.size.width + pad * 2., (b.size.height - px(2.)).max(px(1.))),
                );
                out.push(fill(b, hsla(color)).corner_radii(radius));
            }
        }
    }
    out
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.rope.byte_slice(range).to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.sel),
            reversed: self.reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sel = self.range_from_utf16(&range_utf16);
        self.reversed = false;
        // A caret the IME moved ends the undo step and forgets the goal, as a key's move does.
        self.moved();
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.rope.len_utf16_cu())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.end_composition();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .map(|r| self.range_from_utf16(&r))
            .or(self.marked.clone())
            .unwrap_or(self.sel.clone());
        if self.compose.is_some() && self.marked.as_ref() == Some(&range) {
            // The composition committed: one undo step from before it started.
            if let Some((start, old, sel_before)) = self.compose.take() {
                self.replace(range, text);
                let _ = self.history.record(start, old, text.to_owned(), sel_before, Intent::Atomic);
            }
            window.notify_text_input_changed(&self.focus);
            cx.notify();
            return;
        }
        self.end_composition();
        if range == self.sel
            && !self.reading.on
            && self.options.auto_close()
            && let Some(change) = aids::auto_close(&self.rope, range.clone(), text, self.markdown, &self.auto_closed)
        {
            let (range, text) = (change.range.clone(), change.text.clone());
            let version = self.version;
            self.type_aid(change, window, cx);
            self.auto_closed.record(&range, &text);
            if self.version != version {
                // Redo tracks the pair typed too.
                self.history.set_pairs_after(self.auto_closed.clone());
            }
            return;
        }
        // A key typed (one character) may join the typing before it.
        let single = text.chars().count() == 1;
        self.edit(range, text, single, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        new_selected_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .map(|r| self.range_from_utf16(&r))
            .or(self.marked.clone())
            .unwrap_or(self.sel.clone());
        if self.compose.is_some() && self.marked.as_ref() != Some(&range) {
            self.end_composition();
        }
        if self.compose.is_none() {
            let old = self.rope.byte_slice(range.clone()).to_string();
            self.compose = Some((range.start, old, self.selection()));
        }
        // The text being composed isn't an undo step until it is committed.
        self.replace(range.clone(), text);
        self.marked = (!text.is_empty()).then(|| range.start..range.start + text.len());
        if let Some(selected) = new_selected_utf16 {
            let base = self.offset_to_utf16(range.start);
            let len = text.encode_utf16().count();
            self.sel = self
                .range_from_utf16(&(base + selected.start.min(len)..base + selected.end.min(len)));
        }
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16);
        // Not laid out (scrolled away, or edited since the last frame): the caret as last
        // drawn, as gpui-kit falls back to its last caret.
        let Some((a, h)) = self.caret_point(range.start) else {
            return self.ime_caret;
        };
        let b = self.caret_point(range.end).map_or(a, |(b, _)| b);
        let right = if a.y == b.y { a.x.max(b.x) } else { a.x };
        Some(Bounds::from_corners(
            point(a.x.min(right), a.y),
            point(right.max(a.x + px(1.)), a.y + h),
        ))
    }

    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.index_at(p).map(|at| self.offset_to_utf16(at))
    }
}

/// What a frame paints: each paragraph's shaped text with its origin, alignment and row
/// height; the chips behind code and tags; the selection; the caret.
struct Painted {
    lines: Vec<(Rc<Shaped>, Point<Pixels>, TextAlign, Pixels)>,
    /// The caret's paragraph's background, under everything.
    current_line: Option<PaintQuad>,
    /// Panels behind blocks, under everything; marks and drawings over the text.
    behind: Vec<Paint>,
    chips: Vec<PaintQuad>,
    /// Misspelled words' wavy underlines: where each starts, its width and look.
    squiggles: Vec<(Point<Pixels>, Pixels, UnderlineStyle)>,
    /// Line numbers, with their line's row height.
    numbers: Vec<(ShapedLine, Point<Pixels>, Pixels)>,
    selection: Vec<PaintQuad>,
    over: Vec<Paint>,
    cursor: Option<PaintQuad>,
}

struct EditorElement {
    editor: Entity<Editor>,
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = Painted;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Painted {
        self.editor
            .update(cx, |editor, cx| editor.layout(bounds, window, cx))
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        painted: &mut Painted,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.editor.read(cx).focus.clone();
        // The rendered view takes no typing.
        if !self.editor.read(cx).reading.on {
            window.handle_input(
                &focus,
                ElementInputHandler::new(bounds, self.editor.clone()),
                cx,
            );
            self.editor.update(cx, |editor, _| editor.tell_ime(window));
        }
        // A drag goes on outside the editor, which hover-only listeners would miss.
        let editor = self.editor.clone();
        window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
            if phase.bubble() && editor.read(cx).selecting {
                editor.update(cx, |editor, cx| editor.drag_move(e, bounds, cx));
            }
        });
        let editor = self.editor.clone();
        window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
            if phase.bubble() && e.button == MouseButton::Left && editor.read(cx).selecting {
                editor.update(cx, |editor, cx| editor.end_drag(cx));
            }
        });
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            // As GtkSourceView: only in the active window (focused or not).
            if let Some(quad) = painted.current_line.take()
                && window.is_window_active()
            {
                window.paint_quad(quad);
            }
            for item in &painted.behind {
                item.paint(window, cx);
            }
            for quad in painted.chips.drain(..).chain(painted.selection.drain(..)) {
                window.paint_quad(quad);
            }
            let width = self.editor.read(cx).heights_width;
            for (shaped, origin, align, line_height) in &painted.lines {
                let line = &shaped.line;
                let line_bounds = Bounds::new(*origin, size(width, line.size(*line_height).height));
                if let Err(err) =
                    line.paint(*origin, *line_height, *align, Some(line_bounds), window, cx)
                {
                    eprintln!("libnevis: paint: {err}");
                }
            }
            for item in &painted.over {
                item.paint(window, cx);
            }
            for (origin, width, style) in &painted.squiggles {
                window.paint_underline(*origin, *width, style);
            }
            for (number, origin, line_height) in &painted.numbers {
                if let Err(err) =
                    number.paint(*origin, *line_height, TextAlign::Left, None, window, cx)
                {
                    eprintln!("libnevis: paint: {err}");
                }
            }
            if focus.is_focused(window)
                && self.editor.read(cx).caret_shown(cx)
                && let Some(cursor) = painted.cursor.take()
            {
                window.paint_quad(cursor);
            }
        });
        self.editor
            .update(cx, |editor, cx| {
                crate::bench::painted(editor, window, cx);
                editor.switch_painted();
            });
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_find(cx);
        self.queue_autosave(window, cx);
        let a11y = self.sync_caret(window, cx);
        let note = div()
            .id("editor")
            .role(if self.reading.on { gpui::Role::Document } else { gpui::Role::MultilineTextInput })
            .aria_label(if self.reading.on { "Note, rendered" } else { "Note" });
        let note = self
            .with_a11y_text(note, a11y, cx)
            .key_context("Text")
            .track_focus(&self.focus)
            .cursor(if self.hand { CursorStyle::PointingHand } else { CursorStyle::IBeam })
            .size_full()
            // No background of its own: the page under it is a rounded panel in that colour.
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::save_as))
            .on_action(cx.listener(Self::toggle_line_numbers))
            .on_action(cx.listener(Self::tab))
            .on_action(cx.listener(Self::outdent))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::make_link))
            .on_action(cx.listener(|e, _: &MoveLinesUp, w, cx| e.move_lines(false, w, cx)))
            .on_action(cx.listener(|e, _: &MoveLinesDown, w, cx| e.move_lines(true, w, cx)))
            .on_action(cx.listener(|e, _: &TableAddColumn, w, cx| e.table_command(tables::Edit::AddColumn, w, cx)))
            .on_action(cx.listener(|e, _: &TableDeleteColumn, w, cx| e.table_command(tables::Edit::DeleteColumn, w, cx)))
            .on_action(cx.listener(|e, _: &TableAlignLeft, w, cx| {
                e.table_command(tables::Edit::Align(tables::Align::Left), w, cx)
            }))
            .on_action(cx.listener(|e, _: &TableAlignCenter, w, cx| {
                e.table_command(tables::Edit::Align(tables::Align::Center), w, cx)
            }))
            .on_action(cx.listener(|e, _: &TableAlignRight, w, cx| {
                e.table_command(tables::Edit::Align(tables::Align::Right), w, cx)
            }))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(|e, _: &DeleteWordBack, w, cx| e.delete_word(false, w, cx)))
            .on_action(cx.listener(|e, _: &DeleteWordForward, w, cx| e.delete_word(true, w, cx)))
            .on_action(cx.listener(|e, _: &WordLeft, _, cx| e.word_move(true, false, cx)))
            .on_action(cx.listener(|e, _: &WordRight, _, cx| e.word_move(false, false, cx)))
            .on_action(cx.listener(|e, _: &SelectWordLeft, _, cx| e.word_move(true, true, cx)))
            .on_action(cx.listener(|e, _: &SelectWordRight, _, cx| e.word_move(false, true, cx)))
            .on_action(cx.listener(|e, _: &ParagraphUp, _, cx| e.paragraph_move(false, cx)))
            .on_action(cx.listener(|e, _: &ParagraphDown, _, cx| e.paragraph_move(true, cx)))
            .on_action(cx.listener(|e, _: &Home, _, cx| e.row_edge(false, false, cx)))
            .on_action(cx.listener(|e, _: &End, _, cx| e.row_edge(true, false, cx)))
            .on_action(cx.listener(|e, _: &SelectHome, _, cx| e.row_edge(false, true, cx)))
            .on_action(cx.listener(|e, _: &SelectEnd, _, cx| e.row_edge(true, true, cx)))
            .on_action(cx.listener(|e, _: &NoteStart, _, cx| e.note_edge(false, false, cx)))
            .on_action(cx.listener(|e, _: &NoteEnd, _, cx| e.note_edge(true, false, cx)))
            .on_action(cx.listener(|e, _: &SelectNoteStart, _, cx| e.note_edge(false, true, cx)))
            .on_action(cx.listener(|e, _: &SelectNoteEnd, _, cx| e.note_edge(true, true, cx)))
            .on_action(cx.listener(|e, _: &PageUp, _, cx| e.page(false, false, cx)))
            .on_action(cx.listener(|e, _: &PageDown, _, cx| e.page(true, false, cx)))
            .on_action(cx.listener(|e, _: &SelectPageUp, _, cx| e.page(false, true, cx)))
            .on_action(cx.listener(|e, _: &SelectPageDown, _, cx| e.page(true, true, cx)))
            .on_scroll(cx.listener(Self::scroll))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::middle_click))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_drop(cx.listener(Self::drop_files))
            .relative()
            .child(EditorElement {
                editor: cx.entity(),
            })
            .child(crate::scrollbar::vertical("note-bar", &self.bar).color(hsla(self.theme.colors.text)));
        let note = self.with_completion(note, window, cx);
        let note = self.with_spelling(note, window, cx);
        let note = self.with_go_to_bar(note, cx);
        self.with_find_bar(note, window, cx)
    }
}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

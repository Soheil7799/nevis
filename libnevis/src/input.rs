//! A text input for any GPUI host: one line (the find bar's field) or several (a chat box),
//! built from the editor's parts rather than the editor itself.
//!
//! - Lines wrap, and each takes its own direction: a Persian line reads right to left, its
//!   caret, arrows and clicks following it (`lines.rs` over `bidi.rs`).
//! - A multi-line input grows with its text from `min_rows` to `max_rows` rows, then scrolls,
//!   with the libnevis scrollbar.
//! - Enter submits ([`InputEvent::Submit`]); in a multi-line input only with
//!   [`Input::submit_on_enter`], Shift+Enter adding a line. The text is kept, or cleared with
//!   [`Input::keep_on_submit`]`(false)`.
//! - ↑ on the first row and ↓ on the last are handed to the owner ([`InputEvent::UpAtTop`],
//!   [`InputEvent::DownAtBottom`]: a chat recalls earlier messages), and so is a pasted
//!   picture ([`InputEvent::PastePictures`]).
//! - Undo in GTK's steps (`history.rs`), Ctrl+arrows and Ctrl+Backspace/Delete by Unicode
//!   words (`words.rs`, `aids.rs`: a Persian word with its ZWNJ is one), double and triple
//!   click and drag by word and line, ↑ ↓ keeping their column (`motion.rs`), the primary
//!   selection (a middle click pastes it), IME composition, screen-reader text runs
//!   (`a11y.rs`) and a blinking caret (`caret.rs`).
//!
//! Its keys are `libnevis::Input…` actions under the `Input` key context, bound by
//! [`crate::bind_default_keys`]. Keys it has no use for go on to the elements around it (GPUI
//! propagation): Enter after a submit, Shift+Enter in one line, ↑ ↓ at the edges, Ctrl+Home
//! and Ctrl+End at the text's ends, Ctrl+C with nothing selected and a paste of neither text
//! nor pictures. Its text size and line height are the GPUI text style around it; its colours
//! and fonts come from the host's [`Style`].
//!
//! The text input handling follows Zed's GPUI `examples/input.rs` (Apache-2.0, Copyright Zed
//! Industries, Inc., licence in `vendor/zed/LICENSE-APACHE`), as `editor.rs` does, by way of
//! loom's `ui/src/text_input.rs` (MIT, same author). The options (`multi_line`, `auto_grow`,
//! `submit_on_enter`) and Enter's propagation after a submit follow gpui-kit's input state
//! (Longbridge, Apache-2.0, commit 1c59d66, `crates/base/src/input/base/state.rs:2515-2633`
//! and `base/mode.rs:99-275`).
//!
//! ```no_run
//! use gpui::{Context, Entity, Window, div, prelude::*};
//! use libnevis::input::{Input, InputEvent};
//!
//! struct Chat { composer: Entity<Input> }
//!
//! impl Chat {
//!     fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
//!         let composer = cx.new(|cx| {
//!             Input::new(cx)
//!                 .label("Message")
//!                 .placeholder("Write a message…")
//!                 .auto_grow(1, 8)
//!                 .submit_on_enter(true)
//!                 .keep_on_submit(false)
//!         });
//!         cx.subscribe(&composer, |_, _, event: &InputEvent, _| {
//!             if let InputEvent::Submit(text) = event {
//!                 println!("send {text}");
//!             }
//!         })
//!         .detach();
//!         composer.update(cx, |c, cx| c.focus(window, cx));
//!         Chat { composer }
//!     }
//! }
//!
//! impl Render for Chat {
//!     fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
//!         div().w_full().child(self.composer.clone())
//!     }
//! }
//! ```

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, Bounds, ClipboardEntry, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, FontWeight, GlobalElementId, Hsla, Image, LayoutId,
    Div, MouseButton, MouseDownEvent, MouseMoveEvent, PaintQuad, Pixels, Point, ScrollEvent, SharedString, Size, Stateful, TextAlign,
    TextRun, UTF16Selection, UnderlineStyle, Window, WrappedLine, actions, div, fill, point, prelude::*, px, relative,
    size,
};
use ropey::Rope;
use unicode_segmentation::UnicodeSegmentation;

use crate::caret::Caret;
use crate::history::{History, Intent, Selection};
use crate::lines::Lines;
use crate::motion::{self, Goal};
use crate::scrollbar::{self, ScrollbarHandle};
use crate::theme::{Style, hsla};
use crate::{a11y, aids, bidi, fonts, words};

actions!(
    libnevis,
    [
        /// Deletes the selection, or the character before the caret.
        InputBackspace,
        /// Deletes the selection, or the character after the caret.
        InputDelete,
        /// Deletes the selection, or back to the start of the word before the caret.
        InputDeleteWordBack,
        /// Deletes the selection, or on to the end of the word after the caret.
        InputDeleteWordForward,
        /// One character left on screen.
        InputLeft,
        /// One character right on screen.
        InputRight,
        /// Extends the selection one character left.
        InputSelectLeft,
        /// Extends the selection one character right.
        InputSelectRight,
        /// One word left on screen.
        InputWordLeft,
        /// One word right on screen.
        InputWordRight,
        /// Extends the selection one word left.
        InputSelectWordLeft,
        /// Extends the selection one word right.
        InputSelectWordRight,
        /// One row up; on the first row, handed to the owner (`InputEvent::UpAtTop`).
        InputUp,
        /// One row down; on the last row, handed to the owner (`InputEvent::DownAtBottom`).
        InputDown,
        /// Extends the selection one row up.
        InputSelectUp,
        /// Extends the selection one row down.
        InputSelectDown,
        /// To the start of the line.
        InputHome,
        /// To the end of the line.
        InputEnd,
        /// Extends the selection to the start of the line.
        InputSelectHome,
        /// Extends the selection to the end of the line.
        InputSelectEnd,
        /// To the start of the text; already there, handed on.
        InputTextStart,
        /// To the end of the text; already there, handed on.
        InputTextEnd,
        /// Extends the selection to the start of the text.
        InputSelectTextStart,
        /// Extends the selection to the end of the text.
        InputSelectTextEnd,
        /// Selects the whole text.
        InputSelectAll,
        /// Copies the selection; with nothing selected, handed on.
        InputCopy,
        /// Cuts the selection.
        InputCut,
        /// Pastes the clipboard's text, or hands its pictures to the owner.
        InputPaste,
        /// Takes back the last step.
        InputUndo,
        /// Makes the step taken back again.
        InputRedo,
        /// Submits, or in a multi-line input without `submit_on_enter` starts a new line.
        InputEnter,
        /// A new line in a multi-line input; in one line, handed on.
        InputNewline,
        /// Opens the system's character palette (emoji and symbols), where the platform has
        /// one: macOS's. GPUI's Linux platforms have none yet, so there it does nothing.
        InputShowCharacterPalette,
    ]
);

/// What an [`Input`] tells its owner (subscribe with `cx.subscribe`).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum InputEvent {
    /// The text changed (typing, a paste, undo, `set_text`, a submit that cleared it).
    Changed,
    /// Enter was pressed with this text. Without `keep_on_submit` the input then empties
    /// itself, and a blank text is not submitted.
    Submit(String),
    /// ↑ on the first row: it moved nothing.
    UpAtTop,
    /// ↓ on the last row: it moved nothing.
    DownAtBottom,
    /// A paste of pictures (the clipboard held no text): the input inserted nothing.
    PastePictures(Vec<Image>),
}

/// A press-and-drag selects by characters, or (after a double or triple click) by whole
/// words or lines from the one first clicked.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Unit {
    Char,
    Word,
    Line,
}

/// How far the text is scrolled, shared with the scrollbar (which moves it between frames).
#[derive(Clone, Default)]
struct Scroll(Rc<RefCell<ScrollState>>);

#[derive(Default)]
struct ScrollState {
    /// The visible text area, as last laid out.
    viewport: Bounds<Pixels>,
    /// How far the text is scrolled up (`>= 0`), and how far it can be.
    scrolled: Pixels,
    extent: Pixels,
    /// One line only: how far its text is moved right (negative: left) to keep the caret in
    /// view.
    shifted: Pixels,
}

impl ScrollbarHandle for Scroll {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.0.borrow().viewport
    }
    fn offset(&self) -> Point<Pixels> {
        point(px(0.), -self.0.borrow().scrolled)
    }
    fn set_offset(&self, offset: Point<Pixels>) {
        let mut s = self.0.borrow_mut();
        s.scrolled = (-offset.y).clamp(px(0.), s.extent);
    }
    fn content_size(&self) -> Size<Pixels> {
        let s = self.0.borrow();
        size(s.viewport.size.width, s.viewport.size.height + s.extent)
    }
}

/// What the shaped lines were shaped for: the input's version, the wrap width, the font size.
type ShapeKey = (u64, Option<Pixels>, Pixels);

/// The text as last laid out: for that `version` of it (of `len` bytes), its lines and the
/// top-left corner of its first row on screen (scrolled).
struct Laid {
    version: u64,
    len: usize,
    lines: Lines,
    origin: Point<Pixels>,
}

/// A text input: build it with [`Input::new`] and the options after it, show its entity as a
/// child element, and follow it with `cx.subscribe` ([`InputEvent`]).
pub struct Input {
    focus: FocusHandle,
    /// What a screen reader calls it.
    label: SharedString,
    placeholder: SharedString,
    style: Style,
    multi_line: bool,
    min_rows: usize,
    max_rows: usize,
    submit_on_enter: bool,
    keep_on_submit: bool,
    bare: bool,

    text: String,
    sel: Range<usize>,
    /// The caret is at `sel.start`.
    reversed: bool,
    /// The IME's text being composed, and (from its start) where it began, the text it
    /// replaced and the selection before it: undo takes it as one step, at commit.
    marked: Option<Range<usize>>,
    compose: Option<(usize, String, Selection)>,
    history: History,
    /// Where ↑ ↓ aim until another move; `keep_goal` keeps it through the move being made.
    goal: Option<Goal>,
    keep_goal: bool,
    selecting: bool,
    drag: (Unit, Range<usize>),
    /// A click past a row broken inside a word put the caret here, after its last letter: drawn
    /// at that row's end, not the next row's start (as the editor's).
    row_end: Option<usize>,

    /// Bumped whenever what shows changes (the text, the composition, the style or the
    /// placeholder): it keys the shaped lines, the rope and the last layout.
    version: u64,
    /// What shows, shaped for (`version`, wrap width, font size): shaped once per change.
    shaped: Option<(ShapeKey, Rc<Vec<WrappedLine>>)>,
    /// The text as a rope for the line and word motions shared with the editor, for `version`.
    rope: Option<(u64, Rope)>,
    laid: Option<Laid>,
    scroll: Scroll,
    /// Scroll the caret into view on the next layout (it moved, or the text changed).
    reveal: bool,
    /// The text, or only the selection, changed outside the IME's own calls: it is told on
    /// the next paint.
    text_stale: bool,
    selection_stale: bool,
    caret: Caret,
    /// This frame's text runs for a screen reader: built in `render`, placed on screen in
    /// `prepaint`, pushed after it, and read by the selection action.
    a11y: Rc<RefCell<Option<a11y::TextRuns>>>,
}

impl EventEmitter<InputEvent> for Input {}

impl std::fmt::Debug for Input {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The text's length only: it may be a message not sent yet.
        f.debug_struct("Input")
            .field("label", &self.label)
            .field("multi_line", &self.multi_line)
            .field("text_len", &self.text.len())
            .field("selection", &self.sel)
            .field("composing", &self.marked.is_some())
            .finish_non_exhaustive()
    }
}

impl Input {
    /// An empty one-line input with no label or placeholder, in nevis's default style.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Input {
            focus: cx.focus_handle().tab_stop(true),
            label: SharedString::default(),
            placeholder: SharedString::default(),
            style: Style::default(),
            multi_line: false,
            min_rows: 1,
            max_rows: 8,
            submit_on_enter: false,
            keep_on_submit: true,
            bare: false,
            text: String::new(),
            sel: 0..0,
            reversed: false,
            marked: None,
            compose: None,
            history: History::new(),
            goal: None,
            keep_goal: false,
            selecting: false,
            drag: (Unit::Char, 0..0),
            row_end: None,
            version: 0,
            shaped: None,
            rope: None,
            laid: None,
            scroll: Scroll::default(),
            reveal: true,
            text_stale: false,
            selection_stale: false,
            caret: Caret::new(cx),
            a11y: Rc::default(),
        }
    }

    /// What a screen reader calls it ("Message", "Find").
    #[must_use]
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }

    /// Shown, quiet, while the input is empty.
    #[must_use]
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Its colours and fonts (nevis's dark look unless set).
    #[must_use]
    pub fn style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }

    /// Several lines (`true`): Shift+Enter adds one, and Enter too unless
    /// [`Input::submit_on_enter`]; it grows from one row to eight, then scrolls. One line
    /// (the default): line breaks pasted or typed become spaces.
    #[must_use]
    pub fn multi_line(mut self, multi_line: bool) -> Self {
        self.multi_line = multi_line;
        self
    }

    /// Several lines, growing with the text from `min_rows` to `max_rows` rows (both at
    /// least 1), then scrolling. Equal: a fixed height.
    #[must_use]
    pub fn auto_grow(mut self, min_rows: usize, max_rows: usize) -> Self {
        self.multi_line = true;
        self.min_rows = min_rows.max(1);
        self.max_rows = max_rows.max(self.min_rows);
        self
    }

    /// In a multi-line input, Enter submits and only Shift+Enter adds a line (a chat box).
    /// One line always submits on Enter.
    #[must_use]
    pub fn submit_on_enter(mut self, submit: bool) -> Self {
        self.submit_on_enter = submit;
        self
    }

    /// Keeps the text after a submit (`true`, the default: a field), or empties the input and
    /// never submits a blank text (`false`: a message being sent).
    #[must_use]
    pub fn keep_on_submit(mut self, keep: bool) -> Self {
        self.keep_on_submit = keep;
        self
    }

    /// Drawn without its own border, background and rounded corners (`true`): its owner
    /// draws a box around it and more.
    #[must_use]
    pub fn bare(mut self, bare: bool) -> Self {
        self.bare = bare;
        self
    }

    /// Draws in `style` from now on.
    pub fn set_style(&mut self, style: Style, cx: &mut Context<Self>) {
        if style != self.style {
            self.style = style;
            self.changed();
            cx.notify();
        }
    }

    /// Shows `placeholder` while empty from now on.
    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>, cx: &mut Context<Self>) {
        let placeholder = placeholder.into();
        if placeholder != self.placeholder {
            self.placeholder = placeholder;
            self.changed();
            cx.notify();
        }
    }

    /// Its text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The selected bytes (empty: the caret's position).
    pub fn selection(&self) -> Range<usize> {
        self.sel.clone()
    }

    /// Where the caret is, in bytes: at the selection's start or end.
    pub fn cursor(&self) -> usize {
        if self.reversed { self.sel.start } else { self.sel.end }
    }

    /// Whether it has the keyboard focus in `window`.
    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// Gives it the keyboard focus.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    /// Replaces the whole text (another draft, a recalled message), the caret at its end, with
    /// an undo history of its own. Emits `Changed` when the text differs.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = self.clean(text);
        self.marked = None;
        self.compose = None;
        self.history = History::new();
        if self.text != text {
            self.text = text;
            self.changed();
            self.text_stale = true;
            cx.emit(InputEvent::Changed);
        }
        let end = self.text.len();
        self.set_selection(end..end, false, cx);
    }

    /// Selects `range` (bytes, clamped to the text; nothing when off a character boundary),
    /// the caret at its end.
    pub fn select(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let end = range.end.min(self.text.len());
        let start = range.start.min(end);
        if self.text.is_char_boundary(start) && self.text.is_char_boundary(end) {
            self.set_selection(start..end, false, cx);
        }
    }

    /// Selects the whole text.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.set_selection(0..self.text.len(), false, cx);
    }

    /// Drops the selection, keeping the caret where it is.
    pub fn collapse_selection(&mut self, cx: &mut Context<Self>) {
        if !self.sel.is_empty() {
            let at = self.cursor();
            self.set_selection(at..at, false, cx);
        }
    }

    /// Replaces `range` with `text` (a completion taken, files dropped), the caret after it,
    /// as one undo step. A range not in the text, or off a character boundary, changes nothing.
    pub fn replace_range(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        if range.start <= range.end && self.text.get(range.clone()).is_some() {
            self.end_composition();
            self.edit(range, text, Intent::Atomic, cx);
        }
    }

    /// `text` typed or composed: in one line without its line breaks (a key's Enter the input
    /// handed on comes back as one), as gpui-kit's `normalize_input` (`state.rs:4434-4446`).
    fn typed(&self, text: &str) -> String {
        if self.multi_line { text.to_owned() } else { text.replace(['\n', '\r'], "") }
    }

    /// Submits as Enter does: emits [`InputEvent::Submit`] with the text and, without
    /// `keep_on_submit`, empties the input (a blank text then is not submitted).
    pub fn submit(&mut self, cx: &mut Context<Self>) {
        self.end_composition();
        self.history.seal();
        if self.keep_on_submit {
            return cx.emit(InputEvent::Submit(self.text.clone()));
        }
        if self.text.trim().is_empty() {
            return;
        }
        cx.emit(InputEvent::Submit(self.text.clone()));
        self.set_text("", cx);
        let mut s = self.scroll.0.borrow_mut();
        (s.scrolled, s.shifted) = (px(0.), px(0.));
    }

    /// What shows changed: shaped anew on the next layout.
    fn changed(&mut self) {
        self.version = self.version.wrapping_add(1);
        self.row_end = None;
    }

    /// `text` as this input holds it: Windows and old Mac line breaks as `\n`, and in one line
    /// every line break a space.
    fn clean(&self, text: &str) -> String {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if self.multi_line { text } else { text.replace('\n', " ") }
    }

    fn set_selection(&mut self, range: Range<usize>, reversed: bool, cx: &mut Context<Self>) {
        self.sel = range;
        self.reversed = reversed;
        self.moved();
        cx.notify();
    }

    /// A caret move: ends the undo step and, unless it is ↑ ↓, forgets the goal.
    fn moved(&mut self) {
        self.history.seal();
        self.row_end = None;
        if !std::mem::take(&mut self.keep_goal) {
            self.goal = None;
        }
        self.reveal = true;
        self.selection_stale = true;
    }

    /// The caret to `at`, the selection running from its other end when `select`.
    fn place(&mut self, at: usize, select: bool, cx: &mut Context<Self>) {
        if !select {
            self.sel = at..at;
            self.reversed = false;
        } else {
            if self.reversed {
                self.sel.start = at;
            } else {
                self.sel.end = at;
            }
            if self.sel.end < self.sel.start {
                self.reversed = !self.reversed;
                self.sel = self.sel.end..self.sel.start;
            }
        }
        self.moved();
        cx.notify();
    }

    fn selected(&self) -> Selection {
        Selection { range: self.sel.clone(), reversed: self.reversed }
    }

    /// `text` replaces `range` as an edit of `intent`, the caret after it.
    fn edit(&mut self, range: Range<usize>, text: &str, intent: Intent, cx: &mut Context<Self>) {
        let text = self.clean(text);
        let old = self.text[range.clone()].to_owned();
        if self.history.record(range.start, old, text.clone(), self.selected(), intent) {
            self.splice(range, &text, cx);
        }
    }

    /// `text` replaces `range`, the caret after it, with no undo step.
    fn splice(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        self.text.replace_range(range.clone(), text);
        self.changed();
        let at = range.start + text.len();
        self.sel = at..at;
        self.reversed = false;
        self.goal = None;
        self.reveal = true;
        self.text_stale = true;
        cx.emit(InputEvent::Changed);
        cx.notify();
    }

    /// The composition, if any, ends where it is: what it left is one undo step.
    fn end_composition(&mut self) {
        if let Some((start, old, before)) = self.compose.take() {
            let now = self.marked.take().map_or(String::new(), |m| self.text[m].to_owned());
            let _ = self.history.record(start, old, now, before, Intent::Atomic);
            // No longer underlined.
            self.changed();
        }
        self.marked = None;
    }

    /// Whether the caret's line reads right to left (← → then follow the screen).
    fn rtl(&self) -> bool {
        let (start, end) = line_bounds(&self.text, self.cursor());
        bidi::first_strong_rtl(&self.text[start..end])
    }

    /// The lines as last laid out, while they are this text's.
    fn laid_out(&self) -> Option<&Laid> {
        self.laid.as_ref().filter(|laid| laid.version == self.version)
    }

    /// The text as a rope, built once per change.
    fn rope(&mut self) -> &Rope {
        let version = self.version;
        if self.rope.as_ref().is_some_and(|(built, _)| *built != version) {
            self.rope = None;
        }
        let text = &self.text;
        &self.rope.get_or_insert_with(|| (version, Rope::from_str(text))).1
    }

    /// The byte under `p` on screen; `None` until the text is laid out as it is now.
    fn index_at(&self, p: Point<Pixels>) -> Option<usize> {
        self.hit_at(p).map(|(at, ..)| at)
    }

    /// The byte under `p` on screen, the glyph there if `p` is on one, and whether `p` is past
    /// a row broken inside a word: the byte is then the one after its last letter
    /// ([`crate::lines::Hit::row_end`]).
    fn hit_at(&self, p: Point<Pixels>) -> Option<(usize, Option<usize>, bool)> {
        let laid = self.laid_out()?;
        let hit = laid.lines.index_and_side_at(p - laid.origin);
        Some((hit.row_end.unwrap_or(hit.index).min(self.text.len()), hit.glyph, hit.row_end.is_some()))
    }

    fn step(&mut self, left: bool, select: bool, cx: &mut Context<Self>) {
        let forward = left == self.rtl();
        if !select && !self.sel.is_empty() {
            let edge = if forward { self.sel.end } else { self.sel.start };
            return self.place(edge, false, cx);
        }
        let at = self.cursor();
        let to = if forward { next_boundary(&self.text, at) } else { prev_boundary(&self.text, at) };
        self.place(to, select, cx);
    }

    /// Ctrl+← →: by words, following the screen as ← → do.
    fn word_step(&mut self, left: bool, select: bool, cx: &mut Context<Self>) {
        let to = word_from(&self.text, self.cursor(), left == self.rtl());
        self.place(to, select, cx);
    }

    fn home_end(&mut self, end: bool, select: bool, cx: &mut Context<Self>) {
        let (start, stop) = line_bounds(&self.text, self.cursor());
        self.place(if end { stop } else { start }, select, cx);
    }

    /// Ctrl+Home / Ctrl+End; already there, handed on (a chat goes to its top or end).
    fn text_edge(&mut self, end: bool, select: bool, cx: &mut Context<Self>) {
        let at = if end { self.text.len() } else { 0 };
        if !select && self.sel == (at..at) {
            return cx.propagate();
        }
        self.place(at, select, cx);
    }

    /// Whether the caret is on the first (`top`) or last row as drawn, by hard lines until the
    /// text is laid out.
    fn on_edge(&self, top: bool) -> bool {
        let at = self.cursor();
        match self.laid_out() {
            Some(laid) => {
                let row = (laid.lines.caret(at).y / laid.lines.line_height).round() as usize;
                if top { row == 0 } else { row + 1 >= laid.lines.row_count() }
            }
            None if top => !self.text[..at].contains('\n'),
            None => !self.text[at..].contains('\n'),
        }
    }

    /// The offset one row up (`-1`) or down (`1`) at the goal (gpui-kit `move_vertical`): a
    /// selection is left from its top or bottom edge; not laid out, by the goal's column.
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
        let goal = match self.goal {
            Some(goal) => goal,
            None => Goal { x: None, column: motion::column(self.rope(), from) },
        };
        let len = self.text.len();
        let (to, x) = match self.laid_out() {
            Some(laid) => {
                let x = goal.x.unwrap_or_else(|| laid.lines.caret(from).x);
                (laid.lines.vertical_x(from, dir, x, len), Some(x))
            }
            None => {
                let rope = self.rope();
                let line = rope.byte_to_line(from) as i64 + i64::from(dir);
                let to = if line < 0 {
                    0
                } else if line as usize >= rope.len_lines() {
                    len
                } else {
                    motion::at_column(rope, line as usize, goal.column)
                };
                (to, goal.x)
            }
        };
        self.goal = Some(Goal { x, ..goal });
        to
    }

    fn up_down(&mut self, down: bool, cx: &mut Context<Self>) {
        if self.on_edge(!down) {
            cx.emit(if down { InputEvent::DownAtBottom } else { InputEvent::UpAtTop });
            return cx.propagate();
        }
        let to = self.vertical(if down { 1 } else { -1 }, false);
        self.place(to, false, cx);
    }

    fn select_vertical(&mut self, down: bool, cx: &mut Context<Self>) {
        let to = self.vertical(if down { 1 } else { -1 }, true);
        self.place(to, true, cx);
    }

    /// Text typed or committed by the IME at the selection: one character may join the typing
    /// before it.
    fn type_text(&mut self, text: &str, range: Range<usize>, cx: &mut Context<Self>) {
        let intent = if range.is_empty() && text.chars().count() == 1 { Intent::Typing } else { Intent::Atomic };
        self.edit(range, text, intent, cx);
    }

    fn delete(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sel.is_empty() {
            return self.edit(self.sel.clone(), "", Intent::Atomic, cx);
        }
        let at = self.cursor();
        let range = if forward { at..next_boundary(&self.text, at) } else { prev_boundary(&self.text, at)..at };
        if range.is_empty() {
            return window.play_system_bell();
        }
        self.edit(range, "", if forward { Intent::DeleteForward } else { Intent::Backspace }, cx);
    }

    /// Ctrl+Backspace / Ctrl+Delete: to the word's start before the caret, or its end after it;
    /// at a line's edge or in its blanks, only the line break or those blanks (as the editor).
    fn delete_word(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let range = if self.sel.is_empty() {
            let at = self.cursor();
            let rope = self.rope();
            let edge = if forward { aids::word_forward(rope, at) } else { aids::word_back(rope, at) };
            edge.unwrap_or_else(|| {
                let to = word_from(&self.text, at, forward);
                at.min(to)..at.max(to)
            })
        } else {
            self.sel.clone()
        };
        if range.is_empty() {
            return window.play_system_bell();
        }
        self.edit(range, "", Intent::Atomic, cx);
    }

    fn undo(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked.is_some() {
            return;
        }
        let step = if redo { self.history.redo() } else { self.history.undo() };
        let Some(e) = step else {
            return window.play_system_bell();
        };
        let (from, to, sel) = if redo { (&e.old, &e.new, &e.after) } else { (&e.new, &e.old, &e.before) };
        self.splice(e.start..e.start + from.len(), to, cx);
        let len = self.text.len();
        self.sel = sel.range.start.min(len)..sel.range.end.min(len);
        self.reversed = sel.reversed;
        self.selection_stale = true;
    }

    fn enter(&mut self, _: &InputEnter, _: &mut Window, cx: &mut Context<Self>) {
        if self.multi_line && !self.submit_on_enter {
            let sel = self.sel.clone();
            return self.type_text("\n", sel, cx);
        }
        self.submit(cx);
        // One line: as gpui-kit, whoever holds the input may act on Enter too (a find bar's
        // next match); the line break the key would type is dropped (`typed`). Several lines
        // (a chat box): taken here, so that line break is not typed into the emptied box.
        if !self.multi_line {
            cx.propagate();
        }
    }

    fn newline(&mut self, _: &InputNewline, _: &mut Window, cx: &mut Context<Self>) {
        if !self.multi_line {
            return cx.propagate();
        }
        let sel = self.sel.clone();
        self.type_text("\n", sel, cx);
    }

    fn copy(&mut self, _: &InputCopy, _: &mut Window, cx: &mut Context<Self>) {
        if self.sel.is_empty() {
            // Nothing selected here: whoever holds the input may copy its own selection.
            return cx.propagate();
        }
        cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.sel.clone()].to_owned()));
    }

    fn cut(&mut self, _: &InputCut, _: &mut Window, cx: &mut Context<Self>) {
        if !self.sel.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.sel.clone()].to_owned()));
            self.edit(self.sel.clone(), "", Intent::Atomic, cx);
        }
    }

    fn paste(&mut self, _: &InputPaste, _: &mut Window, cx: &mut Context<Self>) {
        let item = cx.read_from_clipboard();
        if !self.paste_item(item.as_ref(), cx) {
            cx.propagate();
        }
    }

    /// Pastes `item`'s text at the selection, or hands its pictures to the owner; says whether
    /// it did either.
    fn paste_item(&mut self, item: Option<&ClipboardItem>, cx: &mut Context<Self>) -> bool {
        let Some(item) = item else { return false };
        if let Some(text) = item.text() {
            self.end_composition();
            self.edit(self.sel.clone(), &text, Intent::Atomic, cx);
            return true;
        }
        let pictures: Vec<Image> = item
            .entries()
            .iter()
            .filter_map(|entry| match entry {
                ClipboardEntry::Image(image) => Some(image.clone()),
                _ => None,
            })
            .collect();
        if pictures.is_empty() {
            return false;
        }
        cx.emit(InputEvent::PastePictures(pictures));
        true
    }

    /// What a double (`Word`) or triple (`Line`) click at `at`, on the glyph at `glyph`,
    /// selects.
    fn unit_at(&self, unit: Unit, at: usize, glyph: Option<usize>) -> Range<usize> {
        let (start, end) = line_bounds(&self.text, at);
        match unit {
            Unit::Char => at..at,
            Unit::Word => {
                let glyph = glyph.filter(|g| (start..end).contains(g)).map(|g| g - start);
                let r = words::around_hit(&self.text[start..end], at - start, glyph);
                start + r.start..start + r.end
            }
            Unit::Line => start..end,
        }
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        // Laid out for another text (edited since the last frame): wait for the next one.
        let Some((at, glyph, past_row_end)) = self.hit_at(e.position) else { return };
        self.end_composition();
        self.selecting = true;
        let unit = match e.click_count {
            0 | 1 => Unit::Char,
            2 => Unit::Word,
            _ => Unit::Line,
        };
        if unit == Unit::Char {
            self.drag = (unit, at..at);
            self.place(at, e.modifiers.shift, cx);
            self.row_end = (past_row_end && self.sel == (at..at)).then_some(at);
            return;
        }
        let range = self.unit_at(unit, at, glyph);
        self.drag = (unit, range.clone());
        self.set_selection(range, false, cx);
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        let Some((at, glyph, _)) = self.hit_at(e.position) else { return };
        let (unit, anchor) = self.drag.clone();
        if unit == Unit::Char {
            return self.place(at, true, cx);
        }
        // Word by word (or line by line) from the one first clicked, either way.
        let under = self.unit_at(unit, at, glyph);
        if under.start < anchor.start {
            self.set_selection(under.start..anchor.end, true, cx);
        } else {
            self.set_selection(anchor.start..under.end.max(anchor.end), false, cx);
        }
    }

    fn mouse_up(&mut self, cx: &mut Context<Self>) {
        // The selection made becomes the primary selection (a middle click pastes it), as GTK.
        if std::mem::take(&mut self.selecting) && !self.sel.is_empty() {
            cx.write_to_primary(ClipboardItem::new_string(self.text[self.sel.clone()].to_owned()));
        }
    }

    /// A middle click: the primary selection pasted where it is clicked.
    fn middle_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_primary().and_then(|item| item.text()) else { return };
        cx.stop_propagation();
        window.focus(&self.focus, cx);
        let Some(at) = self.index_at(e.position) else { return };
        self.end_composition();
        self.place(at, false, cx);
        self.edit(at..at, &text, Intent::Atomic, cx);
    }

    fn wheel(&mut self, e: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let dy = e.delta.pixel_delta(window.line_height()).y;
        let mut s = self.scroll.0.borrow_mut();
        let scrolled = (s.scrolled - dy).clamp(px(0.), s.extent);
        if scrolled != s.scrolled {
            s.scrolled = scrolled;
            self.reveal = false;
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        self.text[..offset.min(self.text.len())].encode_utf16().count()
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf16 = 0;
        for (i, c) in self.text.char_indices() {
            if utf16 >= offset {
                return i;
            }
            utf16 += c.len_utf16();
        }
        self.text.len()
    }

    fn range_from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        let start = self.offset_from_utf16(r.start);
        start..self.offset_from_utf16(r.end).max(start)
    }

    fn range_to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(r.start)..self.offset_to_utf16(r.end)
    }
}

/// The grapheme boundary before `at` (a line break is one).
fn prev_boundary(text: &str, at: usize) -> usize {
    text.grapheme_indices(true).rev().find_map(|(i, _)| (i < at).then_some(i)).unwrap_or(0)
}

/// The grapheme boundary after `at`.
fn next_boundary(text: &str, at: usize) -> usize {
    text.grapheme_indices(true).find_map(|(i, _)| (i > at).then_some(i)).unwrap_or(text.len())
}

/// The start and end of the hard line holding `at`.
fn line_bounds(text: &str, at: usize) -> (usize, usize) {
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    (start, end)
}

/// The end of the next word (`forward`) or the start of the one before, from `at`, across line
/// breaks (as the editor's `word_from`).
fn word_from(text: &str, at: usize, forward: bool) -> usize {
    let (start, end) = line_bounds(text, at);
    if forward {
        if at >= end {
            if end == text.len() {
                return at;
            }
            let (next, next_end) = line_bounds(text, end + 1);
            return next + words::next_end(&text[next..next_end], 0);
        }
        start + words::next_end(&text[start..end], at - start)
    } else {
        if at <= start {
            if start == 0 {
                return 0;
            }
            let (before, _) = line_bounds(text, start - 1);
            return before + words::prev_start(&text[before..start - 1], start - 1 - before);
        }
        start + words::prev_start(&text[start..end], at - start)
    }
}

/// The runs for `text` in `color`: Persian pieces in Vazirmatn, the rest in `body`, the IME's
/// `marked` bytes underlined.
fn runs(text: &str, marked: Option<&Range<usize>>, body: &SharedString, color: Hsla) -> Vec<TextRun> {
    let mut out = Vec::new();
    let mut at = 0;
    for (len, persian) in fonts::by_script(text) {
        let family = if persian { fonts::PERSIAN.into() } else { body.clone() };
        let run = TextRun {
            len: 0,
            font: fonts::font(family, FontWeight::NORMAL),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let mut cuts = vec![at, at + len];
        if let Some(m) = marked {
            cuts.extend([m.start, m.end].into_iter().filter(|&c| c > at && c < at + len));
        }
        cuts.sort_unstable();
        for w in cuts.windows(2) {
            let inside = marked.is_some_and(|m| m.start <= w[0] && w[1] <= m.end);
            let underline = inside.then_some(UnderlineStyle { color: Some(color), thickness: px(1.), wavy: false });
            out.push(TextRun { len: w[1] - w[0], underline, ..run.clone() });
        }
        at += len;
    }
    out.retain(|r| r.len > 0);
    out
}

/// `text` shaped as hard lines, wrapped at `wrap` when given.
fn shape(text: SharedString, runs: &[TextRun], font_size: Pixels, wrap: Option<Pixels>, window: &Window) -> Vec<WrappedLine> {
    window
        .text_system()
        .shape_text(text, font_size, runs, wrap, None)
        .map(|lines| lines.into_vec())
        .unwrap_or_default()
}

impl Input {
    /// Its node's text for a screen reader: this frame's runs, the text as its value, and the
    /// focus, value and selection actions (only while one listens).
    fn with_a11y_text(&self, d: Stateful<Div>, cx: &Context<Self>) -> Stateful<Div> {
        let (entity, focus, version) = (cx.entity(), self.focus.clone(), self.version);
        let (pushed, runs) = (self.a11y.clone(), self.a11y.clone());
        d.a11y_synthetic_children(move |b| {
            if let Some(runs) = pushed.borrow().as_ref() {
                runs.push(b);
            }
        })
        .when(self.text.len() <= a11y::FULL_TEXT_LIMIT, |d| d.aria_value(SharedString::from(self.text.clone())))
        .on_a11y_action(gpui::AccessibleAction::Focus, move |_, window, cx| window.focus(&focus, cx))
        .on_a11y_action(gpui::AccessibleAction::SetValue, {
            let entity = entity.clone();
            move |data, _, cx| {
                let Some(gpui::accesskit::ActionData::Value(text)) = data else { return };
                entity.update(cx, |input, cx| {
                    // Asked of the text as it was told; an edit since would be undone by it.
                    if input.version == version {
                        let text = input.clean(text);
                        input.replace_range(0..input.text.len(), &text, cx);
                    }
                });
            }
        })
        .on_a11y_action(gpui::AccessibleAction::SetTextSelection, move |data, _, cx| {
            let Some(gpui::accesskit::ActionData::SetTextSelection(selection)) = data else { return };
            let ends = runs.borrow().as_ref().map(|r| (r.byte_offset(selection.anchor), r.byte_offset(selection.focus)));
            let Some((Some(anchor), Some(focus))) = ends else { return };
            entity.update(cx, |input, cx| {
                if input.version == version && anchor.max(focus) <= input.text.len() {
                    input.reveal = true;
                    input.set_selection(anchor.min(focus)..anchor.max(focus), focus < anchor, cx);
                }
            });
        })
    }
}

impl Focusable for Input {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Input {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.clone();
        self.caret.sync(&focus, (&self.text, &self.sel, self.reversed), self.style.caret_blink(), window, cx);
        let (anchor, caret) = if self.reversed { (self.sel.end, self.sel.start) } else { (self.sel.start, self.sel.end) };
        // Its text as runs under its node, so a screen reader reads it by character, word and
        // line (only while one is listening).
        let listening = window.is_a11y_active();
        *self.a11y.borrow_mut() = listening.then(|| a11y::TextRuns::new(&self.text, Some((anchor, caret))));
        let c = &self.style.colors;
        let role = if self.multi_line { gpui::Role::MultilineTextInput } else { gpui::Role::TextInput };
        let text = InputElement { input: cx.entity() };
        div()
            // By entity, not label: several unlabelled inputs may sit side by side.
            .id(("input", cx.entity_id().as_u64()))
            .role(role)
            .aria_label(self.label.clone())
            .aria_placeholder(self.placeholder.clone())
            .when(listening, |d| self.with_a11y_text(d, cx))
            .key_context("Input")
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            // One line sits in a row (the find bar's); several take their owner's width.
            .when(!self.multi_line, |d| d.flex_1().min_w(px(120.)))
            .when(self.multi_line, |d| d.w_full())
            .px_2()
            .py_1()
            .when(!self.bare, |d| {
                d.rounded_md()
                    .border_1()
                    .border_color(hsla(c.border))
                    .bg(hsla(c.background))
                    .focus(|s| s.border_color(hsla(c.accent)))
            })
            .on_action(cx.listener(|i, _: &InputBackspace, w, cx| i.delete(false, w, cx)))
            .on_action(cx.listener(|i, _: &InputDelete, w, cx| i.delete(true, w, cx)))
            .on_action(cx.listener(|i, _: &InputDeleteWordBack, w, cx| i.delete_word(false, w, cx)))
            .on_action(cx.listener(|i, _: &InputDeleteWordForward, w, cx| i.delete_word(true, w, cx)))
            .on_action(cx.listener(|i, _: &InputLeft, _, cx| i.step(true, false, cx)))
            .on_action(cx.listener(|i, _: &InputRight, _, cx| i.step(false, false, cx)))
            .on_action(cx.listener(|i, _: &InputSelectLeft, _, cx| i.step(true, true, cx)))
            .on_action(cx.listener(|i, _: &InputSelectRight, _, cx| i.step(false, true, cx)))
            .on_action(cx.listener(|i, _: &InputWordLeft, _, cx| i.word_step(true, false, cx)))
            .on_action(cx.listener(|i, _: &InputWordRight, _, cx| i.word_step(false, false, cx)))
            .on_action(cx.listener(|i, _: &InputSelectWordLeft, _, cx| i.word_step(true, true, cx)))
            .on_action(cx.listener(|i, _: &InputSelectWordRight, _, cx| i.word_step(false, true, cx)))
            .on_action(cx.listener(|i, _: &InputUp, _, cx| i.up_down(false, cx)))
            .on_action(cx.listener(|i, _: &InputDown, _, cx| i.up_down(true, cx)))
            .on_action(cx.listener(|i, _: &InputSelectUp, _, cx| i.select_vertical(false, cx)))
            .on_action(cx.listener(|i, _: &InputSelectDown, _, cx| i.select_vertical(true, cx)))
            .on_action(cx.listener(|i, _: &InputHome, _, cx| i.home_end(false, false, cx)))
            .on_action(cx.listener(|i, _: &InputEnd, _, cx| i.home_end(true, false, cx)))
            .on_action(cx.listener(|i, _: &InputSelectHome, _, cx| i.home_end(false, true, cx)))
            .on_action(cx.listener(|i, _: &InputSelectEnd, _, cx| i.home_end(true, true, cx)))
            .on_action(cx.listener(|i, _: &InputTextStart, _, cx| i.text_edge(false, false, cx)))
            .on_action(cx.listener(|i, _: &InputTextEnd, _, cx| i.text_edge(true, false, cx)))
            .on_action(cx.listener(|i, _: &InputSelectTextStart, _, cx| i.text_edge(false, true, cx)))
            .on_action(cx.listener(|i, _: &InputSelectTextEnd, _, cx| i.text_edge(true, true, cx)))
            .on_action(cx.listener(|i, _: &InputSelectAll, _, cx| i.select_all(cx)))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(|i, _: &InputUndo, w, cx| i.undo(false, w, cx)))
            .on_action(cx.listener(|i, _: &InputRedo, w, cx| i.undo(true, w, cx)))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::newline))
            .on_action(|_: &InputShowCharacterPalette, window, _| window.show_character_palette())
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::middle_down))
            .on_mouse_up(MouseButton::Left, cx.listener(|i, _, _, cx| i.mouse_up(cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|i, _, _, cx| i.mouse_up(cx)))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_scroll(cx.listener(Self::wheel))
            .child(
                div()
                    .relative()
                    .w_full()
                    .child(text)
                    // The bar keeps a strip of its own: no text (a Persian line's end) under it.
                    .when(self.multi_line, |d| {
                        d.pr(scrollbar::WIDTH)
                            .child(scrollbar::vertical("input-scrollbar", &self.scroll).color(hsla(c.text)))
                    }),
            )
    }
}

/// What a frame paints: each hard line shaped with its top and alignment, the selection, the
/// caret.
struct Painted {
    /// Each line's left edge (one line moves sideways).
    left: Pixels,
    /// The lines as shaped (kept for the next frames), and each one's top and alignment.
    lines: Rc<Vec<WrappedLine>>,
    tops: Vec<(Pixels, TextAlign)>,
    line_height: Pixels,
    selection: Vec<PaintQuad>,
    cursor: Option<PaintQuad>,
}

struct InputElement {
    input: Entity<Input>,
}

fn text_size(window: &Window) -> Pixels {
    window.text_style().font_size.to_pixels(window.rem_size())
}

impl Input {
    /// What shows (the text, or the placeholder while empty), shaped as hard lines wrapped at
    /// `wrap`: once per change, not per frame.
    fn shaped(&mut self, wrap: Option<Pixels>, font_size: Pixels, window: &Window) -> Rc<Vec<WrappedLine>> {
        let key = (self.version, wrap, font_size);
        if self.shaped.as_ref().is_none_or(|(shaped, _)| *shaped != key) {
            let c = &self.style.colors;
            let (shown, runs) = if self.text.is_empty() {
                (self.placeholder.clone(), runs(&self.placeholder, None, &self.style.body, hsla(c.dim)))
            } else {
                let runs = runs(&self.text, self.marked.as_ref(), &self.style.body, hsla(c.text));
                (SharedString::from(self.text.clone()), runs)
            };
            self.shaped = Some((key, Rc::new(shape(shown, &runs, font_size, wrap, window))));
        }
        self.shaped.as_ref().map(|(_, lines)| lines.clone()).unwrap_or_default()
    }
}

/// How far one line's text moves right (negative: left) from `shifted` so that the caret drawn
/// from `caret` (its left edge, from the text's left edge) stays inside `width`, the least it
/// can; the text's rows reach from `left` to `right`. Moved no further than the text (and the
/// caret) need, so text that fits stays where its alignment puts it.
fn sideways(shifted: Pixels, caret: Pixels, left: Pixels, right: Pixels, width: Pixels) -> Pixels {
    let caret_width = px(2.);
    let mut shifted = shifted;
    if caret + shifted < px(0.) {
        shifted = -caret;
    } else if caret + caret_width + shifted > width {
        shifted = width - caret_width - caret;
    }
    let least = (width - right.max(caret + caret_width)).min(px(0.));
    let most = (-left.min(caret)).max(px(0.));
    shifted.clamp(least, most)
}

impl Element for InputElement {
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
        let mut style = gpui::Style::default();
        style.size.width = relative(1.).into();
        let line_height = window.line_height();
        let input = self.input.read(cx);
        if !input.multi_line {
            style.size.height = line_height.into();
            return (window.request_layout(style, [], cx), ());
        }
        // As tall as the text's rows at the width it gets, from `min_rows` to `max_rows`.
        let (min, max) = (input.min_rows, input.max_rows);
        let font_size = text_size(window);
        let input = self.input.clone();
        let layout = window.request_measured_layout(style, move |known, available, window, cx| {
            let width = known.width.unwrap_or(match available.width {
                gpui::AvailableSpace::Definite(w) => w,
                _ => px(10_000.),
            });
            // Shaped here once; prepaint at this width takes the same lines.
            let rows: usize = input.update(cx, |input, _| {
                input.shaped(Some(width), font_size, window).iter().map(|l| l.wrap_boundaries().len() + 1).sum()
            });
            size(width, line_height * rows.clamp(min, max) as f32)
        });
        (layout, ())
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
        let line_height = window.line_height();
        let font_size = text_size(window);
        self.input.update(cx, |input, _| {
            let c = input.style.colors.clone();
            let wrap = input.multi_line.then_some(bounds.size.width);
            let shaped = input.shaped(wrap, font_size, window);
            let shown = if input.text.is_empty() { input.placeholder.as_ref() } else { input.text.as_str() };
            let width = bounds.size.width;
            let lines = Lines::new(shown, shaped.iter().map(|l| &***l), width, line_height);

            // Keep the caret's row in view after it moved; leave a wheel or a scrollbar alone.
            let caret = if input.text.is_empty() {
                point(px(0.), px(0.))
            } else if input.row_end == Some(input.cursor()) && input.sel.is_empty() {
                lines.caret_at_row_end(input.cursor())
            } else {
                lines.caret(input.cursor())
            };
            // The caret's left edge: before its x in a right-to-left line.
            let caret_left = if input.rtl() { caret.x - px(2.) } else { caret.x };
            let extent = (line_height * lines.row_count() as f32 - bounds.size.height).max(px(0.));
            let mut s = input.scroll.0.borrow_mut();
            let mut scrolled = s.scrolled.min(extent);
            if std::mem::take(&mut input.reveal) {
                if caret.y < scrolled {
                    scrolled = caret.y;
                } else if caret.y + line_height > scrolled + bounds.size.height {
                    scrolled = caret.y + line_height - bounds.size.height;
                }
            }
            // One line scrolls sideways instead, always to the caret (no wheel moves it).
            let shifted = if input.multi_line || input.text.is_empty() {
                px(0.)
            } else {
                let rows = lines.paras.iter().flat_map(|p| p.rows.iter().map(move |r| (bidi::align_offset(p.align, width, r.width), r.width)));
                let (left, right) = rows.fold((px(0.), px(0.)), |(l, r), (x, w)| (l.min(x), r.max(x + w)));
                sideways(s.shifted, caret_left, left, right, width)
            };
            *s = ScrollState { viewport: bounds, scrolled, extent, shifted };
            drop(s);
            let origin = point(bounds.left() + shifted, bounds.top() - scrolled);

            let mut cursor = None;
            let mut selection = Vec::new();
            if input.text.is_empty() {
                // The caret at the placeholder's start edge.
                let right = lines.paras.first().is_some_and(|p| p.align == TextAlign::Right);
                let x = if right { bounds.right() - px(2.) } else { origin.x };
                cursor = Some(fill(Bounds::new(point(x, origin.y), size(px(2.), line_height)), hsla(c.accent)));
            } else if input.sel.is_empty() {
                cursor = Some(fill(Bounds::new(origin + point(caret_left, caret.y), size(px(2.), line_height)), hsla(c.accent)));
            } else {
                for b in lines.spans(input.sel.start, input.sel.end) {
                    selection.push(fill(Bounds::new(origin + b.origin, b.size), hsla(c.selection)));
                }
            }
            let mut top = origin.y;
            let tops = shaped
                .iter()
                .zip(&lines.paras)
                .map(|(line, para)| {
                    let at = top;
                    top += line.size(line_height).height;
                    (at, para.align)
                })
                .collect();
            // Clicks and the IME work on the text, not the placeholder.
            let lines = if input.text.is_empty() {
                Lines::new("", shape(SharedString::default(), &[], font_size, None, window).iter().map(|l| &***l), width, line_height)
            } else {
                lines
            };
            input.laid = Some(Laid { version: input.version, len: input.text.len(), lines, origin });
            // The runs `render` built, placed where the text was just laid out.
            if let (Some(runs), Some(laid)) = (input.a11y.borrow_mut().as_mut(), input.laid.as_ref()) {
                let bounds = laid.lines.character_bounds();
                *runs = runs.with_bounds(window.scale_factor(), |range| {
                    let b = bounds(range);
                    Some(Bounds::new(laid.origin + b.origin, b.size))
                });
            }
            Painted { left: origin.x, lines: shaped, tops, line_height, selection, cursor }
        })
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
        let focus = self.input.read(cx).focus.clone();
        let (text_stale, selection_stale) = self.input.update(cx, |input, _| {
            (std::mem::take(&mut input.text_stale), std::mem::take(&mut input.selection_stale))
        });
        if text_stale {
            window.notify_text_input_changed(&focus);
        } else if selection_stale {
            window.notify_text_selection_changed(&focus);
        }
        if (text_stale || selection_stale) && focus.is_focused(window) {
            window.invalidate_character_coordinates();
        }
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.input.clone()), cx);
        let line_height = painted.line_height;
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for quad in painted.selection.drain(..) {
                window.paint_quad(quad);
            }
            for (line, (top, align)) in painted.lines.iter().zip(&painted.tops) {
                let at = point(painted.left, *top);
                let align_to = Bounds::new(at, size(bounds.size.width, line.size(line_height).height));
                if let Err(err) = line.paint(at, line_height, *align, Some(align_to), window, cx) {
                    eprintln!("libnevis: input: paint: {err}");
                }
            }
            if focus.is_focused(window)
                && self.input.read(cx).caret.visible(cx)
                && let Some(cursor) = painted.cursor.take()
            {
                window.paint_quad(cursor);
            }
        });
    }
}

impl EntityInputHandler for Input {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.text[range].to_owned())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range_to_utf16(&self.sel), reversed: self.reversed })
    }

    fn set_selected_text_range(&mut self, range_utf16: Range<usize>, _: &mut Window, cx: &mut Context<Self>) {
        let range = self.range_from_utf16(&range_utf16);
        self.set_selection(range, false, cx);
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.offset_to_utf16(self.text.len()))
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
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16.map(|r| self.range_from_utf16(&r)).or(self.marked.clone()).unwrap_or(self.sel.clone());
        if self.compose.is_some() && self.marked.as_ref() == Some(&range) {
            // The composition committed: one undo step from before it started.
            if let Some((start, old, before)) = self.compose.take() {
                self.marked = None;
                let text = self.typed(text);
                self.splice(range, &text, cx);
                let _ = self.history.record(start, old, text, before, Intent::Atomic);
            }
            return;
        }
        self.end_composition();
        let text = self.typed(text);
        if text.is_empty() && range.is_empty() {
            // Enter or Shift+Enter in one line, handed on by the input and its owner.
            return;
        }
        self.type_text(&text, range, cx);
        // The IME told us: no need to tell it back.
        self.text_stale = false;
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        new_selected_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16.map(|r| self.range_from_utf16(&r)).or(self.marked.clone()).unwrap_or(self.sel.clone());
        if self.compose.is_some() && self.marked.as_ref() != Some(&range) {
            self.end_composition();
        }
        if self.compose.is_none() {
            self.compose = Some((range.start, self.text[range.clone()].to_owned(), self.selected()));
        }
        // The text being composed is no undo step until it is committed.
        let text = self.typed(text);
        self.splice(range.clone(), &text, cx);
        self.text_stale = false;
        self.marked = (!text.is_empty()).then(|| range.start..range.start + text.len());
        if let Some(selected) = new_selected_utf16 {
            let base = self.offset_to_utf16(range.start);
            let len = text.encode_utf16().count();
            self.sel = self.range_from_utf16(&(base + selected.start.min(len)..base + selected.end.min(len)));
        }
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _: Bounds<Pixels>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16);
        // Mid-composition the text is newer than its last layout: that layout, near enough for
        // where the IME puts its window.
        let laid = self.laid.as_ref()?;
        let len = laid.len;
        let (a, b) = (laid.lines.caret(range.start.min(len)), laid.lines.caret(range.end.min(len)));
        // The range's first row: from its start to its end when on the same row.
        let right = if a.y == b.y { a.x.max(b.x) } else { a.x };
        Some(Bounds::from_corners(
            laid.origin + point(a.x.min(right), a.y),
            laid.origin + point(right.max(a.x + px(1.)), a.y + window.line_height()),
        ))
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        self.index_at(p).map(|at| self.offset_to_utf16(at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_bounds_per_hard_line() {
        let t = "one\nسلام\n\nend";
        assert_eq!(line_bounds(t, 1), (0, 3));
        assert_eq!(line_bounds(t, 3), (0, 3));
        assert_eq!(line_bounds(t, 4), (4, 12));
        assert_eq!(line_bounds(t, 13), (13, 13));
        assert_eq!(line_bounds(t, t.len()), (14, 17));
    }

    #[test]
    fn graphemes_and_line_breaks_are_one_step() {
        let t = "abc\nسَلام";
        assert_eq!(prev_boundary(t, 4), 3, "the line break before a line's start");
        assert_eq!(next_boundary(t, 4), 4 + "سَ".len(), "a letter with its diacritic");
        assert_eq!(prev_boundary(t, 0), 0);
        assert_eq!(next_boundary(t, t.len()), t.len());
    }

    #[test]
    fn words_cross_line_breaks() {
        let t = "foo bar\nمی‌خواهم بروم";
        assert_eq!(word_from(t, 0, true), 3);
        assert_eq!(word_from(t, 7, true), 8 + "می‌خواهم".len(), "from a line's end: the next line's first word");
        assert_eq!(word_from(t, 8, false), 4, "from a line's start: the last word above");
        assert_eq!(word_from(t, t.len(), false), t.find('ب').unwrap());
        assert_eq!(word_from(t, t.len(), true), t.len());
        assert_eq!(word_from(t, 0, false), 0);
    }

    #[test]
    fn one_line_moves_sideways_only_as_far_as_the_caret_needs() {
        let w = px(100.);
        // Fits: stays put.
        assert_eq!(sideways(px(0.), px(40.), px(0.), px(60.), w), px(0.));
        // English 300 wide, the caret at its end: the end shows at the right edge.
        assert_eq!(sideways(px(0.), px(300.), px(0.), px(300.), w), px(-202.));
        // The caret back at the start: all the way back.
        assert_eq!(sideways(px(-202.), px(0.), px(0.), px(300.), w), px(0.));
        // Mid-line, in view: kept as it was.
        assert_eq!(sideways(px(-150.), px(200.), px(0.), px(300.), w), px(-150.));
        // Persian 300 wide, right-aligned (from -200 to 100), the caret at its end on the left.
        assert_eq!(sideways(px(0.), px(-202.), px(-200.), px(100.), w), px(202.));
        // Its start, on the right: back.
        assert_eq!(sideways(px(202.), px(98.), px(-200.), px(100.), w), px(0.));
        // The text shrank: never moved past its ends.
        assert_eq!(sideways(px(-202.), px(20.), px(0.), px(20.), w), px(0.));
    }

    #[test]
    fn the_composed_text_is_underlined_across_scripts() {
        let body = SharedString::from("Inter");
        let text = "ab سلام";
        let marked = 1..text.len() - 2;
        let r = runs(text, Some(&marked), &body, gpui::black());
        assert_eq!(r.iter().map(|r| r.len).sum::<usize>(), text.len());
        let underlined: usize = r.iter().filter(|r| r.underline.is_some()).map(|r| r.len).sum();
        assert_eq!(underlined, marked.len());
        assert!(r.iter().any(|r| r.font.family.as_ref() == fonts::PERSIAN && r.underline.is_some()));
        assert!(runs("", None, &body, gpui::black()).is_empty());
    }
}

#[cfg(test)]
#[path = "input_tests.rs"]
mod window_tests;

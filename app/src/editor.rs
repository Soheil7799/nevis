//! The prose editor: one rope buffer, soft wrap to the window's width, a direction per paragraph,
//! a caret and selection through mixed Persian and English, IME input, and Live Preview of
//! headings and bold.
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

use std::ops::Range;
use std::path::PathBuf;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, FontWeight, GlobalElementId, KeyBinding,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point,
    ScrollEvent, Style, Subscription, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, WrappedLine,
    actions, div, fill, point, prelude::*, px, relative, size,
};
use ropey::Rope;
use unicode_segmentation::UnicodeSegmentation;

use crate::bench::Bench;
use crate::lines::Lines;
use crate::markdown::{self, Look, View};
use crate::theme::{Theme, hsla};
use crate::{bidi, fonts};

actions!(
    editor,
    [
        Backspace,
        Delete,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        Home,
        End,
        SelectAll,
        Enter,
        Copy,
        Cut,
        Paste,
        Save,
    ]
);

pub fn bind_keys(cx: &mut App) {
    let context = Some("Editor");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("up", Up, context),
        KeyBinding::new("down", Down, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("shift-up", SelectUp, context),
        KeyBinding::new("shift-down", SelectDown, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("ctrl-a", SelectAll, context),
        KeyBinding::new("enter", Enter, context),
        KeyBinding::new("ctrl-c", Copy, context),
        KeyBinding::new("ctrl-x", Cut, context),
        KeyBinding::new("ctrl-v", Paste, context),
        KeyBinding::new("ctrl-s", Save, context),
    ]);
}

const LINE_HEIGHT: f32 = 1.6;
/// Space left and right of the text column, and above the first paragraph.
const PAD: Pixels = px(40.);

/// How much larger a heading of each level is drawn (index 0: a paragraph).
const HEADING_SCALE: [f32; 7] = [1.0, 1.9, 1.55, 1.3, 1.15, 1.05, 1.0];

/// One paragraph as last laid out, in screen coordinates.
struct Shown {
    line: usize,
    /// Its first byte in the buffer, and its length there (without the '\n').
    start: usize,
    len: usize,
    top: Pixels,
    height: Pixels,
    line_height: Pixels,
    view: View,
    lines: Lines,
}

/// A paragraph shaped for drawing.
struct Shaped {
    view: View,
    line: WrappedLine,
    line_height: Pixels,
}

impl Shaped {
    fn height(&self) -> Pixels {
        self.line.size(self.line_height).height
    }
}

pub struct Editor {
    focus: FocusHandle,
    pub rope: Rope,
    path: PathBuf,
    pub sel: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    /// The paragraph at the top of the view and how far it is scrolled up past the top.
    top_line: usize,
    top_offset: Pixels,
    /// Scrolling asked for since the last layout.
    pub pending_scroll: Pixels,
    /// Scroll so the caret shows on the next layout.
    reveal: bool,
    /// Wrapped height of each paragraph with its markup hidden, at `heights_width`.
    heights: Vec<Option<Pixels>>,
    heights_width: Pixels,
    shown: Vec<Shown>,
    text_left: Pixels,
    selecting: bool,
    pub bench: Option<Bench>,
    dev_input_done: bool,
    /// Text size in pixels: the settings' points, at 96 dpi as GTK's.
    font_size: f32,
    theme: Theme,
    /// Markdown is in Live Preview, in the text font; anything else is source, in the code font.
    markdown: bool,
    _theme_changed: Subscription,
}

impl Editor {
    pub fn new(path: PathBuf, text: &str, cx: &mut Context<Self>) -> Self {
        let rope = Rope::from_str(text);
        let lines = rope.len_lines();
        Editor {
            focus: cx.focus_handle(),
            rope,
            sel: 0..0,
            reversed: false,
            marked: None,
            top_line: 0,
            top_offset: px(0.),
            pending_scroll: px(0.),
            reveal: false,
            heights: vec![None; lines],
            heights_width: px(0.),
            shown: Vec::new(),
            text_left: px(0.),
            selecting: false,
            bench: Bench::from_env(),
            dev_input_done: false,
            font_size: nevis_core::settings::get().text_size as f32 * 4. / 3.,
            theme: cx.global::<Theme>().clone(),
            markdown: path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e, "md" | "markdown" | "mdown" | "mkd" | "mkdn")),
            _theme_changed: cx.observe_global::<Theme>(|editor, cx| {
                editor.theme = cx.global::<Theme>().clone();
                // The fonts may have changed with it.
                editor.heights.fill(None);
                cx.notify();
            }),
            path,
        }
        .with_dev_selection()
    }

    /// `NEVIS_SELECT=a-b` (debug builds, for screenshots): start with bytes a..b selected (the
    /// caret at b).
    fn with_dev_selection(mut self) -> Self {
        if cfg!(debug_assertions)
            && let Some((a, b)) = std::env::var("NEVIS_SELECT").ok().and_then(|v| {
                let (a, b) = v.split_once('-')?;
                Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?))
            })
        {
            let len = self.rope.len_bytes();
            self.sel = a.min(b).min(len)..a.max(b).min(len);
            self.reversed = b < a;
            self.reveal = true;
        }
        self
    }

    /// Debug builds, for screenshots, once after the first paint: `NEVIS_CLICK=x,y` shift-clicks
    /// there (window coordinates; the selection runs from the caret), then `NEVIS_TYPE=text`
    /// types at the caret.
    pub fn dev_input(&mut self, cx: &mut Context<Self>) {
        if !cfg!(debug_assertions) || std::mem::replace(&mut self.dev_input_done, true) {
            return;
        }
        if let Some((x, y)) = std::env::var("NEVIS_CLICK").ok().and_then(|v| {
            let (x, y) = v.split_once(',')?;
            Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?))
        }) {
            let at = self.index_at(point(px(x), px(y)));
            self.select_to(at, cx);
        }
        if let Ok(text) = std::env::var("NEVIS_TYPE") {
            for ch in text.chars() {
                let mut buf = [0; 4];
                self.replace(self.sel.clone(), ch.encode_utf8(&mut buf));
            }
            cx.notify();
        }
    }

    /// The paragraph at the top of the view.
    pub fn at_line(&self) -> usize {
        self.top_line
    }

    pub fn cursor(&self) -> usize {
        if self.reversed {
            self.sel.start
        } else {
            self.sel.end
        }
    }

    /// Paragraph `ix`'s text, without its '\n'.
    pub fn line_text(&self, ix: usize) -> String {
        let mut text = self.rope.line(ix).to_string();
        if text.ends_with('\n') {
            text.pop();
        }
        text
    }

    fn line_start(&self, ix: usize) -> usize {
        self.rope.line_to_byte(ix)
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
        let len = self.rope.len_bytes();
        let range = range.start.min(len)..range.end.min(len).max(range.start.min(len));
        let first = self.rope.byte_to_line(range.start);
        let last = self.rope.byte_to_line(range.end);
        let (from, to) = (
            self.rope.byte_to_char(range.start),
            self.rope.byte_to_char(range.end),
        );
        let start = self.rope.char_to_byte(from);
        self.rope.remove(from..to);
        self.rope.insert(from, text);
        let added = text.bytes().filter(|&b| b == b'\n').count();
        self.heights
            .splice(first..=last, std::iter::repeat_n(None, added + 1));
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
        self.reveal = true;
    }

    /// Puts the caret at `offset` and shows it.
    pub fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let offset = offset.min(self.rope.len_bytes());
        self.sel = offset..offset;
        self.reversed = false;
        self.reveal = true;
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let offset = offset.min(self.rope.len_bytes());
        if self.reversed {
            self.sel.start = offset;
        } else {
            self.sel.end = offset;
        }
        if self.sel.end < self.sel.start {
            self.reversed = !self.reversed;
            self.sel = self.sel.end..self.sel.start;
        }
        self.reveal = true;
        cx.notify();
    }

    fn caret_rtl(&self) -> bool {
        bidi::first_strong_rtl(&self.line_text(self.rope.byte_to_line(self.cursor())))
    }

    /// The offset one visual row up (`-1`) or down (`1`) from the caret, keeping its x.
    /// shortcut: the x isn't remembered across several moves; keep a goal x when it matters.
    fn vertical(&self, dir: i32) -> usize {
        let caret = self.cursor();
        let Some((at, line_height)) = self.caret_point(caret) else {
            // The caret is scrolled out of view: move by paragraph.
            let ix = self.rope.byte_to_line(caret);
            let target = (ix as i64 + dir as i64).clamp(0, self.rope.len_lines() as i64 - 1);
            return self.line_start(target as usize);
        };
        let y = if dir < 0 {
            at.y - px(1.)
        } else {
            at.y + line_height + px(1.)
        };
        self.index_at(point(at.x, y))
    }

    /// The caret's top-left corner on screen and its row's height, when it is laid out.
    fn caret_point(&self, offset: usize) -> Option<(Point<Pixels>, Pixels)> {
        let ix = self.rope.byte_to_line(offset);
        let s = self.shown.iter().find(|s| s.line == ix)?;
        let p = s.lines.caret(s.view.to_view(offset - s.start));
        Some((point(self.text_left + p.x, s.top + p.y), s.line_height))
    }

    /// The buffer offset under screen point `p`, from what was last laid out.
    fn index_at(&self, p: Point<Pixels>) -> usize {
        let (Some(first), Some(last)) = (self.shown.first(), self.shown.last()) else {
            return 0;
        };
        if p.y < first.top {
            return first.start;
        }
        if p.y >= last.top + last.height {
            return last.start + last.len;
        }
        let s = self
            .shown
            .iter()
            .find(|s| p.y < s.top + s.height)
            .unwrap_or(last);
        let local = point(p.x - self.text_left, p.y - s.top);
        s.start + s.view.to_source(s.lines.index_at(local)).min(s.len)
    }

    /// Shapes paragraph `ix` at `width`, with its markup shown when `raw`.
    fn shape(&self, ix: usize, raw: bool, width: Pixels, window: &Window) -> Shaped {
        let started = std::time::Instant::now();
        let shaped = self.shape_inner(ix, raw, width, window);
        crate::bench::part(0, started);
        shaped
    }

    fn shape_inner(&self, ix: usize, raw: bool, width: Pixels, window: &Window) -> Shaped {
        let text = self.line_text(ix);
        let view = markdown::view(&text, raw || !self.markdown);
        let scale = HEADING_SCALE[view.heading as usize];
        let font_size = px(self.font_size * scale);
        let line_height = px((self.font_size * scale * LINE_HEIGHT).round());
        // The IME's text being composed is underlined (it is on the caret's paragraph: raw).
        let marked = self.marked.as_ref().and_then(|m| {
            let start = self.line_start(ix);
            (raw && m.start >= start && m.end <= start + text.len())
                .then(|| m.start - start..m.end - start)
        });
        let runs = runs_for(&view, marked, &self.theme, self.markdown);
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
        Shaped {
            view,
            line,
            line_height,
        }
    }

    /// Paragraph `ix`'s height (cached unless it is the caret's, whose markup shows).
    fn height(&mut self, ix: usize, caret_line: usize, width: Pixels, window: &Window) -> Pixels {
        if ix != caret_line
            && let Some(h) = self.heights[ix]
        {
            return h;
        }
        let shaped = self.shape(ix, ix == caret_line, width, window);
        let h = shaped.height();
        if ix != caret_line {
            self.heights[ix] = Some(h);
        }
        h
    }

    /// Moves the scroll anchor so `offset` is a distance into paragraph `ix`, `0 <= offset <
    /// height`, without passing the first paragraph or the last one's top.
    fn normalize(&mut self, caret_line: usize, width: Pixels, window: &Window) {
        let last = self.rope.len_lines() - 1;
        while self.top_offset < px(0.) && self.top_line > 0 {
            self.top_line -= 1;
            let h = self.height(self.top_line, caret_line, width, window);
            self.top_offset += h;
        }
        if self.top_offset < px(0.) {
            self.top_offset = px(0.);
        }
        while self.top_line < last {
            let h = self.height(self.top_line, caret_line, width, window);
            if self.top_offset < h {
                break;
            }
            self.top_offset -= h;
            self.top_line += 1;
        }
        if self.top_line == last {
            let h = self.height(last, caret_line, width, window);
            self.top_offset = self.top_offset.min((h - px(1.)).max(px(0.)));
        }
    }

    /// Lays out the paragraphs in view inside `bounds`; returns what to paint.
    fn layout(&mut self, bounds: Bounds<Pixels>, window: &mut Window) -> Painted {
        if let Some(bench) = self.bench.as_mut() {
            bench.layout_started = Some(std::time::Instant::now());
        }
        let width = (bounds.size.width - PAD * 2.).max(px(80.));
        if width != self.heights_width {
            self.heights.iter_mut().for_each(|h| *h = None);
            self.heights_width = width;
        }
        self.text_left = bounds.left() + PAD;
        let caret = self.cursor();
        let caret_line = self.rope.byte_to_line(caret);
        let view_top = bounds.top() + PAD;
        let view_height = bounds.size.height - PAD;
        self.top_offset += std::mem::take(&mut self.pending_scroll);
        self.normalize(caret_line, width, window);

        if std::mem::take(&mut self.reveal) {
            let shaped = self.shape(caret_line, true, width, window);
            let start = self.line_start(caret_line);
            let lines = Lines::new(
                &shaped.view.text,
                [&**shaped.line],
                width,
                shaped.line_height,
            );
            let row_top = lines.caret(shaped.view.to_view(caret - start)).y;
            let row_bottom = row_top + shaped.line_height;
            if caret_line < self.top_line
                || (caret_line == self.top_line && row_top < self.top_offset)
            {
                self.top_line = caret_line;
                self.top_offset = row_top;
            } else {
                // From the view's top down to the caret paragraph, or past the view's bottom.
                let mut y = -self.top_offset;
                let mut ix = self.top_line;
                while ix < caret_line && y < view_height {
                    y += self.height(ix, caret_line, width, window);
                    ix += 1;
                }
                if ix == caret_line && y + row_bottom <= view_height {
                    // In view already.
                } else if ix == caret_line {
                    self.top_offset += y + row_bottom - view_height;
                } else {
                    self.top_line = caret_line;
                    self.top_offset = row_bottom - view_height;
                }
            }
            self.normalize(caret_line, width, window);
        }

        // One paragraph above the view and one below it are laid out too.
        let n = self.rope.len_lines();
        let mut ix = self.top_line.saturating_sub(1);
        let mut y = view_top - self.top_offset;
        if ix < self.top_line {
            y -= self.height(ix, caret_line, width, window);
        }
        let bottom = bounds.bottom();
        let mut shown = Vec::new();
        let mut paint = Vec::new();
        let mut below = 0;
        while ix < n && below < 2 {
            let shaped = self.shape(ix, ix == caret_line, width, window);
            let height = shaped.height();
            if ix != caret_line {
                self.heights[ix] = Some(height);
            }
            let started = std::time::Instant::now();
            let lines = Lines::new(
                &shaped.view.text,
                [&**shaped.line],
                width,
                shaped.line_height,
            );
            crate::bench::part(1, started);
            let align = lines.paras.first().map_or(TextAlign::Left, |p| p.align);
            let start = self.line_start(ix);
            paint.push((
                shaped.line,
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
                view: shaped.view,
                lines,
            });
            y += height;
            if y >= bottom {
                below += 1;
            }
            ix += 1;
        }
        self.shown = shown;

        let selection_color = hsla(self.theme.colors.selection);
        let mut selection = Vec::new();
        for s in &self.shown {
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
        let cursor = self
            .sel
            .is_empty()
            .then(|| self.caret_point(caret))
            .flatten()
            .map(|(at, h)| fill(Bounds::new(at, size(px(2.), h)), hsla(self.theme.colors.accent)));
        Painted {
            lines: paint,
            selection,
            cursor,
        }
    }

    fn scroll(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let dy = e.delta.pixel_delta(px(self.font_size * LINE_HEIGHT)).y;
        self.pending_scroll -= dy;
        cx.notify();
    }

    fn save(&mut self, _: &Save, _: &mut Window, _: &mut Context<Self>) {
        // Written beside the file, then renamed over it, so a failed write loses nothing.
        let tmp = self.path.with_extension("nevis-save");
        let result = std::fs::File::create(&tmp)
            .and_then(|f| self.rope.write_to(std::io::BufWriter::new(f)))
            .and_then(|()| std::fs::rename(&tmp, &self.path));
        match result {
            Ok(()) => eprintln!("nevis-gpui: saved {}", self.path.display()),
            Err(err) => eprintln!("nevis-gpui: not saved: {err}"),
        }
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
        self.select_to(to, cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        let to = if self.caret_rtl() {
            self.prev_boundary(self.cursor())
        } else {
            self.next_boundary(self.cursor())
        };
        self.select_to(to, cx);
    }

    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.vertical(-1), cx);
    }

    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.vertical(1), cx);
    }

    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.vertical(-1), cx);
    }

    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.vertical(1), cx);
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.line_bounds(self.cursor()).0, cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.line_bounds(self.cursor()).1, cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.sel = 0..self.rope.len_bytes();
        self.reversed = false;
        cx.notify();
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.sel.is_empty() {
            let at = self.cursor();
            let prev = self.prev_boundary(at);
            if prev == at {
                return window.play_system_bell();
            }
            self.sel = prev..at;
        }
        self.edit(self.sel.clone(), "", window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.sel.is_empty() {
            let at = self.cursor();
            let next = self.next_boundary(at);
            if next == at {
                return window.play_system_bell();
            }
            self.sel = at..next;
        }
        self.edit(self.sel.clone(), "", window, cx);
    }

    fn enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(self.sel.clone(), "\n", window, cx);
    }

    fn selected_text(&self) -> String {
        self.rope.byte_slice(self.sel.clone()).to_string()
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.sel.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.selected_text()));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sel.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.selected_text()));
            self.edit(self.sel.clone(), "", window, cx);
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.edit(self.sel.clone(), &text.replace("\r\n", "\n"), window, cx);
        }
    }

    fn edit(
        &mut self,
        range: Range<usize>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace(range, text);
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.selecting = true;
        let at = self.index_at(e.position);
        if e.modifiers.shift {
            self.select_to(at, cx);
        } else {
            self.move_to(at, cx);
        }
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            self.select_to(self.index_at(e.position), cx);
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

/// The text runs of a paragraph's view: Persian in Vazirmatn (named per run, so bold stays
/// bold), the rest in the text font (the code font outside Markdown); headings bold and in the
/// heading colour; shown markup dimmed; the IME's `marked` range underlined.
fn runs_for(view: &View, marked: Option<Range<usize>>, theme: &Theme, markdown: bool) -> Vec<TextRun> {
    let c = &theme.colors;
    let mut out = Vec::new();
    let mut at = 0;
    for &(len, look) in &view.runs {
        let mut piece_at = at;
        for (piece, persian) in fonts::by_script(&view.text[at..at + len]) {
            let bold = look == Look::Bold || view.heading > 0;
            let family = match (persian, markdown) {
                (true, _) => fonts::PERSIAN.into(),
                (false, true) => theme.body.clone(),
                (false, false) => theme.mono.clone(),
            };
            let run = TextRun {
                len: 0,
                font: fonts::font(
                    family,
                    if bold {
                        FontWeight::BOLD
                    } else {
                        FontWeight::NORMAL
                    },
                ),
                color: hsla(match look {
                    Look::Markup => c.dim,
                    _ if view.heading > 0 => c.heading,
                    _ => c.text,
                }),
                background_color: None,
                underline: None,
                strikethrough: None,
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
                    underline: underlined.then(|| UnderlineStyle {
                        color: Some(run.color),
                        thickness: px(1.),
                        wavy: false,
                    }),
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
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.rope.len_utf16_cu())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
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
        self.edit(range, text, window, cx);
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
        let (a, h) = self.caret_point(range.start)?;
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
        Some(self.offset_to_utf16(self.index_at(p)))
    }
}

/// What a frame paints: each paragraph's shaped text with its origin, alignment and row
/// height; the selection; the caret.
struct Painted {
    lines: Vec<(WrappedLine, Point<Pixels>, TextAlign, Pixels)>,
    selection: Vec<PaintQuad>,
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
            .update(cx, |editor, _| editor.layout(bounds, window))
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
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for quad in painted.selection.drain(..) {
                window.paint_quad(quad);
            }
            let width = self.editor.read(cx).heights_width;
            for (line, origin, align, line_height) in &painted.lines {
                let line_bounds = Bounds::new(*origin, size(width, line.size(*line_height).height));
                if let Err(err) =
                    line.paint(*origin, *line_height, *align, Some(line_bounds), window, cx)
                {
                    eprintln!("nevis-gpui: paint: {err}");
                }
            }
            if focus.is_focused(window)
                && let Some(cursor) = painted.cursor.take()
            {
                window.paint_quad(cursor);
            }
        });
        self.editor
            .update(cx, |editor, cx| {
                crate::bench::painted(editor, window, cx);
                crate::devhooks::painted(cx);
            });
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("editor")
            .role(gpui::Role::MultilineTextInput)
            .aria_label("Note")
            .key_context("Editor")
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .size_full()
            .bg(hsla(self.theme.colors.background))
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
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::save))
            .on_scroll(cx.listener(Self::scroll))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .child(EditorElement {
                editor: cx.entity(),
            })
    }
}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

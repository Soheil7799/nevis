//! A one-line text field (the find bar's): typing and IME, a caret and selection that follow
//! bidi (Persian right to left, by its first strong character), clicks and drags, clipboard.
//!
//! The input handling follows Zed's GPUI `examples/input.rs` (Apache-2.0, Copyright Zed
//! Industries, Inc., licence in `vendor/zed/LICENSE-APACHE`), as `editor.rs` does.
//! shortcut: no horizontal scroll; text wider than the field is clipped. Scroll to the caret if
//! long queries turn out to matter.

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, FontWeight, GlobalElementId,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, PaintQuad, Pixels, Point,
    SharedString, Style, TextRun, UTF16Selection, UnderlineStyle, Window, WrappedLine, actions,
    div, fill, point, prelude::*, px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::lines::Lines;
use crate::theme::{self, hsla};
use crate::caret::Caret;
use crate::{a11y, bidi, fonts};

actions!(
    libnevis,
    [
        /// Deletes the selection, or the character before the caret.
        #[action(name = "FieldBackspace")]
        Backspace,
        /// Deletes the selection, or the character after the caret.
        #[action(name = "FieldDelete")]
        Delete,
        /// One character left on screen.
        #[action(name = "FieldLeft")]
        Left,
        /// One character right on screen.
        #[action(name = "FieldRight")]
        Right,
        /// Extends the selection one character left.
        #[action(name = "FieldSelectLeft")]
        SelectLeft,
        /// Extends the selection one character right.
        #[action(name = "FieldSelectRight")]
        SelectRight,
        /// To the start of the field.
        #[action(name = "FieldHome")]
        Home,
        /// To the end of the field.
        #[action(name = "FieldEnd")]
        End,
        /// Extends the selection to the start.
        #[action(name = "FieldSelectHome")]
        SelectHome,
        /// Extends the selection to the end.
        #[action(name = "FieldSelectEnd")]
        SelectEnd,
        /// Selects the whole text.
        #[action(name = "FieldSelectAll")]
        SelectAll,
        /// Copies the selection.
        #[action(name = "FieldCopy")]
        Copy,
        /// Cuts the selection.
        #[action(name = "FieldCut")]
        Cut,
        /// Pastes the clipboard's text.
        #[action(name = "FieldPaste")]
        Paste,
    ]
);

/// The text changed.
pub struct Changed;

/// A one-line text field (the find bar's), with its own keys under the `Field` context.
pub struct Field {
    focus: FocusHandle,
    /// What a screen reader calls it.
    label: SharedString,
    placeholder: SharedString,
    /// Its text.
    pub text: String,
    sel: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    /// The text as last laid out, and its top-left corner on screen.
    laid: Option<(Lines, Point<Pixels>)>,
    selecting: bool,
    style: theme::Style,
    caret: Caret,
}

impl EventEmitter<Changed> for Field {}

impl Field {
    /// An empty field: `label` for screen readers, `placeholder` shown while empty.
    pub fn new(label: &str, placeholder: &str, style: theme::Style, cx: &mut Context<Self>) -> Self {
        Field {
            focus: cx.focus_handle(),
            label: SharedString::from(label.to_owned()),
            placeholder: SharedString::from(placeholder.to_owned()),
            text: String::new(),
            sel: 0..0,
            reversed: false,
            marked: None,
            laid: None,
            selecting: false,
            style,
            caret: Caret::new(cx),
        }
    }

    /// Draws in `style` from now on.
    pub fn set_style(&mut self, style: theme::Style, cx: &mut Context<Self>) {
        if style != self.style {
            self.style = style;
            cx.notify();
        }
    }

    /// Sets the text, all of it selected.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.text != text {
            self.text = text.to_owned();
            cx.emit(Changed);
        }
        self.select_everything(cx);
    }

    /// Selects `range` (bytes, clamped to the text and its character boundaries).
    pub fn select(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let end = range.end.min(self.text.len());
        let start = range.start.min(end);
        if self.text.is_char_boundary(start) && self.text.is_char_boundary(end) {
            self.sel = start..end;
            self.reversed = false;
            cx.notify();
        }
    }

    fn select_everything(&mut self, cx: &mut Context<Self>) {
        self.sel = 0..self.text.len();
        self.reversed = false;
        cx.notify();
    }

    fn cursor(&self) -> usize {
        if self.reversed { self.sel.start } else { self.sel.end }
    }

    fn rtl(&self) -> bool {
        bidi::first_strong_rtl(&self.text)
    }

    fn prev_boundary(&self, at: usize) -> usize {
        self.text
            .grapheme_indices(true)
            .rev()
            .find_map(|(i, _)| (i < at).then_some(i))
            .unwrap_or(0)
    }

    fn next_boundary(&self, at: usize) -> usize {
        self.text
            .grapheme_indices(true)
            .find_map(|(i, _)| (i > at).then_some(i))
            .unwrap_or(self.text.len())
    }

    fn move_to(&mut self, at: usize, cx: &mut Context<Self>) {
        self.sel = at..at;
        self.reversed = false;
        cx.notify();
    }

    fn select_to(&mut self, at: usize, cx: &mut Context<Self>) {
        if self.reversed {
            self.sel.start = at;
        } else {
            self.sel.end = at;
        }
        if self.sel.end < self.sel.start {
            self.reversed = !self.reversed;
            self.sel = self.sel.end..self.sel.start;
        }
        cx.notify();
    }

    /// One character on screen to the left (`left`) or right: forward in Persian text.
    fn step(&mut self, left: bool, select: bool, cx: &mut Context<Self>) {
        let forward = left == self.rtl();
        if !select && !self.sel.is_empty() {
            let edge = if forward { self.sel.end } else { self.sel.start };
            return self.move_to(edge, cx);
        }
        let at = if forward {
            self.next_boundary(self.cursor())
        } else {
            self.prev_boundary(self.cursor())
        };
        if select { self.select_to(at, cx) } else { self.move_to(at, cx) }
    }

    fn edge(&mut self, end: bool, select: bool, cx: &mut Context<Self>) {
        let at = if end { self.text.len() } else { 0 };
        if select { self.select_to(at, cx) } else { self.move_to(at, cx) }
    }

    fn replace(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        let text = text.replace(['\n', '\r'], " ");
        self.text.replace_range(range.clone(), &text);
        let at = range.start + text.len();
        self.sel = at..at;
        self.reversed = false;
        self.marked = None;
        cx.emit(Changed);
        cx.notify();
    }

    fn delete(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.sel.is_empty() {
            let at = self.cursor();
            let other = if forward { self.next_boundary(at) } else { self.prev_boundary(at) };
            self.sel = at.min(other)..at.max(other);
        }
        self.replace(self.sel.clone(), "", cx);
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.sel.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.sel.clone()].to_owned()));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        self.copy(&Copy, window, cx);
        if !self.sel.is_empty() {
            self.replace(self.sel.clone(), "", cx);
        }
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace(self.sel.clone(), &text, cx);
        }
    }

    fn index_at(&self, p: Point<Pixels>) -> usize {
        self.laid
            .as_ref()
            .map_or(0, |(lines, origin)| lines.index_at(p - *origin).min(self.text.len()))
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if e.click_count >= 2 {
            return self.select_everything(cx);
        }
        self.selecting = true;
        let at = self.index_at(e.position);
        if e.modifiers.shift { self.select_to(at, cx) } else { self.move_to(at, cx) }
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            self.select_to(self.index_at(e.position), cx);
        }
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        self.text[..offset.min(self.text.len())].encode_utf16().count()
    }

    fn utf16_to_offset(&self, offset: usize) -> usize {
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
        let start = self.utf16_to_offset(r.start);
        start..self.utf16_to_offset(r.end).max(start)
    }

    fn range_to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(r.start)..self.offset_to_utf16(r.end)
    }

    fn runs(&self, text: &str, color: gpui::Hsla) -> Vec<TextRun> {
        let mut at = 0;
        let mut out = Vec::new();
        for (len, persian) in fonts::by_script(text) {
            let family = if persian { fonts::PERSIAN.into() } else { self.style.body.clone() };
            let run = TextRun {
                len,
                font: fonts::font(family, FontWeight::NORMAL),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            // The IME's text being composed is underlined.
            match self.marked.as_ref().filter(|m| m.start >= at && m.end <= at + len) {
                Some(m) => {
                    let underline = Some(UnderlineStyle { color: Some(color), thickness: px(1.), wavy: false });
                    out.push(TextRun { len: m.start - at, ..run.clone() });
                    out.push(TextRun { len: m.len(), underline, ..run.clone() });
                    out.push(TextRun { len: at + len - m.end, ..run });
                }
                None => out.push(run),
            }
            at += len;
        }
        out.retain(|r| r.len > 0);
        out
    }
}

impl Focusable for Field {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Field {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.clone();
        self.caret.sync(&focus, (&self.text, &self.sel, self.reversed), self.style.caret_blink(), window, cx);
        let (anchor, caret) = if self.reversed { (self.sel.end, self.sel.start) } else { (self.sel.start, self.sel.end) };
        let runs = window.is_a11y_active().then(|| a11y::TextRuns::new(&self.text, Some((anchor, caret)))).flatten();
        let c = &self.style.colors;
        div()
            .id(ElementId::Name(self.label.clone()))
            .role(gpui::Role::TextInput)
            .aria_label(self.label.clone())
            .aria_placeholder(self.placeholder.clone())
            .when_some(runs, |field, runs| field.a11y_synthetic_children(move |b| runs.push(b)))
            .key_context("Field")
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .flex_1()
            .min_w(px(120.))
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(hsla(c.border))
            .bg(hsla(c.background))
            .focus(|s| s.border_color(hsla(c.accent)))
            .on_action(cx.listener(|f, _: &Backspace, _, cx| f.delete(false, cx)))
            .on_action(cx.listener(|f, _: &Delete, _, cx| f.delete(true, cx)))
            .on_action(cx.listener(|f, _: &Left, _, cx| f.step(true, false, cx)))
            .on_action(cx.listener(|f, _: &Right, _, cx| f.step(false, false, cx)))
            .on_action(cx.listener(|f, _: &SelectLeft, _, cx| f.step(true, true, cx)))
            .on_action(cx.listener(|f, _: &SelectRight, _, cx| f.step(false, true, cx)))
            .on_action(cx.listener(|f, _: &Home, _, cx| f.edge(false, false, cx)))
            .on_action(cx.listener(|f, _: &End, _, cx| f.edge(true, false, cx)))
            .on_action(cx.listener(|f, _: &SelectHome, _, cx| f.edge(false, true, cx)))
            .on_action(cx.listener(|f, _: &SelectEnd, _, cx| f.edge(true, true, cx)))
            .on_action(cx.listener(|f, _: &SelectAll, _, cx| f.select_everything(cx)))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(|f, _, _, _| f.selecting = false))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|f, _, _, _| f.selecting = false))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .child(FieldElement { field: cx.entity() })
    }
}

struct Painted {
    line: WrappedLine,
    align: gpui::TextAlign,
    line_height: Pixels,
    selection: Vec<PaintQuad>,
    cursor: Option<PaintQuad>,
}

struct FieldElement {
    field: Entity<Field>,
}

fn text_size(window: &Window) -> Pixels {
    window.text_style().font_size.to_pixels(window.rem_size())
}

impl Element for FieldElement {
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
        style.size.height = window.line_height().into();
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
        let line_height = window.line_height();
        let font_size = text_size(window);
        self.field.update(cx, |field, _| {
            let c = &field.style.colors.clone();
            let (shown, color) = if field.text.is_empty() {
                (field.placeholder.to_string(), hsla(c.dim))
            } else {
                (field.text.clone(), hsla(c.text))
            };
            let runs = field.runs(&shown, color);
            let line = window
                .text_system()
                .shape_text(shown.clone().into(), font_size, &runs, None, None)
                .ok()
                .and_then(|mut lines| (!lines.is_empty()).then(|| lines.remove(0)))
                .unwrap_or_default();
            let lines = Lines::new(&shown, [&**line], bounds.size.width, line_height);
            let align = lines.paras.first().map_or(gpui::TextAlign::Left, |p| p.align);
            let origin = bounds.origin;
            let mut selection = Vec::new();
            let mut cursor = None;
            if field.text.is_empty() {
                // The caret at the placeholder's start edge.
                let x = if align == gpui::TextAlign::Right { bounds.right() - px(2.) } else { origin.x };
                cursor = Some(fill(Bounds::new(point(x, origin.y), size(px(2.), line_height)), hsla(c.accent)));
            } else if field.sel.is_empty() {
                let p = lines.caret(field.cursor());
                let x = if field.rtl() { p.x - px(2.) } else { p.x };
                cursor = Some(fill(
                    Bounds::new(point(origin.x + x, origin.y + p.y), size(px(2.), line_height)),
                    hsla(c.accent),
                ));
            } else {
                for b in lines.spans(field.sel.start, field.sel.end) {
                    selection.push(fill(Bounds::new(origin + b.origin, b.size), hsla(c.selection)));
                }
            }
            field.laid = Some((lines, origin));
            Painted {
                line,
                align,
                line_height,
                selection,
                cursor,
            }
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
        let focus = self.field.read(cx).focus.clone();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.field.clone()), cx);
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for quad in painted.selection.drain(..) {
                window.paint_quad(quad);
            }
            if let Err(err) =
                painted
                    .line
                    .paint(bounds.origin, painted.line_height, painted.align, Some(bounds), window, cx)
            {
                eprintln!("libnevis: paint: {err}");
            }
            if focus.is_focused(window)
                && self.field.read(cx).caret.visible(cx)
                && let Some(cursor) = painted.cursor.take()
            {
                window.paint_quad(cursor);
            }
        });
    }
}

impl EntityInputHandler for Field {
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
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.sel),
            reversed: self.reversed,
        })
    }

    fn set_selected_text_range(&mut self, range_utf16: Range<usize>, _: &mut Window, cx: &mut Context<Self>) {
        self.sel = self.range_from_utf16(&range_utf16);
        self.reversed = false;
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.offset_to_utf16(self.text.len()))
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
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .map(|r| self.range_from_utf16(&r))
            .or(self.marked.clone())
            .unwrap_or(self.sel.clone());
        self.replace(range, text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        new_selected_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .map(|r| self.range_from_utf16(&r))
            .or(self.marked.clone())
            .unwrap_or(self.sel.clone());
        self.replace(range.clone(), text, cx);
        self.marked = (!text.is_empty()).then(|| range.start..range.start + text.len());
        if let Some(selected) = new_selected_utf16 {
            let base = self.offset_to_utf16(range.start);
            self.sel = self.range_from_utf16(&(base + selected.start..base + selected.end));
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
        let (lines, origin) = self.laid.as_ref()?;
        let (a, b) = (lines.caret(range.start), lines.caret(range.end));
        Some(Bounds::from_corners(
            point(origin.x + a.x.min(b.x), origin.y),
            point(origin.x + a.x.max(b.x) + px(1.), origin.y + window.line_height()),
        ))
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.offset_to_utf16(self.index_at(p)))
    }
}

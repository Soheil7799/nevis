//! Selection over read-only styled text cut in many segments: a chat's messages, a document's
//! blocks, any list of `StyledText` pieces, on screen or not.
//!
//! Each piece of text is a *segment*, named by a key `K` the host picks; keys sort in reading
//! order (loom uses `(message, segment)`). A position is a segment and a byte in its text
//! ([`Pos`]), so a [`Selection`] spans segments whether or not they are laid out: in a
//! virtual list, rows scrolled away keep their part of the selection, and it paints again when
//! they come back.
//!
//! The parts:
//! - [`SelectableText`]: a segment's element. A `StyledText` that paints its part of the
//!   selection under its glyphs (per visual piece, right-to-left rows included), draws inline
//!   code as rounded chips, shows a hand over links, gives screen readers its text as runs,
//!   and registers its laid-out text with the shared state each frame.
//! - [`TextSelection`]: that shared state ([`SharedSelection`]). The selection, the drag, its
//!   unit (characters, words or whole segments, by the press's click count), and the segments
//!   painted this frame for hit-testing a point ([`TextSelection::hit`]) and finding the link
//!   under a glyph ([`TextSelection::link_at`]).
//! - [`selected_text`]: the selection's text for a copy, in reading order, from the segments'
//!   texts (laid out or not).
//!
//! Words are Unicode word segments (`unicode-segmentation`), so a Persian word written with a
//! zero-width non-joiner is one word.
//!
//! The host owns the pointer: it adds window-level listeners (a drag keeps going outside the
//! list) and calls `press_at`, `drag_at` and `release` from them (and `end_drag` when a move comes with
//! the button up: the release went elsewhere); it scrolls during a drag and
//! writes the clipboard. Each frame, before the segments paint, it calls
//! [`TextSelection::begin_frame`]:
//!
//! ```no_run
//! use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Window};
//! use libnevis::select::SharedSelection;
//!
//! fn listeners(sel: SharedSelection<(usize, usize)>, window: &mut Window) {
//!     let down = sel.clone();
//!     window.on_mouse_event(move |e: &MouseDownEvent, phase, window, _| {
//!         if phase.bubble() && e.button == MouseButton::Left {
//!             down.borrow_mut().press_at(e.position, e.click_count, e.modifiers.shift);
//!             window.refresh();
//!         }
//!     });
//!     let moved = sel.clone();
//!     window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, _| {
//!         if !phase.bubble() {
//!             return;
//!         }
//!         let mut moved = moved.borrow_mut();
//!         if e.pressed_button != Some(MouseButton::Left) {
//!             // The release happened outside the window: the drag ends here.
//!             moved.end_drag();
//!         } else if moved.drag_at(e.position) {
//!             window.refresh();
//!         }
//!     });
//!     window.on_mouse_event(move |e: &MouseUpEvent, phase, _, _| {
//!         if phase.bubble() && e.button == MouseButton::Left
//!             && let Some(link) = sel.borrow_mut().release(e.position, e.click_count)
//!         {
//!             println!("open {link}");
//!         }
//!     });
//! }
//! ```
//!
//! nevis's own rendered view does not use it: that view is the editor with all markup hidden,
//! one rope with one selection shared with the source view (so Ctrl+E keeps it), drawn from
//! its paragraph cache and blocks rather than from `StyledText` segments.
//!
//! Checked against gpui-kit (Longbridge, commit 1c59d66): `crates/base/src/text/selection.rs`
//! (word at a click), `selection_adapter.rs` (a held selection stays logical, never hit-tested
//! again in reflowed text), `state.rs` `TextViewMultiClickSelection` and `inline.rs`
//! `selection_for_multi_click` (a triple click takes the whole piece of text). gpui-kit's word
//! classes split Persian into letters, so its word bounds are not used.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, Bounds, CursorStyle, DispatchPhase, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, LayoutId, MouseMoveEvent, Pixels, Point, SharedString, StyledText, TextAlign, TextLayout,
    TextRun, Window, fill, point, px,
};

use crate::lines::Lines;

/// A place in the text: a segment, and a byte offset in its text. Positions sort in reading
/// order (by segment, then byte). A byte past a segment's end (`usize::MAX`, say) means its end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pos<K> {
    /// The segment.
    pub seg: K,
    /// The byte in its text.
    pub byte: usize,
}

/// A selection: where it started (`anchor`) and where it is now (`head`), in either order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection<K> {
    /// Where it started.
    pub anchor: Pos<K>,
    /// Where it ends now: the pointer's end of a drag.
    pub head: Pos<K>,
}

impl<K: Copy + Ord> Selection<K> {
    /// Nothing selected, at `at`.
    pub fn caret(at: Pos<K>) -> Self {
        Selection { anchor: at, head: at }
    }

    /// Its ends in reading order.
    pub fn ordered(&self) -> (Pos<K>, Pos<K>) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }

    /// It holds no text.
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// The bytes of `seg` (whose text is `text`) it covers, clamped to the text and to
    /// character boundaries (a streaming segment can be shorter for a moment); `None` when
    /// `seg` lies outside it. An empty range for a segment inside it with nothing selected
    /// there (an empty segment).
    pub fn range_in(&self, seg: &K, text: &str) -> Option<Range<usize>> {
        let (start, end) = self.ordered();
        if *seg < start.seg || *seg > end.seg {
            return None;
        }
        let lo = if *seg == start.seg { floor_boundary(text, start.byte) } else { 0 };
        let hi = if *seg == end.seg { floor_boundary(text, end.byte) } else { text.len() };
        Some(lo..hi.max(lo))
    }
}

/// `at` clamped to `text` and moved back to a character boundary.
fn floor_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// What a drag selects by, from the click count of the press that started it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Unit {
    /// Characters: a single click.
    #[default]
    Char,
    /// Whole words (or runs of spaces and punctuation): a double click.
    Word,
    /// Whole segments: a triple click.
    Paragraph,
}

impl Unit {
    /// The unit a press with `click_count` clicks selects by.
    pub fn from_click_count(click_count: usize) -> Unit {
        match click_count {
            0 | 1 => Unit::Char,
            2 => Unit::Word,
            _ => Unit::Paragraph,
        }
    }
}

/// The word (or run of spaces or punctuation) a double click at caret position `byte` takes:
/// [`crate::words::around`], the rule the editor and [`crate::input::Input`] use where no glyph
/// was hit. [`TextSelection::press_at`] knows the glyph and uses [`crate::words::around_glyph`].
pub fn word_at(text: &str, byte: usize) -> Range<usize> {
    crate::words::around(text, byte)
}

/// The selected text, in reading order: each segment's selected part, joined by
/// `separator(previous, next)` (loom: a line break between segments, a blank line between
/// messages). `segments` are the segments' keys and texts in reading order; those outside the
/// selection are skipped, so all of them may be passed. A segment in the middle with nothing
/// selected (an empty one) still counts, as an empty line; the first or last segment with text
/// but none of it selected (a press past a line's end, a drag ending at a segment's start)
/// does not.
///
/// A message with no segments adds nothing: the messages around it join with one separator.
/// To keep its place (a blank line more, as loom's copy did before), pass one empty segment
/// for it, keyed like a segment of it (`(message, 0)`): it is then an empty line between its
/// two separators.
pub fn selected_text<K, S>(
    selection: &Selection<K>,
    segments: impl IntoIterator<Item = (K, S)>,
    mut separator: impl FnMut(&K, &K) -> &'static str,
) -> String
where
    K: Copy + Ord,
    S: AsRef<str>,
{
    let mut out = String::new();
    let mut previous: Option<K> = None;
    let (start, end) = selection.ordered();
    for (seg, text) in segments {
        let text = text.as_ref();
        let Some(range) = selection.range_in(&seg, text) else { continue };
        // Nothing of an end segment's text selected; a whole empty segment at an end stays.
        if range.is_empty() && !text.is_empty() && (seg == start.seg || seg == end.seg) {
            continue;
        }
        if let Some(previous) = previous {
            out.push_str(separator(&previous, &seg));
        }
        out.push_str(&text[range]);
        previous = Some(seg);
    }
    out
}

/// A segment's links: their bytes in its text, and where each goes.
pub type Links = Vec<(Range<usize>, String)>;

/// A segment as painted this frame: its layout, text and links, for hit-testing and painting
/// its selection.
pub struct Painted {
    layout: TextLayout,
    align: TextAlign,
    text: SharedString,
    links: Links,
    /// Its rows as drawn, worked out the first time they are asked for.
    lines: OnceCell<Lines>,
}

impl std::fmt::Debug for Painted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Painted")
            .field("bounds", &self.bounds())
            .field("align", &self.align)
            .field("text_len", &self.text.len())
            .field("links", &self.links.len())
            .finish_non_exhaustive()
    }
}

impl Painted {
    /// Where it was drawn, in window coordinates.
    pub fn bounds(&self) -> Bounds<Pixels> {
        self.layout.bounds()
    }

    /// Its text.
    pub fn text(&self) -> &SharedString {
        &self.text
    }

    /// Its hard lines and rows as drawn, every line aligned as the element aligned them (not
    /// by its own direction: a code box draws a Persian comment at the left).
    fn lines(&self) -> &Lines {
        self.lines.get_or_init(|| {
            let layouts = self.layout.line_layouts();
            let width = self.bounds().size.width;
            let mut lines = Lines::new(&self.text, layouts.iter().map(|l| &**l), width, self.layout.line_height());
            for para in &mut lines.paras {
                para.align = self.align;
            }
            lines
        })
    }

    /// The selection quads for bytes `range`: one per visual piece on each row.
    pub fn highlight(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        let origin = self.bounds().origin;
        self.lines().spans(range.start, range.end).into_iter().map(|b| Bounds::new(b.origin + origin, b.size)).collect()
    }

    /// The caret position nearest to `p` (window coordinates, anywhere: clamped to the text);
    /// past a row broken inside a word, after its last letter (as the editor's).
    pub fn index_at(&self, p: Point<Pixels>) -> usize {
        let hit = self.lines().index_and_side_at(p - self.bounds().origin);
        // A truncated row's layout can index past its own text, into the ellipsis.
        floor_boundary(&self.text, hit.row_end.unwrap_or(hit.index))
    }

    /// The byte of the glyph under `p`, if `p` is on one (not the nearest caret position, which
    /// reaches past a line's ends).
    pub fn glyph_at(&self, p: Point<Pixels>) -> Option<usize> {
        self.lines().index_and_side_at(p - self.bounds().origin).glyph
    }

    /// Where the link drawn under `p` goes, if `p` is on one of its glyphs (as gpui-kit's text
    /// view tests it).
    pub fn link_at(&self, p: Point<Pixels>) -> Option<&str> {
        let at = self.glyph_at(p)?;
        self.links.iter().find(|(r, _)| r.contains(&at)).map(|(_, link)| link.as_str())
    }
}

/// A selection over segments, and what it needs to follow the pointer: the segments painted
/// this frame. Shared between the segments' elements and the host's listeners
/// ([`SharedSelection`]).
pub struct TextSelection<K> {
    selection: Option<Selection<K>>,
    dragging: bool,
    unit: Unit,
    /// The word or segment first clicked, which a word or segment drag keeps.
    unit_anchor: (Pos<K>, Pos<K>),
    painted: HashMap<K, Rc<Painted>>,
}

impl<K: std::fmt::Debug> std::fmt::Debug for TextSelection<K> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextSelection")
            .field("selection", &self.selection)
            .field("dragging", &self.dragging)
            .field("painted", &self.painted.len())
            .finish_non_exhaustive()
    }
}

impl<K: Default> Default for TextSelection<K> {
    fn default() -> Self {
        TextSelection {
            selection: None,
            dragging: false,
            unit: Unit::Char,
            unit_anchor: Default::default(),
            painted: HashMap::new(),
        }
    }
}

/// A [`TextSelection`] as the segments' elements and the host share it.
pub type SharedSelection<K> = Rc<RefCell<TextSelection<K>>>;

impl<K: Copy + Ord + Hash> TextSelection<K> {
    /// The selection, if any (it may be empty: a click).
    pub fn selection(&self) -> Option<Selection<K>> {
        self.selection
    }

    /// Sets the selection (a search match, "select all", or `None` for a click elsewhere), and
    /// ends any drag.
    pub fn set_selection(&mut self, selection: Option<Selection<K>>) {
        self.selection = selection;
        self.dragging = false;
    }

    /// A press started a drag that is not released yet.
    pub fn is_dragging(&self) -> bool {
        self.dragging
    }

    /// Forgets the segments painted last frame; call before this frame's segments paint (in
    /// the list's `render`), so a segment scrolled away is not hit-tested.
    pub fn begin_frame(&mut self) {
        self.painted.clear();
    }

    /// Segment `seg` as painted this frame, if it was.
    pub fn painted(&self, seg: &K) -> Option<&Painted> {
        self.painted.get(seg).map(|p| &**p)
    }

    /// The position under `p` (window coordinates): in the painted segment whose rows span
    /// `p`'s height (the nearest across, for side-by-side table cells), else the end of the
    /// nearest segment above, else the start of the first one. `None` when none is painted.
    pub fn hit(&self, p: Point<Pixels>) -> Option<Pos<K>> {
        let dx = |b: &Bounds<Pixels>| {
            if p.x < b.left() {
                b.left() - p.x
            } else if p.x > b.right() {
                p.x - b.right()
            } else {
                px(0.)
            }
        };
        let on_band = self
            .painted
            .iter()
            .map(|(k, s)| (k, s, s.bounds()))
            .filter(|(_, _, b)| p.y >= b.top() && p.y < b.bottom())
            .min_by(|a, b| f32::from(dx(&a.2)).total_cmp(&f32::from(dx(&b.2))).then(a.0.cmp(b.0)));
        if let Some((k, s, _)) = on_band {
            return Some(Pos { seg: *k, byte: s.index_at(p) });
        }
        let above = self.painted.iter().filter(|(_, s)| s.bounds().bottom() <= p.y).max_by(|a, b| {
            let (ba, bb) = (a.1.bounds().bottom(), b.1.bounds().bottom());
            f32::from(ba).total_cmp(&f32::from(bb)).then(a.0.cmp(b.0))
        });
        if let Some((k, s)) = above {
            return Some(Pos { seg: *k, byte: s.text.len() });
        }
        self.painted.keys().min().map(|k| Pos { seg: *k, byte: 0 })
    }

    /// Where the link under `p` goes, if `p` is on one of a painted link's glyphs.
    pub fn link_at(&self, p: Point<Pixels>) -> Option<String> {
        self.painted.values().filter(|s| s.bounds().contains(&p)).find_map(|s| s.link_at(p)).map(str::to_owned)
    }

    /// A press at `at` in a segment whose text is `text`, with `click_count` clicks: a caret,
    /// the word there, or the whole segment, and a drag by that unit begins. With `extend`
    /// (Shift) a single click moves the selection's head instead.
    pub fn press(&mut self, at: Pos<K>, text: &str, click_count: usize, extend: bool) {
        self.press_on(at, None, text, click_count, extend);
    }

    /// [`press`](Self::press), on the glyph starting at byte `glyph` when the pointer is on one.
    fn press_on(&mut self, at: Pos<K>, glyph: Option<usize>, text: &str, click_count: usize, extend: bool) {
        let unit = Unit::from_click_count(click_count);
        let selection = match (unit, self.selection) {
            (Unit::Char, Some(s)) if extend => Selection { head: at, ..s },
            (Unit::Char, _) => Selection::caret(at),
            (unit, _) => {
                let (lo, hi) = unit_around(unit, at, glyph, text);
                Selection { anchor: lo, head: hi }
            }
        };
        self.selection = Some(selection);
        self.dragging = true;
        self.unit = unit;
        self.unit_anchor = selection.ordered();
    }

    /// The drag reaches `at` in a segment whose text is `text`: the head moves there, by whole
    /// words or segments after a double or triple click, keeping the one first clicked. True
    /// if the selection changed. Nothing happens without a drag.
    pub fn drag(&mut self, at: Pos<K>, text: &str) -> bool {
        self.drag_on(at, None, text)
    }

    /// [`drag`](Self::drag), on the glyph starting at byte `glyph` when the pointer is on one.
    fn drag_on(&mut self, at: Pos<K>, glyph: Option<usize>, text: &str) -> bool {
        let Some(old) = self.selection.filter(|_| self.dragging) else { return false };
        let new = match self.unit {
            Unit::Char => Selection { head: at, ..old },
            unit => {
                let (under_start, under_end) = unit_around(unit, at, glyph, text);
                let (start, end) = self.unit_anchor;
                if under_start < start {
                    Selection { anchor: end, head: under_start }
                } else {
                    Selection { anchor: start, head: under_end.max(end) }
                }
            }
        };
        self.selection = Some(new);
        new != old
    }

    /// [`press`](Self::press) at the text under `p`; with no segment painted, the selection
    /// goes. True if a segment was hit.
    pub fn press_at(&mut self, p: Point<Pixels>, click_count: usize, extend: bool) -> bool {
        let Some(at) = self.hit(p) else {
            self.set_selection(None);
            return false;
        };
        let (text, glyph) = self.text_and_glyph(&at.seg, p);
        self.press_on(at, glyph, &text, click_count, extend);
        true
    }

    /// [`drag`](Self::drag) to the text under `p`. True if the selection changed.
    pub fn drag_at(&mut self, p: Point<Pixels>) -> bool {
        if !self.dragging {
            return false;
        }
        let Some(at) = self.hit(p) else { return false };
        let (text, glyph) = self.text_and_glyph(&at.seg, p);
        self.drag_on(at, glyph, &text)
    }

    /// Segment `seg`'s text and the glyph of it under `p`, if any.
    fn text_and_glyph(&self, seg: &K, p: Point<Pixels>) -> (SharedString, Option<usize>) {
        self.painted.get(seg).map(|s| (s.text.clone(), s.glyph_at(p))).unwrap_or_default()
    }

    /// Ends a drag without a release over the text (the button went up outside the window,
    /// or the window lost the pointer): the selection stays as it is.
    pub fn end_drag(&mut self) {
        self.dragging = false;
    }

    /// The press is released at `p` after `click_count` clicks: the drag ends. A single click
    /// that selected nothing, on a link's glyph, returns where the link goes, to follow it.
    ///
    /// The string is the segment's link as given, unchecked: it may come from a message or a
    /// note someone else wrote. Before opening it, check its scheme against the ones the host
    /// allows (`https`, `mailto`, …), never hand `file:`, `javascript:` or an unknown scheme
    /// to the system's opener (CWE-20).
    pub fn release(&mut self, p: Point<Pixels>, click_count: usize) -> Option<String> {
        self.dragging = false;
        let clicked = self.selection.is_some_and(|s| s.is_empty()) && click_count == 1;
        if clicked { self.link_at(p) } else { None }
    }
}

/// The word or segment around `at` (on the glyph at `glyph`, if known), as positions.
fn unit_around<K: Copy>(unit: Unit, at: Pos<K>, glyph: Option<usize>, text: &str) -> (Pos<K>, Pos<K>) {
    let range = match unit {
        Unit::Char => at.byte..at.byte,
        Unit::Word => crate::words::around_hit(text, at.byte, glyph),
        Unit::Paragraph => 0..text.len(),
    };
    (Pos { byte: range.start, ..at }, Pos { byte: range.end, ..at })
}

/// A segment's element: a `StyledText` that paints its part of the selection and registers
/// its laid-out text with the shared [`TextSelection`] as it paints. The pointer is an I-beam
/// over it and a hand over a link's glyphs. Screen readers read its text as runs (by
/// character, word and line).
pub struct SelectableText<K> {
    text: StyledText,
    string: SharedString,
    links: Links,
    key: K,
    shared: SharedSelection<K>,
    highlight: Hsla,
    /// Inline code: its bytes and background, drawn as rounded chips (as gpui-kit's text view
    /// does) rather than the run's flat, edge-to-edge background.
    chips: Vec<(Range<usize>, Hsla)>,
    /// This frame's layout, from `prepaint` on, and the window's scale factor then.
    painted: Option<(Rc<Painted>, f32)>,
}

impl<K: std::fmt::Debug> std::fmt::Debug for SelectableText<K> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SelectableText")
            .field("key", &self.key)
            .field("text_len", &self.string.len())
            .field("links", &self.links.len())
            .finish_non_exhaustive()
    }
}

impl<K: Copy + Ord + Hash + 'static> SelectableText<K> {
    /// Segment `key`'s element: `string` styled by `runs` (a run's background draws as a
    /// rounded chip), its `links`, its selection painted in `highlight`.
    pub fn new(string: SharedString, runs: Vec<TextRun>, links: Links, key: K, shared: SharedSelection<K>, highlight: Hsla) -> Self {
        let (mut chips, mut at) = (Vec::<(Range<usize>, Hsla)>::new(), 0);
        let runs = runs
            .into_iter()
            .map(|mut run| {
                if let Some(bg) = run.background_color.take() {
                    // A code span cut in script pieces (Persian inside it) stays one chip.
                    match chips.last_mut() {
                        Some((r, c)) if r.end == at && *c == bg => r.end = at + run.len,
                        _ => chips.push((at..at + run.len, bg)),
                    }
                }
                at += run.len;
                run
            })
            .collect::<Vec<_>>();
        SelectableText { text: StyledText::new(string.clone()).with_runs(runs), string, links, key, shared, highlight, chips, painted: None }
    }

    /// The selection's part in this segment as a screen reader takes it: (anchor, focus) bytes,
    /// pointing the way the selection was made; `None` where none of its text is selected
    /// (read-only text has no caret).
    fn a11y_selection(&self) -> Option<(usize, usize)> {
        a11y_part(self.shared.borrow().selection?, &self.key, &self.string)
    }
}

/// `selection`'s part in segment `key` (text `text`) as (anchor, focus) bytes, or `None` where
/// it selects none of its text.
fn a11y_part<K: Copy + Ord>(selection: Selection<K>, key: &K, text: &str) -> Option<(usize, usize)> {
    let range = selection.range_in(key, text).filter(|r| !r.is_empty())?;
    Some(if selection.head < selection.anchor { (range.end, range.start) } else { (range.start, range.end) })
}

impl<K: Copy + Ord + Hash + 'static> Element for SelectableText<K> {
    type RequestLayoutState = ();
    /// Its hitbox, for the pointer's shape.
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        // Needed to be in the accessibility tree; unique among its siblings, as keys are.
        let mut hasher = std::hash::DefaultHasher::new();
        self.key.hash(&mut hasher);
        Some(ElementId::Integer(hasher.finish()))
    }

    fn a11y_role(&self) -> Option<gpui::Role> {
        Some(gpui::Role::GenericContainer)
    }

    fn a11y_synthetic_children(&mut self, _: &mut Hitbox, builder: &mut gpui::A11ySubtreeBuilder) {
        let runs = crate::a11y::TextRuns::new(&self.string, self.a11y_selection());
        match &self.painted {
            Some((painted, scale)) => {
                let (bounds, origin) = (painted.lines().character_bounds(), painted.bounds().origin);
                runs.with_bounds(*scale, |range| {
                    let b = bounds(range);
                    Some(Bounds::new(origin + b.origin, b.size))
                })
                .push(builder);
            }
            None => runs.push(builder),
        }
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        self.text.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        self.text.prepaint(id, inspector_id, bounds, state, window, cx);
        let painted = Rc::new(Painted {
            layout: self.text.layout().clone(),
            align: window.text_style().text_align,
            text: self.string.clone(),
            links: self.links.clone(),
            lines: OnceCell::new(),
        });
        self.painted = Some((painted, window.scale_factor()));
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some((painted, _)) = self.painted.take() else { return };
        for (range, bg) in &self.chips {
            for quad in painted.highlight(range.clone()) {
                let chip = Bounds::from_corners(
                    point(quad.left() - px(2.), quad.top() + px(1.)),
                    point(quad.right() + px(2.), quad.bottom() - px(1.)),
                );
                window.paint_quad(fill(chip, *bg).corner_radii(px(4.)));
            }
        }
        let selected = self.shared.borrow().selection.and_then(|s| s.range_in(&self.key, &self.string));
        if let Some(range) = selected.filter(|r| !r.is_empty()) {
            for quad in painted.highlight(range) {
                window.paint_quad(fill(quad, self.highlight));
            }
        }
        let over_link = hitbox.is_hovered(window) && painted.link_at(window.mouse_position()).is_some();
        window.set_cursor_style(if over_link { CursorStyle::PointingHand } else { CursorStyle::IBeam }, hitbox);
        // Onto a link or off it: drawn again, so the pointer changes (only segments with links).
        if !painted.links.is_empty() {
            let probe = painted.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, _| {
                if phase == DispatchPhase::Bubble {
                    let on = probe.bounds().contains(&e.position) && probe.link_at(e.position).is_some();
                    if on != over_link {
                        window.refresh();
                    }
                }
            });
        }
        self.text.paint(id, inspector_id, bounds, state, &mut (), window, cx);
        self.shared.borrow_mut().painted.insert(self.key, painted);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Key = (usize, usize);

    fn pos(msg: usize, seg: usize, byte: usize) -> Pos<Key> {
        Pos { seg: (msg, seg), byte }
    }

    /// loom's joining: a line break between segments, a blank line between messages.
    fn loom_separator(a: &Key, b: &Key) -> &'static str {
        if a.0 == b.0 { "\n" } else { "\n\n" }
    }

    const MESSAGES: [&[&str]; 3] = [&["one two", "three"], &["سلام دنیا"], &["x", "", "yz"]];

    fn segments() -> impl Iterator<Item = (Key, &'static str)> {
        MESSAGES.iter().enumerate().flat_map(|(m, segs)| segs.iter().enumerate().map(move |(s, t)| ((m, s), *t)))
    }

    fn text_of(key: Key) -> &'static str {
        MESSAGES[key.0][key.1]
    }

    #[test]
    fn copies_in_reading_order_across_messages_dragged_either_way() {
        let up = Selection { anchor: pos(2, 2, 1), head: pos(0, 0, 4) };
        let want = "two\nthree\n\nسلام دنیا\n\nx\n\ny";
        assert_eq!(selected_text(&up, segments(), loom_separator), want);
        let down = Selection { anchor: up.head, head: up.anchor };
        assert_eq!(selected_text(&down, segments(), loom_separator), want);
        // Past a segment's end: its end.
        let to_end = Selection { anchor: pos(1, 0, "سلام ".len()), head: pos(1, usize::MAX, usize::MAX) };
        assert_eq!(selected_text(&to_end, segments(), loom_separator), "دنیا");
    }

    #[test]
    fn a_segment_range_is_clamped_to_its_text_and_characters() {
        let sel = Selection { anchor: pos(1, 1, 3), head: pos(3, 0, 2) };
        assert_eq!(sel.range_in(&(1, 0), "123456789"), None);
        assert_eq!(sel.range_in(&(1, 1), "123456789"), Some(3..9));
        assert_eq!(sel.range_in(&(2, 5), "123456789"), Some(0..9));
        assert_eq!(sel.range_in(&(3, 0), "123456789"), Some(0..2));
        assert_eq!(sel.range_in(&(3, 1), "123456789"), None);
        // A streaming segment shorter than the selection's byte, and a byte inside a letter.
        assert_eq!(sel.range_in(&(3, 0), "a"), Some(0..1));
        assert_eq!(sel.range_in(&(1, 1), "سلام"), Some(2..8));
        let mid = Selection { anchor: pos(0, 0, 1), head: pos(0, 0, 3) };
        assert_eq!(mid.range_in(&(0, 0), "سل"), Some(0..2));
    }

    #[test]
    fn double_click_takes_the_word_persian_or_english() {
        let t = "hello سلام دنیا!";
        let r = word_at(t, t.find("سلام").unwrap() + 2);
        assert_eq!(&t[r], "سلام");
        // On a word's last letter, the caret lands at its end: still the word.
        assert_eq!(&t[word_at(t, 5)], "hello");
        let zwnj = "می‌خواهم بروم";
        assert_eq!(&zwnj[word_at(zwnj, 2)], "می‌خواهم");
        assert_eq!(word_at("ab", 5), 0..2, "past the end: the last word");
        assert_eq!(word_at("", 0), 0..0);
    }

    #[test]
    fn a_word_end_before_punctuation_takes_the_word() {
        // The far half of the last letter puts the caret at the word's end, before the
        // punctuation (loom's report): the word, not the "." or "،".
        let t = "see foo.";
        assert_eq!(&t[word_at(t, t.find('.').unwrap())], "foo");
        let fa = "سلام loom، دنیا";
        assert_eq!(&fa[word_at(fa, fa.find('،').unwrap())], "loom");
        // A caret at a word's start, after punctuation, takes that word.
        let two = "a,b";
        assert_eq!(&two[word_at(two, 2)], "b");
    }

    #[test]
    fn an_empty_end_adds_no_separator_but_an_empty_middle_is_a_line() {
        let sep = |a: &(usize, usize), b: &(usize, usize)| if a.0 == b.0 { "\n" } else { "\n\n" };
        let segs = [((0, 0), "one"), ((1, 0), ""), ((2, 0), "three")];
        let at = |seg, byte| Pos { seg, byte };
        // Pressed past the end of "one", dragged into "three": "one" adds nothing, the empty
        // middle message keeps its line.
        let s = Selection { anchor: at((0, 0), 3), head: at((2, 0), 2) };
        assert_eq!(selected_text(&s, segs, sep), "\n\nth");
        let s = Selection { anchor: at((0, 0), usize::MAX), head: at((2, 0), 2) };
        assert_eq!(selected_text(&s, segs, sep), "\n\nth", "the empty middle is still a line");
        let only_ends = [((0, 0), "one"), ((1, 0), "two")];
        let s = Selection { anchor: at((0, 0), 3), head: at((1, 0), 2) };
        assert_eq!(selected_text(&s, only_ends, sep), "tw", "no separator before it");
        // A drag ending at byte 0 of a segment: no trailing separator.
        let s = Selection { anchor: at((0, 0), 1), head: at((1, 0), 0) };
        assert_eq!(selected_text(&s, only_ends, sep), "ne");
        // The same, dragged the other way.
        let s = Selection { anchor: at((1, 0), 0), head: at((0, 0), 1) };
        assert_eq!(selected_text(&s, only_ends, sep), "ne");
        // A whole empty segment at an end is a line: triple click on it, dragged on.
        let s = Selection { anchor: at((1, 0), 0), head: at((2, 0), 2) };
        assert_eq!(selected_text(&s, segs, sep), "\n\nth");
        // Anchor and head in one empty segment: nothing.
        let s = Selection { anchor: at((1, 0), 0), head: at((1, 0), 0) };
        assert_eq!(selected_text(&s, segs, sep), "");
    }

    #[test]
    fn an_empty_message_keeps_its_place_through_an_empty_segment() {
        let sep = |a: &(usize, usize), b: &(usize, usize)| if a.0 == b.0 { "\n" } else { "\n\n" };
        let at = |seg, byte| Pos { seg, byte };
        let s = Selection { anchor: at((0, 0), 0), head: at((2, 0), 1) };
        // Message 1 has no segments: skipped.
        let skipped = [((0, 0), "a"), ((2, 0), "b")];
        assert_eq!(selected_text(&s, skipped, sep), "a\n\nb");
        // The host passes one empty segment for it: its blank line stays (loom's old copy).
        let kept = [((0, 0), "a"), ((1, 0), ""), ((2, 0), "b")];
        assert_eq!(selected_text(&s, kept, sep), "a\n\n\n\nb");
    }

    #[test]
    fn end_drag_keeps_the_selection() {
        let mut sel = TextSelection::<Key>::default();
        sel.press(pos(0, 0, 0), text_of((0, 0)), 1, false);
        assert!(sel.drag(pos(0, 0, 3), text_of((0, 0))));
        sel.end_drag();
        assert!(!sel.is_dragging());
        assert_eq!(sel.selection().unwrap().ordered(), (pos(0, 0, 0), pos(0, 0, 3)));
        assert!(!sel.drag(pos(0, 0, 5), text_of((0, 0))), "no longer dragging");
    }

    #[test]
    fn a_word_drag_extends_by_whole_words_across_segments_both_ways() {
        let mut sel = TextSelection::<Key>::default();
        // Double click on "two" in (0, 0).
        sel.press(pos(0, 0, 5), text_of((0, 0)), 2, false);
        assert_eq!(sel.selection().unwrap().ordered(), (pos(0, 0, 4), pos(0, 0, 7)));
        // Dragged down into the Persian message: to the end of the word reached.
        assert!(sel.drag(pos(1, 0, 2), text_of((1, 0))));
        let s = sel.selection().unwrap();
        assert_eq!((s.anchor, s.head), (pos(0, 0, 4), pos(1, 0, "سلام".len())));
        assert_eq!(selected_text(&s, segments(), loom_separator), "two\nthree\n\nسلام");
        // Back above the first word: the word first clicked stays whole, the head goes to the
        // start of the word reached.
        sel.drag(pos(0, 0, 1), text_of((0, 0)));
        let s = sel.selection().unwrap();
        assert_eq!((s.anchor, s.head), (pos(0, 0, 7), pos(0, 0, 0)));
        assert_eq!(selected_text(&s, segments(), loom_separator), "one two");
        // The same place again: no change.
        assert!(!sel.drag(pos(0, 0, 1), text_of((0, 0))));
        sel.release(Point::default(), 2);
        assert!(!sel.is_dragging());
        assert!(!sel.drag(pos(2, 0, 0), "x"), "no drag after the release");
    }

    #[test]
    fn a_paragraph_drag_takes_whole_segments() {
        let mut sel = TextSelection::<Key>::default();
        sel.press(pos(1, 0, 3), text_of((1, 0)), 3, false);
        let s = sel.selection().unwrap();
        assert_eq!(selected_text(&s, segments(), loom_separator), "سلام دنیا");
        sel.drag(pos(0, 1, 1), text_of((0, 1)));
        let s = sel.selection().unwrap();
        assert_eq!(selected_text(&s, segments(), loom_separator), "three\n\nسلام دنیا");
        sel.drag(pos(2, 2, 0), text_of((2, 2)));
        let s = sel.selection().unwrap();
        assert_eq!(selected_text(&s, segments(), loom_separator), "سلام دنیا\n\nx\n\nyz");
    }

    #[test]
    fn a_click_drag_and_a_shift_click_move_the_head() {
        let mut sel = TextSelection::<Key>::default();
        sel.press(pos(0, 1, 2), text_of((0, 1)), 1, false);
        assert!(sel.selection().unwrap().is_empty());
        sel.drag(pos(0, 0, 4), text_of((0, 0)));
        let s = sel.selection().unwrap();
        assert_eq!(selected_text(&s, segments(), loom_separator), "two\nth");
        sel.release(Point::default(), 1);
        sel.press(pos(1, 0, "سلام".len()), text_of((1, 0)), 1, true);
        let s = sel.selection().unwrap();
        assert_eq!(s.anchor, pos(0, 1, 2));
        assert_eq!(selected_text(&s, segments(), loom_separator), "ree\n\nسلام");
        // A shift click with nothing selected yet: a caret.
        sel.set_selection(None);
        sel.press(pos(0, 0, 1), "one two", 1, true);
        assert!(sel.selection().unwrap().is_empty());
    }

    #[test]
    fn a_screen_reader_gets_each_segments_part_of_the_selection_its_way() {
        let part = |selection: Selection<Key>, key: Key| a11y_part(selection, &key, text_of(key));
        // Dragged up from "سلام|" to "one |two": the focus at each part's start.
        let up = Selection { anchor: pos(1, 0, "سلام".len()), head: pos(0, 0, 4) };
        assert_eq!(part(up, (0, 0)), Some((7, 4)));
        assert_eq!(part(up, (0, 1)), Some((5, 0)));
        assert_eq!(part(up, (1, 0)), Some(("سلام".len(), 0)));
        assert_eq!(part(up, (2, 0)), None);
        // Dragged down: the focus at each part's end.
        assert_eq!(part(Selection { anchor: up.head, head: up.anchor }, (0, 0)), Some((4, 7)));
        // A caret selects nothing a reader could take.
        assert_eq!(part(Selection::caret(pos(0, 0, 2)), (0, 0)), None);
    }
}

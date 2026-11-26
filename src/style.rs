//! Markdown styling for the source view, in GTK tags: the spans worked out by
//! `nevis_core::style` applied to the buffer, and Live Preview's hiding and drawing.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::time::Instant;

use gtk::{gdk, glib, pango, prelude::*};

use crate::devhooks;
use crate::paper::Paper;
use crate::theme;
use crate::render;
pub use nevis_core::style::*;
/// Larger documents stay plain: they would be re-parsed on every keystroke.
const MAX_STYLED_BYTES: usize = 512 * 1024;

/// A code block's colours: character ranges and what colour each is.
type Colours = Rc<Vec<(Range<usize>, gdk::RGBA)>>;

/// Keeps a buffer's Markdown styled as it is edited.
pub struct Styler {
    buffer: sourceview::Buffer,
    /// One tag per kind, in `ALL` order.
    tags: Vec<gtk::TextTag>,
    enabled: Cell<bool>,
    queued: Cell<bool>,
    /// Fenced code coloured as its language: colours by language and code (so a block is
    /// worked out again only when it changes), a tag per colour, and what was coloured last.
    colours: RefCell<HashMap<(String, String), Colours>>,
    colour_tags: RefCell<HashMap<String, gtk::TextTag>>,
    coloured: RefCell<Vec<(String, String)>>,
    /// With spell checking on: the tag spell checking skips, kept on code and Persian.
    unspelled: RefCell<Option<gtk::TextTag>>,
    /// Live Preview: the tag that hides markup, whether it is on, the text and spans styled
    /// last (what is hidden is worked out from them), the lines being edited when it was, and
    /// whether it waits (typing through an input method, dragging a selection).
    hide: gtk::TextTag,
    fence: gtk::TextTag,
    /// Live Preview draws on this view (dots, checkboxes, rules and titles over the text,
    /// quote bars and callout boxes behind it); the tag keeps the text under a drawing unseen.
    paper: RefCell<Option<Paper>>,
    clear: gtk::TextTag,
    live: Cell<bool>,
    styled: RefCell<Option<(String, Spans)>>,
    editing: Cell<Option<(usize, usize)>>,
    composing: Cell<bool>,
    dragging: Cell<bool>,
}

impl Styler {
    pub fn new(buffer: &sourceview::Buffer) -> Rc<Self> {
        let table = buffer.tag_table();
        let tags = ALL
            .iter()
            .map(|&kind| {
                let tag = tag_for(kind);
                table.add(&tag);
                tag
            })
            .collect();
        let hide = gtk::TextTag::builder().invisible(true).build();
        table.add(&hide);
        // A hidden fence's line, nearly no height: its block shows as just the code.
        let fence = gtk::TextTag::builder().size_points(1.0).pixels_above_lines(0).build();
        table.add(&fence);
        // Not quite 0: Pango takes an alpha of 0 as none given, and draws the text (or its
        // background) opaque. No background (a formula's code background would show round its
        // drawing).
        let unseen = gdk::RGBA::new(0.0, 0.0, 0.0, 0.001);
        let clear = gtk::TextTag::builder().foreground_rgba(&unseen).background_rgba(&unseen).build();
        table.add(&clear);
        let styler = Rc::new(Self {
            buffer: buffer.clone(),
            hide,
            fence,
            paper: RefCell::new(None),
            clear,
            live: Cell::new(false),
            styled: RefCell::new(None),
            editing: Cell::new(None),
            composing: Cell::new(false),
            dragging: Cell::new(false),
            tags,
            enabled: Cell::new(false),
            queued: Cell::new(false),
            colours: RefCell::new(HashMap::new()),
            colour_tags: RefCell::new(HashMap::new()),
            coloured: RefCell::new(Vec::new()),
            unspelled: RefCell::new(None),
        });
        let weak = Rc::downgrade(&styler);
        buffer.connect_changed(move |_| {
            if let Some(styler) = weak.upgrade() {
                styler.queue();
            }
        });
        styler
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.get()
    }

    /// Whether Live Preview is on for this text (Markdown, styled).
    pub fn is_live(&self) -> bool {
        self.live.get() && self.enabled.get()
    }

    /// Whether `line` is being edited: the cursor's, or one the selection touches.
    pub fn is_editing(&self, line: usize) -> bool {
        self.editing_lines().is_some_and(|(first, last)| (first..=last).contains(&line))
    }

    /// The span of one of `kinds` at character `offset`, as styled last.
    pub fn span_at(&self, kinds: &[Kind], offset: usize) -> Option<Range<usize>> {
        let styled = self.styled.borrow();
        let (_, spans) = styled.as_ref()?;
        kinds.iter().find_map(|&kind| {
            let ranges = spans.of(kind);
            let after = ranges.partition_point(|range| range.end <= offset);
            ranges.get(after).filter(|range| range.start <= offset).cloned()
        })
    }

    /// Live Preview on or off: markup hidden except where the cursor is.
    pub fn set_live(&self, on: bool) {
        self.live.set(on);
        self.mark_live();
        self.editing.set(None);
        self.update_panels();
        self.rehide();
    }

    /// Puts what hides drawn-over text above every other tag (focus mode fades the text with
    /// one made later).
    pub fn keep_hidden_on_top(&self) {
        self.clear.set_priority(self.buffer.tag_table().size() - 1);
    }

    /// The line numbers were shown or hidden: fences shrink only without them.
    pub fn numbers_changed(&self) {
        self.rehide();
    }

    /// Live Preview draws on `paper`, the view showing the buffer.
    pub fn draw_on(&self, paper: &Paper) {
        *self.paper.borrow_mut() = Some(paper.clone());
        self.mark_live();
    }

    /// Live Preview sets prose in the body font, code in the code font (see `apply_font`).
    fn mark_live(&self) {
        if let Some(paper) = self.paper.borrow().as_ref() {
            if self.is_live() {
                paper.add_css_class("nevis-live");
            } else {
                paper.remove_css_class("nevis-live");
            }
        }
    }

    /// The cursor or the selection moved: the lines shown as written may change.
    pub fn cursor_moved(&self) {
        if self.live.get() && self.editing_lines() != self.editing.get() {
            self.rehide();
        }
    }

    /// While text is composed through an input method, or a selection dragged, what is hidden
    /// stays as it is (text moving under the pointer or the composition would be a mess).
    pub fn set_composing(&self, on: bool) {
        self.composing.set(on);
        if !on {
            self.rehide();
        }
    }

    pub fn set_dragging(&self, on: bool) {
        self.dragging.set(on);
        if !on {
            self.rehide();
        }
    }

    /// The first and last lines of the selection, or the cursor's line.
    fn editing_lines(&self) -> Option<(usize, usize)> {
        let (start, end) = self.buffer.selection_bounds().unwrap_or_else(|| {
            let cursor = self.buffer.iter_at_mark(&self.buffer.get_insert());
            (cursor, cursor)
        });
        Some((start.line() as usize, end.line() as usize))
    }

    /// Hides the markup Live Preview hides now (`hidden`), changing only what differs.
    fn rehide(&self) {
        if self.composing.get() || self.dragging.get() {
            return;
        }
        let editing = self.editing_lines();
        self.editing.set(editing);
        // Beside line numbers a fence keeps its height: its number would sit on the next one's.
        let numbered = self.paper.borrow().as_ref().is_some_and(sourceview::prelude::ViewExt::shows_line_numbers);
        let (want, fences, marks, blocks, rows) = match (&*self.styled.borrow(), editing) {
            (Some((text, spans)), Some((first, last))) if self.live.get() && self.enabled.get() => {
                let (blocks, rows) = (blocks(text, spans, first..=last), pictures(text, spans, first..=last));
                // Each block's and picture's source, for the paper to draw it from.
                let bytes: Vec<usize> = if blocks.is_empty() && rows.is_empty() {
                    Vec::new()
                } else {
                    text.char_indices().map(|(i, _)| i).chain([text.len()]).collect()
                };
                let source = |range: &Range<usize>| text[bytes[range.start]..bytes[range.end]].to_owned();
                let blocks = blocks
                    .into_iter()
                    .map(|(range, block)| {
                        let text = source(&range);
                        (range, block, text)
                    })
                    .collect();
                let rows = rows.into_iter().map(|(line, pictures)| (line, pictures.iter().map(source).collect())).collect();
                let fences = if numbered { Vec::new() } else { fences(text, spans, first..=last) };
                (hidden(text, spans, first..=last), fences, drawn(text, spans, first..=last), blocks, rows)
            }
            _ => (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new()),
        };
        self.retag(&self.hide, &want);
        self.retag(&self.fence, &fences);
        // Under a drawing the text stays, unseen (a title's line is hidden instead).
        let under: Vec<Range<usize>> = marks.iter().map(|(range, _)| range.clone()).filter(|range| !range.is_empty()).collect();
        self.retag(&self.clear, &under);
        if let Some(paper) = &*self.paper.borrow() {
            paper.set_marks(marks);
            paper.set_blocks(blocks, rows);
        }
    }

    /// Puts `tag` on `want` (sorted character ranges) and nowhere else, changing only what
    /// differs.
    fn retag(&self, tag: &gtk::TextTag, want: &[Range<usize>]) {
        let have = tagged(&self.buffer, tag);
        for range in subtract(&have, want) {
            self.buffer.remove_tag(tag, &self.iter_at(range.start), &self.iter_at(range.end));
        }
        for range in subtract(want, &have) {
            self.buffer.apply_tag(tag, &self.iter_at(range.start), &self.iter_at(range.end));
        }
    }

    /// The panels for what was styled last: a box behind each code block, and in Live Preview,
    /// a bar beside each quote and a box behind each callout. Out in the margins, the text
    /// staying where it is.
    fn update_panels(&self) {
        let Some(paper) = self.paper.borrow().clone() else { return };
        let colors = theme::colors();
        let (panels, code, chips) = match &*self.styled.borrow() {
            Some((text, spans)) if self.enabled.get() => {
                let quotes = if self.live.get() { panels(text, spans) } else { Vec::new() };
                let mut code = spans.of(Kind::CodeBlock).to_vec();
                // In Live Preview a block's box holds its code, its fence lines outside it (with
                // their numbers, beside line numbers, instead of blank rows in the box).
                if self.live.get() {
                    let fences = fences(text, spans, usize::MAX..=usize::MAX);
                    for block in &mut code {
                        if let Some(open) = fences.iter().find(|fence| fence.start == block.start) {
                            block.start = open.end;
                        }
                        if let Some(close) = fences.iter().find(|fence| fence.start > block.start && fence.start <= block.end) {
                            block.end = close.start.saturating_sub(1);
                        }
                    }
                    code.retain(|block| block.start < block.end);
                }
                (quotes, code, chips(spans, &colors))
            }
            _ => (Vec::new(), Vec::new(), Vec::new()),
        };
        paper.set_chips(chips);
        let code = code.into_iter().map(|range| render::Panel {
            start: self.buffer.create_mark(None, &self.iter_at(range.start), true),
            end: self.buffer.create_mark(None, &self.iter_at(range.end), false),
            inset: -8,
            look: render::Look::Box(render::rgba(colors.code_background, 1.0)),
            rtl: false,
            fold: None,
        });
        let accent = colors.accent;
        let panels = panels
            .into_iter()
            .map(|(range, kind)| {
                let (start, end) = (self.iter_at(range.start), self.iter_at(range.end));
                let rtl = pango::find_base_dir(&self.buffer.text(&start, &end, true)) == pango::Direction::Rtl;
                render::Panel {
                    start: self.buffer.create_mark(None, &start, true),
                    end: self.buffer.create_mark(None, &end, false),
                    inset: -8,
                    look: match kind {
                        Some(kind) => render::Look::Box(render::rgba(render::callout_color(kind), 0.10)),
                        None => render::Look::Bar(render::rgba(accent, 0.7)),
                    },
                    rtl,
                    fold: None,
                }
            })
            .chain(code)
            .collect();
        paper.set_panels(panels);
    }

    /// Whether `iter` is inside a code block or the front matter, where text is taken as is.
    pub fn in_code(&self, iter: &gtk::TextIter) -> bool {
        ALL.iter()
            .zip(&self.tags)
            .any(|(kind, tag)| matches!(kind, Kind::CodeBlock | Kind::Frontmatter) && iter.has_tag(tag))
    }

    /// Takes the colours of the palette now in use.
    pub fn recolor(&self) {
        for (&kind, tag) in ALL.iter().zip(&self.tags) {
            let fresh = tag_for(kind);
            tag.set_foreground_rgba(fresh.is_foreground_set().then(|| fresh.foreground_rgba()).flatten().as_ref());
            tag.set_background_rgba(fresh.is_background_set().then(|| fresh.background_rgba()).flatten().as_ref());
            tag.set_paragraph_background_rgba(
                fresh.is_paragraph_background_set().then(|| fresh.paragraph_background_rgba()).flatten().as_ref(),
            );
            if fresh.is_family_set() {
                tag.set_family(fresh.family().as_deref());
            }
        }
        // Code takes the new scheme's colours, and so do the blocks Live Preview draws.
        self.uncolour();
        self.colours.borrow_mut().clear();
        if let Some(paper) = &*self.paper.borrow() {
            paper.forget_drawings();
        }
        if self.enabled.get() {
            self.restyle();
        }
    }

    /// Styles the buffer from now on (for Markdown files), or removes all styling.
    pub fn set_enabled(&self, on: bool) {
        self.enabled.set(on);
        self.mark_live();
        if on {
            self.restyle();
        } else {
            self.clear();
        }
    }

    /// Restyles once the current batch of edits is done, before the next redraw,
    /// so typed text never shows unstyled for a frame.
    fn queue(self: &Rc<Self>) {
        if !self.enabled.get() || self.queued.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_full(glib::Priority::HIGH_IDLE, move || {
            if let Some(styler) = weak.upgrade() {
                styler.queued.set(false);
                styler.restyle();
            }
            glib::ControlFlow::Break
        });
    }

    /// Brings the tags in line with a fresh parse, touching only what changed:
    /// re-tagging the whole text would make GTK lay all of it out again.
    fn restyle(&self) {
        let started = Instant::now();
        let text = self.buffer.text(&self.buffer.start_iter(), &self.buffer.end_iter(), true);
        if text.len() > MAX_STYLED_BYTES {
            return self.clear();
        }
        let wanted = spans(&text);
        for (kind, tag) in ALL.iter().zip(&self.tags) {
            self.retag(tag, wanted.of(*kind));
        }
        self.colour_code(wanted.fences());
        if let Some(tag) = self.unspelled.borrow().as_ref() {
            self.retag(tag, &unspelled(&text, &wanted));
        }
        *self.styled.borrow_mut() = Some((text.to_string(), wanted.clone()));
        self.update_panels();
        self.rehide();
        // (not in timing runs: the check below walks every tag of the buffer)
        if devhooks::active() && !devhooks::timing_run() {
            devhooks::lap(&format!("markdown styled in {:.1} ms", started.elapsed().as_secs_f64() * 1000.0));
            for (kind, tag) in ALL.iter().zip(&self.tags) {
                if tagged(&self.buffer, tag) != wanted.of(*kind) {
                    eprintln!("nevis: {kind:?} tags out of step with the text");
                }
            }
        }
    }

    /// Keeps `tag` on what spell checking should skip: code, addresses, and Persian (or any
    /// Arabic-script) words, which nevis has no dictionary for.
    pub fn skip_spelling(&self, tag: gtk::TextTag) {
        *self.unspelled.borrow_mut() = Some(tag);
        if self.is_enabled() {
            self.restyle();
        }
    }

    fn clear(&self) {
        let (start, end) = (self.buffer.start_iter(), self.buffer.end_iter());
        for tag in &self.tags {
            self.buffer.remove_tag(tag, &start, &end);
        }
        self.styled.borrow_mut().take();
        self.buffer.remove_tag(&self.hide, &start, &end);
        self.buffer.remove_tag(&self.fence, &start, &end);
        self.buffer.remove_tag(&self.clear, &start, &end);
        self.update_panels();
        if let Some(paper) = &*self.paper.borrow() {
            paper.set_marks(Vec::new());
        }
        self.uncolour();
    }

    /// Colours each fenced code block as its language, when any code changed since last time
    /// (moving text around doesn't count: tags move with it).
    fn colour_code(&self, fences: &[Fence]) {
        let codes: Vec<(String, String)> = fences
            .iter()
            .map(|fence| {
                let code = fence
                    .pieces
                    .iter()
                    .map(|p| self.buffer.text(&self.iter_at(p.start), &self.iter_at(p.end), true).to_string())
                    .collect();
                (fence.language.clone(), code)
            })
            .collect();
        if *self.coloured.borrow() == codes {
            return;
        }
        self.uncolour();
        let scheme = theme::scheme();
        let mut cache = self.colours.borrow_mut();
        cache.retain(|key, _| codes.contains(key));
        for (fence, key) in fences.iter().zip(&codes) {
            let colours = cache
                .entry(key.clone())
                .or_insert_with(|| Rc::new(render::code_colours(&key.0, &key.1, scheme.as_ref())))
                .clone();
            for (range, colour) in colours.iter() {
                let tag = self.colour_tag(colour);
                // The code is the pieces one after another; back to where each piece is.
                let mut before = 0;
                for piece in &fence.pieces {
                    let len = piece.end - piece.start;
                    let (from, to) = (range.start.max(before), range.end.min(before + len));
                    if from < to {
                        let at = |offset: usize| self.iter_at(piece.start + offset - before);
                        self.buffer.apply_tag(&tag, &at(from), &at(to));
                    }
                    before += len;
                }
            }
        }
        *self.coloured.borrow_mut() = codes;
    }

    fn colour_tag(&self, colour: &gdk::RGBA) -> gtk::TextTag {
        self.colour_tags
            .borrow_mut()
            .entry(colour.to_string())
            .or_insert_with(|| {
                let tag = gtk::TextTag::builder().foreground_rgba(colour).build();
                self.buffer.tag_table().add(&tag);
                tag
            })
            .clone()
    }

    /// Takes the code colours off, everywhere.
    fn uncolour(&self) {
        let (start, end) = (self.buffer.start_iter(), self.buffer.end_iter());
        for tag in self.colour_tags.borrow().values() {
            self.buffer.remove_tag(tag, &start, &end);
        }
        self.coloured.borrow_mut().clear();
    }

    fn iter_at(&self, offset: usize) -> gtk::TextIter {
        self.buffer.iter_at_offset(offset as i32)
    }
}

/// How each kind looks: Ayu Mirage colours, sizes for headings.
fn tag_for(kind: Kind) -> gtk::TextTag {
    let heading = |scale: f64| gtk::TextTag::builder().weight(650).scale(scale).foreground(theme::colors().heading.to_hex()).build();
    let tint = |color: crate::color::Rgb, alpha: f32| gdk::RGBA::new(color.r as f32, color.g as f32, color.b as f32, alpha);
    match kind {
        Kind::Highlight => gtk::TextTag::builder().background_rgba(&tint(theme::colors().changed, 0.32)).build(),
        // Their backgrounds are chips the view draws (see `update_panels`).
        Kind::Tag => gtk::TextTag::builder().foreground(theme::colors().accent.to_hex()).build(),
        Kind::Comment => gtk::TextTag::builder().foreground(theme::colors().dim.to_hex()).style(pango::Style::Italic).build(),
        Kind::Quote => gtk::TextTag::builder().foreground(theme::colors().quote.to_hex()).build(),
        // Its background is a panel the view draws (see `update_panels`): a paragraph background
        // leaves out blank lines, splitting a block in two.
        Kind::CodeBlock => gtk::TextTag::builder()
            .family(theme::fonts::mono())
            .foreground(theme::colors().code.to_hex())
            .direction(gtk::TextDirection::Ltr)
            .build(),
        Kind::Frontmatter | Kind::Html => gtk::TextTag::builder().family(theme::fonts::mono()).foreground(theme::colors().dim.to_hex()).build(),
        Kind::Url => gtk::TextTag::builder().foreground(theme::colors().dim.to_hex()).build(),
        Kind::Table => gtk::TextTag::builder().family(theme::fonts::mono()).build(),
        Kind::H1 => heading(1.6),
        Kind::H2 => heading(1.3),
        Kind::H3 => heading(1.12),
        Kind::H4 | Kind::H5 => heading(1.0),
        Kind::H6 => heading(0.9),
        Kind::Strong => gtk::TextTag::builder().weight(700).build(),
        Kind::Emphasis => gtk::TextTag::builder().style(pango::Style::Italic).build(),
        Kind::Strike => gtk::TextTag::builder().strikethrough(true).foreground(theme::colors().dim.to_hex()).build(),
        Kind::Code => gtk::TextTag::builder().family(theme::fonts::mono()).foreground(theme::colors().code.to_hex()).build(),
        Kind::LinkText => gtk::TextTag::builder().foreground(theme::colors().link.to_hex()).underline(pango::Underline::Single).build(),
        Kind::ListMarker => gtk::TextTag::builder().foreground(theme::colors().bullet.to_hex()).weight(700).build(),
        // In the code font: "[x]" as wide as "[ ]", so the box drawn over each sits alike.
        Kind::Task => gtk::TextTag::builder().family(theme::fonts::mono()).foreground(theme::colors().accent.to_hex()).weight(700).build(),
        Kind::Marker => gtk::TextTag::builder().foreground(theme::colors().marker.to_hex()).build(),
    }
}

/// The character ranges `tag` currently covers, in order.
fn tagged(buffer: &sourceview::Buffer, tag: &gtk::TextTag) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut iter = buffer.start_iter();
    let mut open = iter.has_tag(tag).then_some(0);
    while iter.forward_to_tag_toggle(Some(tag)) {
        let offset = iter.offset() as usize;
        match open.take() {
            Some(start) => ranges.push(start..offset),
            None => open = Some(offset),
        }
    }
    if let Some(start) = open {
        ranges.push(start..buffer.char_count() as usize);
    }
    ranges
}


/// The backgrounds behind inline code and #tags, as `Paper::set_chips` takes them.
fn chips(spans: &Spans, colors: &crate::palettes::Colors) -> Vec<(Range<usize>, gdk::RGBA)> {
    let code = render::rgba(colors.code_background, 1.0);
    let tag = render::rgba(colors.accent, 0.10);
    let mut chips: Vec<_> = spans
        .of(Kind::Code)
        .iter()
        .map(|range| (range.clone(), code))
        .chain(spans.of(Kind::Tag).iter().map(|range| (range.clone(), tag)))
        .collect();
    chips.sort_by_key(|(range, _)| range.start);
    chips
}

//! The rendered view of a Markdown note (Ctrl+E), as GTK nevis's reading view: Live Preview
//! with no line being edited, so all its markup hides and its blocks are drawn; read-only (a
//! checkbox still ticks), no caret, links followed by a plain click, a double-click goes to the
//! source there. The same text and scroll serve both views, so switching keeps the place. Under
//! the note, the notes linking to it (`rendered::Backlinks`). Side by side, a second editor
//! shows the rendered half (`mirror`), following the source's text and scroll.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
#[cfg(feature = "vault")]
use std::sync::Arc;

use gpui::{AppContext, Bounds, Context, Entity, MouseDownEvent, Pixels, Point, Task, Window, point, px};
use ropey::Rope;

use super::{Editor, Event, Paint};
use crate::blocks;
use crate::rendered;
use crate::vault::Linked;
#[cfg(feature = "vault")]
use crate::vault::Vault;
use nevis_core::links;
use nevis_core::style::Block;

#[derive(Default)]
pub struct Reading {
    /// The rendered view shows.
    pub on: bool,
    /// The rendered half of a side-by-side view: it follows another editor (`follow_text`) and
    /// is never edited itself; and the source's version it shows.
    pub mirror: bool,
    followed: u64,
    /// The file each link target names, as found (none: not there, or still looked for), and
    /// the targets to look for through the vault, in the background.
    found: RefCell<HashMap<String, Option<PathBuf>>>,
    to_find: RefCell<Vec<String>>,
    pub(super) finding: Option<Task<()>>,
    /// The notes linking here: the file they were looked for, as found and as drawn; where
    /// their names are on screen.
    linked_for: Option<PathBuf>,
    linked: Rc<Vec<Linked>>,
    linked_search: Option<Task<()>>,
    drawn: RefCell<Option<Rc<rendered::Backlinks>>>,
    names: Vec<(Bounds<Pixels>, PathBuf)>,
    /// The scroll last told of (`Event::Scrolled`).
    told: (usize, Pixels),
    /// When the view was last switched, until the switch is painted (timed for flow scripts).
    switched: Option<std::time::Instant>,
}

impl Reading {
    pub fn forget_drawing(&mut self) {
        *self.drawn.get_mut() = None;
    }
}

/// What a click in the rendered view opens.
pub(super) enum Target {
    /// A note linking here, listed under the note.
    Note(PathBuf),
    /// An embedded note, by its link as written.
    Embed(String),
}

impl Editor {
    /// The rendered view shows, not the source.
    pub fn is_reading(&self) -> bool {
        self.reading.on
    }

    /// The note is Markdown (by its extension; a new note is).
    pub fn is_markdown(&self) -> bool {
        self.markdown
    }

    /// The notes around this one, as the host knows them: what links and tags complete from,
    /// where pictures and embeds are found when they aren't beside the note, and the notes
    /// linking here. `None` turns all of that off (links still emit `Event::Link`).
    #[cfg(feature = "vault")]
    pub fn set_vault(&mut self, vault: Option<Arc<dyn Vault>>, cx: &mut Context<Self>) {
        let same = match (&vault, &self.vault) {
            (Some(new), Some(old)) => Arc::ptr_eq(new, old),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.vault = vault;
        // What the last vault was still asked is dropped with its tasks.
        (self.reading.finding, self.reading.linked_search) = (None, None);
        self.reading.to_find.get_mut().clear();
        self.reading.found.get_mut().clear();
        self.reading.linked_for = None;
        self.reading.linked = Rc::default();
        *self.reading.drawn.get_mut() = None;
        self.drawings.get_mut().clear();
        self.heights.forget_all();
        self.forget_listing();
        cx.notify();
    }

    /// Markup hides away from the lines being edited: in Live Preview, and always when rendered.
    pub(super) fn hides(&self) -> bool {
        self.live || self.reading.on
    }

    /// Line numbers show: as set, but never beside the rendered view.
    pub(super) fn numbered(&self) -> bool {
        self.line_numbers && !self.reading.on
    }

    /// A note with `text` opens rendered: a Markdown file with something in it, unless the
    /// options say otherwise (as GTK nevis).
    pub(super) fn opens_rendered(&self, text: &str) -> bool {
        cfg!(feature = "preview")
            && self.markdown
            && self.disk.is_some()
            && !text.is_empty()
            && self.options.open_rendered()
    }

    /// Shows the rendered view (`on`) or the source. Both show the same paragraph at the top;
    /// leaving the rendered view, a caret scrolled out of sight comes to the top line in view.
    /// Without the `preview` feature the source always shows.
    pub fn set_reading(&mut self, on: bool, cx: &mut Context<Self>) {
        if on == self.reading.on || (on && !(self.markdown && cfg!(feature = "preview"))) || self.reading.mirror {
            return;
        }
        if !on {
            let view_top = self.shown.iter().find(|s| s.line == self.top_line).map(|s| s.top + self.top_offset);
            let in_view = self
                .shown
                .iter()
                .filter(|s| s.line >= self.top_line && view_top.is_some_and(|top| s.top < top + self.view_height))
                .map(|s| s.line);
            let shown = in_view.clone().min().unwrap_or(0)..in_view.max().map_or(0, |last| last + 1);
            let caret = self.rope.byte_to_line(self.cursor());
            if let Some(line) = rendered::caret_line_on_leaving(caret, shown, self.top_offset > px(0.)) {
                self.place(self.line_start(line), false);
            }
            self.reveal = false;
        }
        self.end_composition();
        self.reading.switched = Some(std::time::Instant::now());
        self.reading.on = on;
        // The notes linking here are looked for each time it shows, as GTK nevis does.
        self.reading.linked_for = None;
        if !self.live {
            // Parsed with its markup shown: parsed again to hide it, or to show it again.
            (self.styled, self.parsing) = (None, None);
        }
        self.heights.forget_all();
        self.hand = false;
        cx.notify();
    }

    /// In the rendered view, ↑ ↓ and Page Up/Down scroll (by `rows` rows, up when less than
    /// 0), as in GTK nevis's, which has no caret to move: true if so.
    pub(super) fn read_scroll(&mut self, rows: f32, cx: &mut Context<Self>) -> bool {
        if self.reading.on {
            self.pending_scroll += px(self.font_size * self.theme.line_height) * rows;
            cx.notify();
        }
        self.reading.on
    }

    /// Timing builds (the `bench` feature) tell how long a switch took to paint.
    pub(super) fn switch_painted(&mut self) {
        if let Some(started) = self.reading.switched.take()
            && cfg!(feature = "bench")
        {
            let ms = started.elapsed().as_secs_f64() * 1000.;
            eprintln!("libnevis: switched to the {} in {ms:.1} ms", if self.reading.on { "rendered view" } else { "source" });
        }
    }

    /// The text a copy takes: in the rendered view, as it reads (the markup left out).
    pub(super) fn copied_text(&self) -> String {
        let styled = self.styled.as_ref().filter(|s| s.version == self.version);
        let (true, Some(styled)) = (self.reading.on, styled) else {
            return self.selected_text();
        };
        let (from, to) = (self.rope.byte_to_char(self.sel.start), self.rope.byte_to_char(self.sel.end));
        let mut out = String::new();
        let mut at = from;
        for hidden in styled.hidden_in(from..to) {
            out.extend(self.rope.slice(at..hidden.start).chars());
            at = hidden.end;
        }
        out.extend(self.rope.slice(at..to).chars());
        out
    }

    /// The file a link's `target` names (decoded, as `links::split` gives it): beside the note
    /// at once, else through the vault in the background (`look_up`); none until it is found.
    pub(super) fn find(&self, target: &str) -> Option<PathBuf> {
        if let Some(found) = self.reading.found.borrow().get(target) {
            return found.clone();
        }
        let beside = self.folder().join(target);
        let found = beside.is_file().then_some(beside);
        if found.is_none() && self.vault.is_some() && !links::has_scheme(target) && !target.is_empty() {
            self.reading.to_find.borrow_mut().push(target.to_owned());
        }
        self.reading.found.borrow_mut().insert(target.to_owned(), found.clone());
        found
    }

    /// Looks for the targets `find` didn't find beside the note, through the vault (off the UI
    /// thread); what it finds is drawn.
    pub(super) fn look_up(&mut self, cx: &mut Context<Self>) {
        if self.reading.finding.is_some() || self.reading.to_find.get_mut().is_empty() {
            return;
        }
        let Some(vault) = self.vault.clone() else { return };
        let targets = std::mem::take(self.reading.to_find.get_mut());
        let note = self.path.clone();
        self.reading.finding = Some(cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn({
                    let note = note.clone();
                    async move {
                        let from = (!note.as_os_str().is_empty()).then_some(note.as_path());
                        let find = |target: String| {
                            let found = vault.resolve(&target, from);
                            (target, found)
                        };
                        targets.into_iter().map(find).collect::<Vec<_>>()
                    }
                })
                .await;
            // Fails only when the editor is gone.
            this.update(cx, |editor, cx| {
                editor.reading.finding = None;
                // Another note came meanwhile: its own targets are looked for.
                if editor.path != note {
                    return cx.notify();
                }
                if found.iter().any(|(_, path)| path.is_some()) {
                    editor.drawings.get_mut().clear();
                    editor.heights.forget_all();
                }
                editor.reading.found.get_mut().extend(found);
                cx.notify();
            })
            .ok();
        }));
    }

    /// Another note shows in this editor: what was found for the last one goes.
    pub(super) fn reading_reset(&mut self, text: &str) {
        self.reading.found.get_mut().clear();
        self.reading.to_find.get_mut().clear();
        self.reading.linked_for = None;
        self.reading.linked = Rc::default();
        *self.reading.drawn.get_mut() = None;
        self.reading.on = self.opens_rendered(text);
    }

    /// The notes linking here, looked for in the vault in the background once the rendered view
    /// shows.
    fn search_backlinks(&mut self, cx: &mut Context<Self>) {
        let Some(vault) = self.vault.clone() else { return };
        if self.path.as_os_str().is_empty() || self.reading.linked_for.as_ref() == Some(&self.path) {
            return;
        }
        self.reading.linked_for = Some(self.path.clone());
        let (note, text) = (self.path.clone(), self.rope.to_string());
        self.reading.linked_search = Some(cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn({
                    let note = note.clone();
                    async move { vault.backlinks(&note, &text) }
                })
                .await;
            // Fails only when the editor is gone.
            this.update(cx, |editor, cx| {
                if editor.path != note {
                    return;
                }
                editor.reading.linked = Rc::new(found);
                *editor.reading.drawn.get_mut() = None;
                let last = editor.heights.len().saturating_sub(1);
                editor.heights.forget(last..last + 1);
                cx.notify();
            })
            .ok();
        }));
    }

    /// The notes linking here as drawn `width` wide (none when there are none).
    pub(super) fn backlinks_drawing(&self, width: Pixels, window: &Window) -> Option<Rc<rendered::Backlinks>> {
        if self.reading.linked.is_empty() {
            return None;
        }
        if let Some(drawn) = self.reading.drawn.borrow().as_ref().filter(|d| d.width == width) {
            return Some(drawn.clone());
        }
        let drawn = Rc::new(rendered::Backlinks::new(&self.reading.linked, width, px(self.font_size), &self.theme, window));
        *self.reading.drawn.borrow_mut() = Some(drawn.clone());
        Some(drawn)
    }

    /// Under the rendered note's last line (when it is in view), the notes linking to it.
    pub(super) fn under_note(&mut self, width: Pixels, over: &mut Vec<Paint>, window: &Window, cx: &mut Context<Self>) {
        if self.scrolled() != self.reading.told {
            self.reading.told = self.scrolled();
            cx.emit(Event::Scrolled);
        }
        self.reading.names.clear();
        if !self.reading.on {
            return;
        }
        self.search_backlinks(cx);
        let n = self.rope.len_lines();
        let Some(bottom) = self.shown.last().filter(|s| s.line + 1 == n).map(|s| s.top + s.height) else {
            return;
        };
        let Some(drawn) = self.backlinks_drawing(width, window) else { return };
        let (paints, names) = drawn.paint(point(self.text_left, bottom - drawn.height), &self.theme);
        over.extend(paints);
        self.reading.names = names;
    }

    /// What a click at `p` in the rendered view opens: a note listed under it, or an embedded
    /// note (its whole box).
    pub(super) fn read_target_at(&self, p: Point<Pixels>) -> Option<Target> {
        if !self.reading.on {
            return None;
        }
        if let Some((_, path)) = self.reading.names.iter().find(|(bounds, _)| bounds.contains(&p)) {
            return Some(Target::Note(path.clone()));
        }
        let shown = self.laid_out().iter().find(|s| s.drawn && p.y >= s.top && p.y < s.top + s.height)?;
        let (range, block) = self.styled.as_ref()?.block_at(self.rope.byte_to_char(shown.start))?;
        if *block != Block::Embed {
            return None;
        }
        let end = range.end.min(self.rope.len_chars());
        let source = self.rope.slice(range.start.min(end)..end).to_string();
        blocks::embed_url(&source).filter(|url| !links::has_scheme(url)).map(Target::Embed)
    }

    /// Whether the pointer pressed in the rendered view is on something it handles: true if so
    /// (done). A double-click goes to the source there; a click on a note opens it.
    pub(super) fn read_click(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) -> bool {
        if e.click_count == 2 {
            // Not laid out since an edit: the click waits for the next frame.
            let Some(at) = self.index_at(e.position) else { return true };
            if self.reading.mirror {
                cx.emit(Event::EditAt(at));
            } else {
                self.set_reading(false, cx);
                self.place(at, false);
                self.reveal = false;
            }
            return true;
        }
        if e.click_count != 1 || e.modifiers.shift || e.modifiers.alt {
            return false;
        }
        let new_tab = e.modifiers.control;
        match self.read_target_at(e.position) {
            Some(Target::Note(path)) => cx.emit(Event::Open { path, new_tab }),
            Some(Target::Embed(url)) => {
                let target = links::split(&url);
                cx.emit(Event::Link { target: target.path, heading: target.heading, new_tab });
            }
            None => return false,
        }
        true
    }

    /// The rendered half of a side by side view of this note, at the same place.
    pub fn new_mirror(&self, window: &mut Window, cx: &mut Context<Self>) -> Entity<Editor> {
        let (path, text, disk, options) = (self.path.clone(), self.rope.to_string(), self.disk, self.options.clone());
        let style = self.theme.clone();
        let (version, top, vault) = (self.version, (self.top_line, self.top_offset), self.vault.clone());
        cx.new(|cx| {
            let mut mirror = Editor::new(path, &text, disk, style, options, window, cx);
            // The source follows the file; this follows the source.
            mirror._watch = None;
            // Without the `preview` feature, a second source that follows this one.
            mirror.reading.on = cfg!(feature = "preview");
            mirror.reading.mirror = true;
            mirror.reading.followed = version;
            mirror.vault = vault;
            (mirror.top_line, mirror.top_offset) = top;
            mirror
        })
    }

    /// The rendered half of a side-by-side view: takes on the source's `text` (its `version`),
    /// changing only what changed, so the styling moves along as it does in the source.
    pub fn follow_text(&mut self, text: &Rope, version: u64, cx: &mut Context<Self>) {
        if version == self.reading.followed {
            return;
        }
        self.reading.followed = version;
        let (start, old_end, new_end) = changed(&self.rope, text);
        let (from, to) = (self.rope.char_to_byte(start), self.rope.char_to_byte(old_end));
        let new = text.slice(start..new_end).to_string();
        self.replace(from..to, &new);
        self.reveal = false;
        cx.notify();
    }

    /// The source's text version and its rope (cheap to clone): what `follow_text` takes.
    pub fn text_now(&self) -> (Rope, u64) {
        (self.rope.clone(), self.version)
    }

    /// Where the view is scrolled to: the paragraph at the top and how far into it.
    pub fn scrolled(&self) -> (usize, Pixels) {
        (self.top_line, self.top_offset)
    }

    /// Scrolled as the source is (the same paragraph at the top).
    pub fn scroll_to(&mut self, (line, offset): (usize, Pixels), cx: &mut Context<Self>) {
        (self.top_line, self.top_offset) = (line.min(self.rope.len_lines() - 1), offset);
        cx.notify();
    }

    /// The source to edit at byte `at` (a double-click in its rendered half), shown.
    pub fn edit_at(&mut self, at: usize, cx: &mut Context<Self>) {
        self.move_to(at, cx);
    }

    /// Ticks the checkbox at `task` (its "[ ]"'s bytes) clicked in the rendered half, if this
    /// text is still the one it showed (`version`).
    pub fn tick_from_mirror(&mut self, task: std::ops::Range<usize>, version: u64, window: &mut Window, cx: &mut Context<Self>) {
        if version == self.version && self.rope.get_byte_slice(task.clone()).is_some() {
            self.toggle_task(task, window, cx);
        }
    }

    /// The source's version the rendered half shows.
    pub fn followed(&self) -> u64 {
        self.reading.followed
    }
}

/// What changed from `old` to `new`, in characters: where the change starts and where it ends
/// in each (the text before and after it is the same in both).
fn changed(old: &Rope, new: &Rope) -> (usize, usize, usize) {
    let start = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).count();
    let most = (old.len_chars() - start).min(new.len_chars() - start);
    let end = old
        .chars_at(old.len_chars())
        .reversed()
        .zip(new.chars_at(new.len_chars()).reversed())
        .take(most)
        .take_while(|(a, b)| a == b)
        .count();
    (start, old.len_chars() - end, new.len_chars() - end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rendered_half_takes_only_what_changed() {
        let change = |old: &str, new: &str| changed(&Rope::from_str(old), &Rope::from_str(new));
        assert_eq!(change("abc", "abc"), (3, 3, 3));
        assert_eq!(change("abc", "abXc"), (2, 2, 3));
        assert_eq!(change("abc", "ac"), (1, 2, 1));
        assert_eq!(change("سلام دنیا", "سلام، دنیا"), (4, 4, 5));
        // A repeated letter is not counted twice.
        assert_eq!(change("aa", "aaa"), (2, 2, 3));
        assert_eq!(change("", "new"), (0, 0, 3));
    }
}

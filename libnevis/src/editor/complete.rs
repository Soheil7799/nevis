//! Completion while typing a Markdown note, as GTK nevis's `src/complete.rs` (what fits comes
//! from `nevis_core::complete`): `[[` offers the vault's notes, files and aliases (and today's,
//! tomorrow's and yesterday's daily notes), `[[Note#` that note's headings, `#` the vault's
//! tags, `> [!` the callout types. ↑ and ↓ choose, Enter or Tab puts it in, Esc closes it until
//! something else is typed, a click puts in that row. Drawn under the caret.
//!
//! The vault's files and notes are read in the background each time a completion starts; the
//! last reading is used meanwhile.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    AppContext, Context, KeyBinding, MouseButton, Task, Window, actions, anchored, deferred, div, point,
    prelude::*, px,
};
use nevis_core::complete::{self as offers, Context as Typed, Offer};
use nevis_core::vault::{self, Note};
use nevis_core::{daily, links, listing, outline};

use super::Editor;
use crate::theme::hsla;

actions!(
    complete,
    [
        /// The completion row above.
        CompleteUp,
        /// The completion row below.
        CompleteDown,
        /// Puts the chosen completion in.
        CompleteAccept,
        /// Closes the completion until something else is typed.
        CompleteDismiss,
    ]
);

/// Bound after the editor's keys: while the list shows, these win over the caret's moves.
pub fn bind_keys(cx: &mut gpui::App) {
    let shown = Some("Complete");
    cx.bind_keys([
        KeyBinding::new("up", CompleteUp, shown),
        KeyBinding::new("down", CompleteDown, shown),
        KeyBinding::new("enter", CompleteAccept, shown),
        KeyBinding::new("tab", CompleteAccept, shown),
        KeyBinding::new("escape", CompleteDismiss, shown),
    ]);
}

/// The vault as last read: its files (relative to it), its notes, and the daily notes'
/// paths for "today", "tomorrow" and "yesterday".
struct Vault {
    root: PathBuf,
    files: Vec<String>,
    notes: Vec<Note>,
    days: Vec<(&'static str, String)>,
}

#[derive(Default)]
pub struct CompleteState {
    offers: Vec<Offer>,
    chosen: usize,
    /// Where the text a choice replaces starts (a byte of the note).
    start: usize,
    /// The text's version and the caret looked at last.
    seen: Option<(u64, usize)>,
    /// Where the completion closed with Esc started: it stays closed there.
    dismissed: Option<usize>,
    /// Something was being completed at the last look.
    active: bool,
    vault: Option<Arc<Vault>>,
    _reading: Option<Task<()>>,
}

/// The byte where the last `chars` characters of `text` start.
fn chars_back(text: &str, chars: usize) -> usize {
    text.char_indices().map(|(i, _)| i).chain([text.len()]).rev().nth(chars).unwrap_or(0)
}

impl Editor {
    /// What is being typed at the caret, and where it starts; `None` when nothing completes.
    fn completing(&self) -> Option<(Typed, usize)> {
        if !self.markdown || !self.sel.is_empty() || self.marked.is_some() {
            return None;
        }
        let caret = self.cursor();
        let line_start = self.line_start(self.rope.byte_to_line(caret));
        let before = self.rope.byte_slice(line_start..caret).to_string();
        let (typed, back) = offers::context(&before)?;
        let start = line_start + chars_back(&before, back);
        (self.complete.dismissed != Some(start)).then_some((typed, start))
    }

    /// Looks again at what is typed, once the text or the caret moved.
    fn look_for_completion(&mut self, cx: &mut Context<Self>) {
        let key = (self.version, self.cursor());
        if self.complete.seen == Some(key) {
            return;
        }
        self.complete.seen = Some(key);
        let Some((typed, start)) = self.completing() else {
            self.complete.offers.clear();
            self.complete.active = false;
            return;
        };
        if !self.complete.active {
            self.complete.active = true;
            self.read_vault(cx);
        }
        self.complete.start = start;
        self.complete.offers = self.offers_for(&typed);
        self.complete.chosen = 0;
    }

    /// The note's folder relative to the vault, which is the one with `.obsidian` above it or
    /// the window's folder.
    pub(super) fn vault_root(&self) -> Option<PathBuf> {
        let folder = if self.path.as_os_str().is_empty() { self.window_folder.clone()? } else { self.folder().to_owned() };
        // shortcut: libnevis 06, completion reads the vault from disk; the host is to supply a `Vault`.
        Some(vault::root_of(&folder, self.window_folder.as_deref()))
    }

    fn read_vault(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.vault_root() else { return };
        self.complete._reading = Some(cx.spawn(async move |this, cx| {
            let vault = cx
                .background_spawn(async move {
                    let files = vault::files_in(&root);
                    let notes: Vec<String> = files.iter().filter(|p| listing::is_note(p)).cloned().collect();
                    let notes = vault::read_notes(&root, &notes);
                    let settings = std::fs::read_to_string(root.join(".obsidian/daily-notes.json")).ok();
                    let days = [("today", 0), ("tomorrow", 1), ("yesterday", -1)]
                        .map(|(word, days)| (word, daily::path(crate::clock::today(days), settings.as_deref(), &[])))
                        .to_vec();
                    Vault { root, files, notes, days }
                })
                .await;
            this.update(cx, |editor, cx| {
                editor.complete.vault = Some(Arc::new(vault));
                editor.complete.seen = None;
                cx.notify();
            })
            .ok();
        }));
    }

    /// What fits `typed`, best first.
    fn offers_for(&self, typed: &Typed) -> Vec<Offer> {
        let vault = self.complete.vault.as_ref().filter(|v| Some(&v.root) == self.vault_root().as_ref());
        match typed {
            Typed::Link(query) => vault.map_or_else(Vec::new, |v| offers::links(query, &v.files, &v.notes, &v.days)),
            Typed::Tag(query) => vault.map_or_else(Vec::new, |v| offers::tags(query, &v.notes)),
            Typed::Callout(query) => offers::callouts(query),
            Typed::Heading(note, query) => {
                let text = if note.is_empty() {
                    Some(self.rope.to_string())
                } else {
                    vault.and_then(|v| {
                        let from = self.folder().strip_prefix(&v.root).ok()?.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
                        let found = vault::resolve(&links::split(note).path, &from, &v.files)?;
                        std::fs::read_to_string(v.root.join(found)).ok()
                    })
                };
                let headings: Vec<String> = text.map(|t| outline::headings(&t).into_iter().map(|h| h.text).collect()).unwrap_or_default();
                offers::headings(query, &headings)
            }
        }
    }

    fn step_completion(&mut self, down: bool, cx: &mut Context<Self>) {
        let n = self.complete.offers.len();
        if n > 0 {
            self.complete.chosen = if down { (self.complete.chosen + 1) % n } else { (self.complete.chosen + n - 1) % n };
            cx.notify();
        }
    }

    /// Puts row `ix` in place of what was typed for it: a link closed with "]]".
    fn accept_completion(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(offer), Some((typed, start))) = (self.complete.offers.get(ix).cloned(), self.completing()) else { return };
        let caret = self.cursor();
        let closed = self.rope.chars_at(self.rope.byte_to_char(caret)).take(2).eq("]]".chars());
        let link = matches!(typed, Typed::Link(_) | Typed::Heading(..));
        let text = if link && !closed { format!("{}]]", offer.text) } else { offer.text };
        self.history.seal();
        self.edit(start..caret, &text, false, window, cx);
        self.history.seal();
        if link && closed {
            self.move_to(self.cursor() + 2, cx);
        }
        self.complete.offers.clear();
    }

    fn dismiss_completion(&mut self, cx: &mut Context<Self>) {
        if let Some((_, start)) = self.completing() {
            self.complete.dismissed = Some(start);
        }
        self.complete.offers.clear();
        cx.notify();
    }

    /// The note with the completion list under the caret, while something fits what is typed.
    pub(super) fn with_completion(&mut self, note: gpui::Stateful<gpui::Div>, window: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        self.look_for_completion(cx);
        let caret = self.caret_point(self.cursor());
        let (Some((at, height)), false) = (caret, self.complete.offers.is_empty()) else { return note };
        if !self.focus.is_focused(window) {
            return note;
        }
        let c = &self.theme.colors;
        let (muted, body) = (crate::theme::muted(c), self.theme.body.clone());
        let rows = self.complete.offers.iter().enumerate().map(|(ix, offer)| {
            let chosen = ix == self.complete.chosen;
            let spoken = if offer.hint.is_empty() { offer.label.clone() } else { format!("{}, {}", offer.label, offer.hint) };
            div()
                .id(("complete", ix))
                .role(gpui::Role::ListBoxOption)
                .aria_label(spoken)
                .aria_selected(chosen)
                .flex()
                .gap(px(10.))
                .px_3()
                .py_1()
                .rounded_sm()
                .cursor_pointer()
                .text_color(hsla(c.text))
                .hover(|s| s.bg(hsla(c.selection)))
                .when(chosen, |s| s.bg(hsla(c.selection)))
                .child(div().truncate().child(crate::fonts::text(offer.label.clone(), hsla(c.text), None, &body)))
                .when(!offer.hint.is_empty(), |d| {
                    d.child(div().flex_none().truncate().child(crate::fonts::text(offer.hint.clone(), muted, None, &body)))
                })
                .on_click(cx.listener(move |e, _, w, cx| e.accept_completion(ix, w, cx)))
        });
        let list = div()
            .id("completion")
            .role(gpui::Role::ListBox)
            .aria_label("Completions")
            .flex()
            .flex_col()
            .w(px(320.))
            .p_1()
            .bg(hsla(c.surface))
            .border_1()
            .border_color(hsla(c.border))
            .rounded_md()
            .shadow_md()
            .text_size(px(14.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(rows);
        note.key_context("Editor Complete")
            .on_action(cx.listener(|e, _: &CompleteUp, _, cx| e.step_completion(false, cx)))
            .on_action(cx.listener(|e, _: &CompleteDown, _, cx| e.step_completion(true, cx)))
            .on_action(cx.listener(|e, _: &CompleteAccept, w, cx| e.accept_completion(e.complete.chosen, w, cx)))
            .on_action(cx.listener(|e, _: &CompleteDismiss, _, cx| e.dismiss_completion(cx)))
            .child(deferred(anchored().position(point(at.x, at.y + height + px(4.))).snap_to_window().child(list)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_choice_replaces_starts_that_many_characters_back() {
        assert_eq!(chars_back("See [[pla", 3), 6);
        assert_eq!(chars_back("#پروژ", 4), 1);
        assert_eq!(chars_back("[[", 0), 2);
    }
}

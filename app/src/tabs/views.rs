//! A tab's views of its note, as GTK nevis's: the source, the rendered view (Ctrl+E, the
//! editor's own: `editor/reading.rs`) and the two side by side (Ctrl+Alt+E), the rendered half a
//! second editor (`Mirror`) following the source's text and scroll.

use std::path::Path;
use std::time::Duration;

use gpui::{AnyElement, Context, Entity, Focusable, Pixels, Subscription, Task, Window, div, prelude::*, px};

use super::{How, Tabs};
use crate::editor::{self, Editor};
use crate::theme::{Theme, hsla};

/// The rendered half of a side-by-side view.
pub(super) struct Mirror {
    editor: Entity<Editor>,
    /// The source's scroll it was last given.
    scrolled: (usize, Pixels),
    /// Its text follows the source's once the typing pauses (300 ms, as GTK nevis renders again).
    due: Option<Task<()>>,
    _subscription: Subscription,
}

const FOLLOW_AFTER: Duration = Duration::from_millis(300);

impl Tabs {
    /// Gives every editor, the rendered halves too, the theme's look as it is now.
    pub(super) fn restyle(&mut self, cx: &mut Context<Self>) {
        let style = crate::theme::style(cx);
        for tab in &self.tabs {
            for editor in std::iter::once(&tab.editor).chain(tab.mirror.as_ref().map(|m| &m.editor)) {
                editor.update(cx, |e, cx| e.set_style(style.clone(), cx));
            }
        }
        self.tooltips.update(cx, |t, cx| t.set_style(style, cx));
    }

    /// The note in front between its rendered view and its source; side by side, the rendered
    /// view alone (as GTK nevis).
    pub(super) fn toggle_reading(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active) else { return };
        let split = tab.mirror.take().is_some();
        let editor = tab.editor.clone();
        editor.update(cx, |e, cx| e.set_reading(split || !e.is_reading(), cx));
        window.focus(&editor.focus_handle(cx), cx);
        self.store_soon(cx);
        cx.notify();
    }

    /// The note in front side by side (its source, and the rendered view beside it), or not.
    pub(super) fn toggle_side_by_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = self.tabs.get(self.active).is_some_and(|tab| tab.mirror.is_none());
        self.set_side_by_side(self.active, on, window, cx);
    }

    /// Tab `ix` side by side (`on`, a Markdown note only) or not.
    pub(super) fn set_side_by_side(&mut self, ix: usize, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(ix) else { return };
        let editor = tab.editor.clone();
        if !on {
            tab.mirror = None;
        } else if tab.mirror.is_none() && editor.read(cx).is_markdown() {
            let mirror = editor.update(cx, |e, cx| {
                e.set_reading(false, cx);
                e.new_mirror(window, cx)
            });
            mirror.update(cx, |m, cx| m.set_tooltips(Some(self.tooltips.clone()), cx));
            let source = editor.clone();
            let subscription = cx.subscribe_in(&mirror, window, move |this, _, event, window, cx| {
                this.mirror_event(&source, event, window, cx)
            });
            let scrolled = editor.read(cx).scrolled();
            tab.mirror = Some(Mirror { editor: mirror, scrolled, due: None, _subscription: subscription });
        }
        if ix == self.active {
            window.focus(&editor.focus_handle(cx), cx);
        }
        self.store_soon(cx);
        cx.notify();
    }

    /// The rendered half asks for something of its source.
    fn mirror_event(&mut self, source: &Entity<Editor>, event: &editor::Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            editor::Event::EditAt(at) => {
                let at = *at;
                source.update(cx, |e, cx| e.edit_at(at, cx));
                window.focus(&source.focus_handle(cx), cx);
            }
            editor::Event::Tick(task) => {
                let Some(version) = self.mirror_of(source).map(|m| m.editor.read(cx).followed()) else { return };
                let task = task.clone();
                source.update(cx, |e, cx| e.tick_from_mirror(task, version, window, cx));
            }
            editor::Event::Scrolled | editor::Event::CloseRequested => {}
            // Links, tags and notes: as from the source.
            event => self.editor_event(source, event, window, cx),
        }
    }

    fn mirror_of(&mut self, source: &Entity<Editor>) -> Option<&mut Mirror> {
        let id = source.entity_id();
        self.tabs.iter_mut().find(|tab| tab.editor.entity_id() == id)?.mirror.as_mut()
    }

    /// What the editor of a tab asks of the window.
    pub(super) fn editor_event(&mut self, editor: &Entity<Editor>, event: &editor::Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            editor::Event::Link { target, heading, new_tab } => {
                let from = editor.read(cx).path().map(Path::to_owned);
                let link = (target.clone(), heading.clone(), *new_tab);
                self.follow_link(from, link, window, cx);
            }
            editor::Event::Tag(tag) => self.search_for(tag, window, cx),
            editor::Event::Open { path, new_tab } => {
                let how = if *new_tab { How::NewTab } else { How::Replace };
                self.open(path.clone(), None, how, window, cx);
            }
            editor::Event::CloseRequested => self.remove(editor.entity_id(), window, cx),
            editor::Event::Scrolled => self.follow_scroll(editor, cx),
            editor::Event::SaveRequested => {
                editor.update(cx, |e, cx| e.save_now(window, cx));
            }
            editor::Event::SaveAsRequested { dir, name } => self.save_as(editor, dir, name, window, cx),
            // Only a link the user clicked: the editor sends nothing else.
            editor::Event::OpenUrl(url) => cx.open_url(url),
            // Kept by `prefs::init`, for every editor.
            editor::Event::OptionsChanged => {}
            editor::Event::AddWord { language, word } => {
                let dir = editor.read(cx).options().personal_dictionary_dir().map(Path::to_owned);
                if let Some(dir) = dir
                    && let Err(err) = editor::add_word(&dir, language, word)
                {
                    let alert = "The word wasn't added to the dictionary";
                    let detail = format!("{err} ({})", dir.display());
                    editor.update(cx, |e, cx| e.alert(alert, &detail, window, cx));
                }
            }
            // From a rendered half only; the rest the tab follows by observing the editor.
            _ => {}
        }
    }

    /// Save As: the path picked in the file dialog, then saved there by the editor.
    fn save_as(&mut self, editor: &Entity<Editor>, dir: &Path, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_new_path(dir, Some(name));
        let editor = editor.downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let picked = match picked.await {
                Ok(Ok(Some(path))) => Ok(path),
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(err)) => Err(err.to_string()),
            };
            let done = editor.update_in(cx, |editor, window, cx| match picked {
                Ok(path) => editor.save_as_to(path, window, cx),
                Err(err) => editor.alert("No file dialog", &err, window, cx),
            });
            if let Err(err) = done {
                eprintln!("nevis-gpui: no editor for the new name: {err}");
            }
        })
        .detach();
    }

    /// The source scrolled: its rendered half shows the same paragraph at the top.
    fn follow_scroll(&mut self, source: &Entity<Editor>, cx: &mut Context<Self>) {
        let scrolled = source.read(cx).scrolled();
        let Some(mirror) = self.mirror_of(source) else { return };
        if mirror.scrolled != scrolled {
            mirror.scrolled = scrolled;
            mirror.editor.update(cx, |m, cx| m.scroll_to(scrolled, cx));
        }
    }

    /// The source changed (or only drew): its rendered half takes its text once the typing
    /// pauses.
    pub(super) fn follow_source(&mut self, source: &Entity<Editor>, cx: &mut Context<Self>) {
        let version = source.read(cx).version();
        let Some(mirror) = self.mirror_of(source) else { return };
        if mirror.due.is_some() || mirror.editor.read(cx).followed() == version {
            return;
        }
        let source = source.clone();
        mirror.due = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FOLLOW_AFTER).await;
            // Fails only when the window is gone.
            this.update(cx, |this, cx| {
                let (text, version) = source.read(cx).text_now();
                if let Some(mirror) = this.mirror_of(&source) {
                    mirror.due = None;
                    mirror.editor.update(cx, |m, cx| m.follow_text(&text, version, cx));
                }
            })
            .ok();
        }));
    }

    /// The tab in front as it shows: its editor, or side by side its source and rendered half.
    pub(super) fn page(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let tab = self.tabs.get(self.active)?;
        let Some(mirror) = &tab.mirror else {
            return Some(tab.editor.clone().into_any_element());
        };
        let half = |editor: &Entity<Editor>| div().flex_1().min_w_0().h_full().child(editor.clone());
        let border = hsla(cx.global::<Theme>().colors.border);
        Some(
            div()
                .size_full()
                .flex()
                .child(half(&tab.editor))
                .child(div().w(px(1.)).h_full().bg(border))
                .child(half(&mirror.editor))
                .into_any_element(),
        )
    }

    /// The window's folder changed: every editor finds files through its vault.
    pub(super) fn tell_folder(&mut self, cx: &mut Context<Self>) {
        self.vault = std::sync::Arc::new(crate::vault::Notes { window_folder: self.folder.clone() });
        for tab in &self.tabs {
            let halves = std::iter::once(&tab.editor).chain(tab.mirror.as_ref().map(|m| &m.editor));
            for editor in halves {
                editor.update(cx, |e, cx| e.set_vault(Some(self.vault.clone()), cx));
            }
        }
    }
}

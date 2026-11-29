//! A window: notes and files in tabs (each an `Editor`), the tab bar over them, and keeping it
//! all from one run to the next (`nevis_core::session`), as GTK nevis's `window.rs`.
//!
//! Quitting (Ctrl+Q, or closing the last window) asks nothing: every tab is kept, unsaved text
//! included (in a draft file, written atomically), and comes back the next time nevis opens.
//! If that can't be written (a full or read-only disk), quitting says so and asks instead.
//! Closing a single tab with unsaved changes asks first, as does closing one window of several.
//! In measurement runs, where no session is kept (`session::enabled`), quitting asks instead.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui::{
    App, AppContext, Context, Entity, EntityId, EventEmitter, FocusHandle, Focusable, FontWeight, Global,
    KeyBinding, MouseButton, PathBuilder, PathPromptOptions, PromptLevel, Role, ScrollHandle,
    StyledText, Subscription, Task, TextRun, Window, actions, canvas, div, point, prelude::*, px,
};
use nevis_core::session::{self, Session, TabState, WindowState};
use nevis_core::{positions, settings};
use ropey::Rope;

use crate::commands::{self, About, ShowHelp, ShowOutline, ShowPalette};
use crate::editor::Editor;
use crate::folder_search::FolderSearch;
use crate::quick_open::QuickOpen as QuickOpenPopup;
use crate::sidebar::Sidebar;

mod extras;
mod folder;
mod notes;
pub mod outside;
mod views;
use crate::file::{self, Stamp};
use crate::fonts;
use crate::help::Help;
use crate::palette::{self, Picker};
use crate::theme::{Theme, hsla};
use libnevis::tooltip::{Tooltip, TooltipLayer, WithTooltip};

actions!(
    tabs,
    [
        /// A new, empty note in a tab of its own.
        NewTab,
        /// A named note, in a folder window (asked for); elsewhere a new tab.
        NewNote,
        /// A named note from one of the folder's templates (picked, then the name asked for).
        NewFromTemplate,
        /// Today's note in the folder (made if need be), as Obsidian's daily notes.
        DailyNote,
        /// Closes the tab in front, asking first about unsaved changes.
        CloseTab,
        /// Opens the file of the tab closed last.
        ReopenTab,
        /// The keyboard focus to the next control of the tab bar or the sidebar (Tab), round
        /// again after its last.
        NextControl,
        /// The keyboard focus to the previous control of the tab bar or the sidebar (Shift+Tab).
        PreviousControl,
        /// The keyboard focus to the window's next part (F6, from anywhere: the note's Tab
        /// indents): the sidebar, the tab bar, the find bar, the note, at each one's first control.
        NextRegion,
        /// The keyboard focus to the window's previous part (Shift+F6).
        PreviousRegion,
        NextTab,
        PrevTab,
        MoveTabLeft,
        MoveTabRight,
        /// Opens files in tabs, picked in the file dialog.
        Open,
        CloseWindow,
        /// A new window, with an empty note.
        NewWindow,
        /// Shows or hides the folder sidebar.
        ToggleSidebar,
        /// Opens a folder in the sidebar, picked in the folder dialog.
        OpenFolder,
        /// Goes to a file, heading or #tag of the folder.
        QuickOpen,
        /// Searches the text of the folder's notes.
        SearchFolder,
        /// Switches the note between its rendered view and its source.
        ToggleReading,
        /// The note's source and its rendered view side by side, or the source alone.
        SideBySide,
        /// Alt+1 … Alt+8: that tab; Alt+9: the last.
        Tab1,
        Tab2,
        Tab3,
        Tab4,
        Tab5,
        Tab6,
        Tab7,
        Tab8,
        Tab9,
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys(bindings());
}

fn bindings() -> Vec<KeyBinding> {
    let context = Some("Tabs");
    vec![
        KeyBinding::new("ctrl-t", NewTab, context),
        KeyBinding::new("ctrl-n", NewNote, context),
        KeyBinding::new("ctrl-d", DailyNote, context),
        KeyBinding::new("ctrl-w", CloseTab, context),
        KeyBinding::new("ctrl-shift-t", ReopenTab, context),
        KeyBinding::new("ctrl-tab", NextTab, context),
        KeyBinding::new("ctrl-pagedown", NextTab, context),
        KeyBinding::new("ctrl-shift-tab", PrevTab, context),
        KeyBinding::new("ctrl-pageup", PrevTab, context),
        KeyBinding::new("ctrl-shift-pageup", MoveTabLeft, context),
        KeyBinding::new("ctrl-shift-pagedown", MoveTabRight, context),
        KeyBinding::new("ctrl-o", Open, context),
        KeyBinding::new("ctrl-shift-w", CloseWindow, context),
        KeyBinding::new("ctrl-shift-n", NewWindow, context),
        KeyBinding::new("ctrl-b", ToggleSidebar, context),
        KeyBinding::new("ctrl-shift-o", OpenFolder, context),
        KeyBinding::new("ctrl-p", QuickOpen, context),
        KeyBinding::new("ctrl-shift-f", SearchFolder, context),
        KeyBinding::new("ctrl-e", ToggleReading, context),
        KeyBinding::new("ctrl-alt-e", SideBySide, context),
        KeyBinding::new("alt-1", Tab1, context),
        KeyBinding::new("alt-2", Tab2, context),
        KeyBinding::new("alt-3", Tab3, context),
        KeyBinding::new("alt-4", Tab4, context),
        KeyBinding::new("alt-5", Tab5, context),
        KeyBinding::new("alt-6", Tab6, context),
        KeyBinding::new("alt-7", Tab7, context),
        KeyBinding::new("alt-8", Tab8, context),
        KeyBinding::new("alt-9", Tab9, context),
        // As GNOME's F6 between a window's parts: Tab is the note's own, and Ctrl+Tab switches tabs.
        KeyBinding::new("f6", NextRegion, context),
        KeyBinding::new("shift-f6", PreviousRegion, context),
        KeyBinding::new("tab", NextControl, Some("TabBar")),
        KeyBinding::new("shift-tab", PreviousControl, Some("TabBar")),
        KeyBinding::new("tab", NextControl, Some("Sidebar")),
        KeyBinding::new("shift-tab", PreviousControl, Some("Sidebar")),
        // A focused button takes Enter and Space as a press (GPUI's keyboard click), not as the
        // sidebar's Activate around it.
        KeyBinding::new("enter", gpui::NoAction, Some("Button")),
        KeyBinding::new("space", gpui::NoAction, Some("Button")),
    ]
}

/// Where a file opens.
#[derive(Clone, Copy, PartialEq)]
pub enum How {
    /// In a tab of its own.
    NewTab,
    /// In place of the tab in front, when that has no unsaved changes.
    Replace,
}

/// The last session's windows, set aside while files opened from outside show on their own
/// (Settings: files from outside in a window): kept for next time meanwhile.
pub struct Dormant(pub Vec<WindowState>);

impl Global for Dormant {}

struct Tab {
    editor: Entity<Editor>,
    /// The draft keeping its unsaved text (a name in the drafts folder), and the text's
    /// version last written there.
    draft: Option<String>,
    drafted: Option<u64>,
    /// Side by side: the rendered half (`views.rs`). The rendered view alone is the editor's.
    mirror: Option<views::Mirror>,
    /// Its close button's.
    close_focus: FocusHandle,
    _subscriptions: [Subscription; 2],
}

enum Popup {
    Quick(Entity<QuickOpenPopup>),
    Search(Entity<FolderSearch>),
}

/// A tab being dragged along the bar.
struct Dragged(EntityId);

pub struct Tabs {
    tabs: Vec<Tab>,
    active: usize,
    /// The folder in the sidebar, and the sidebar (hidden by Ctrl+B, the folder kept).
    folder: Option<PathBuf>,
    /// The notes around the open ones, for every editor (`tell_folder`).
    vault: Arc<dyn libnevis::Vault>,
    sidebar: Option<(Entity<Sidebar>, Subscription)>,
    sidebar_shown: bool,
    /// Quick open or the folder search, over the tabs.
    popup: Option<(Popup, Subscription)>,
    /// Files of tabs closed lately, for Ctrl+Shift+T.
    closed: Vec<PathBuf>,
    hovered: Option<EntityId>,
    /// Alt is held: the tabs' numbers show.
    alt: bool,
    bar: ScrollHandle,
    title: String,
    store_due: Option<Task<()>>,
    /// The palette, the outline or the shortcut sheet, over the tabs.
    command_popup: palette::Host,
    /// The window's tooltips (the tab bar's and the sidebar's).
    tooltips: Entity<TooltipLayer>,
    /// The focus of the new-tab and Settings buttons.
    new_tab_focus: FocusHandle,
    settings_focus: FocusHandle,
    /// Follows the theme and the settings (the text size): every editor gets the new look.
    _restyle: [Subscription; 2],
}

/// The file's text and stamp (taken before reading, so a change made meanwhile is noticed);
/// a file not there yet is a new, empty note.
fn read(path: &Path) -> Result<(String, Option<Stamp>), String> {
    let disk = file::stamp(path);
    match std::fs::read_to_string(path) {
        Ok(text) => Ok((text, disk)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok((String::new(), None)),
        Err(err) => Err(format!("{err} ({})", path.display())),
    }
}

impl Tabs {
    pub fn new(folder: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let style = crate::theme::style(cx);
        Tabs {
            tabs: Vec::new(),
            active: 0,
            vault: Arc::new(crate::vault::Notes { window_folder: folder.clone() }),
            folder,
            sidebar: None,
            sidebar_shown: false,
            popup: None,
            closed: Vec::new(),
            hovered: None,
            alt: false,
            bar: ScrollHandle::new(),
            title: String::new(),
            store_due: None,
            command_popup: palette::Host::default(),
            tooltips: cx.new(|cx| TooltipLayer::new(style, window, cx)),
            new_tab_focus: cx.focus_handle().tab_stop(true),
            settings_focus: cx.focus_handle().tab_stop(true),
            _restyle: [
                cx.observe_global::<crate::theme::Theme>(Self::restyle),
                cx.observe_global::<crate::prefs::Current>(Self::restyle),
            ],
        }
    }

    /// Opens a popup over the tabs: `make` gets where its commands run (the focus before it).
    fn show_popup<V: Render + Focusable + EventEmitter<palette::Dismissed>>(
        &mut self,
        make: impl FnOnce(Option<FocusHandle>, &mut Context<V>) -> V,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.command_popup.view().is_some() || self.popup.is_some();
        let target = if open { Some(self.focus_handle(cx)) } else { window.focused(cx) };
        // One popup at a time: quick open or the search goes.
        self.popup = None;
        let view = cx.new(|cx| make(target, cx));
        self.command_popup.show(view, |tabs: &mut Tabs| &mut tabs.command_popup, window, cx);
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    /// The tab in front once the window shows (`open_window` brings it forward).
    pub fn set_active(&mut self, ix: usize) {
        self.active = ix.min(self.tabs.len().saturating_sub(1));
    }

    fn current(&self) -> Option<&Entity<Editor>> {
        self.tabs.get(self.active).map(|tab| &tab.editor)
    }

    fn index_of(&self, id: EntityId) -> Option<usize> {
        self.tabs
            .iter()
            .position(|tab| tab.editor.entity_id() == id)
    }

    fn add(
        &mut self,
        editor: Entity<Editor>,
        draft: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        editor.update(cx, |e, cx| e.set_tooltips(Some(self.tooltips.clone()), cx));
        let subscriptions = [
            cx.subscribe_in(&editor, window, |this, editor, event, window, cx| {
                this.editor_event(editor, event, window, cx)
            }),
            // Edits, caret moves and scrolls: the session (and drafts) are written soon, the
            // rendered half beside it follows.
            cx.observe(&editor, |this, editor, cx| {
                this.store_soon(cx);
                this.follow_source(&editor, cx);
            }),
        ];
        let vault = self.vault.clone();
        editor.update(cx, |e, cx| e.set_vault(Some(vault), cx));
        let drafted = draft.as_ref().map(|_| editor.read(cx).version());
        self.tabs.push(Tab {
            editor,
            draft,
            drafted,
            mirror: None,
            close_focus: cx.focus_handle().tab_stop(true),
            _subscriptions: subscriptions,
        });
        self.store_soon(cx);
        self.tabs.len() - 1
    }

    /// A note in a new tab: `path`'s (empty for a new note), with `text`.
    fn add_note(
        &mut self,
        path: PathBuf,
        text: &str,
        disk: Option<Stamp>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        let options = crate::prefs::options(cx);
        let editor = cx.new(|cx| Editor::new(path, text, disk, crate::theme::style(cx), options, window, cx));
        self.add(editor, None, window, cx)
    }

    /// Brings the tab at `ix` to the front, its text focused.
    fn select(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(ix) else { return };
        self.active = ix;
        // A question being asked keeps the keys (it gives the focus back when answered).
        if !window.has_active_prompt() {
            window.focus(&tab.editor.focus_handle(cx), cx);
        }
        if let (Some((sidebar, _)), Some(path)) = (&self.sidebar, tab.editor.read(cx).path()) {
            let path = path.to_owned();
            sidebar.update(cx, |s, cx| s.select(&path, cx));
        }
        self.bar.scroll_to_item(ix);
        self.store_soon(cx);
        cx.notify();
    }

    /// A new, empty note in a tab of its own.
    pub fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ix = self.add_note(PathBuf::new(), "", None, window, cx);
        self.select(ix, window, cx);
    }

    /// Shows `path` in a tab (or brings forward the tab that already has it), at `heading`.
    /// shortcut: looks through this window's tabs only, not every window's as GTK nevis does.
    pub fn open(
        &mut self,
        path: PathBuf,
        heading: Option<String>,
        how: How,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = std::path::absolute(&path).unwrap_or(path);
        let found = self
            .tabs
            .iter()
            .position(|tab| tab.editor.read(cx).path() == Some(path.as_path()));
        let ix = match found {
            Some(ix) => ix,
            None => {
                let replace = how == How::Replace
                    && self.current().is_some_and(|e| !e.read(cx).is_modified())
                    && self
                        .tabs
                        .get(self.active)
                        .is_some_and(|t| t.draft.is_none());
                let place = positions::recall(&path.to_string_lossy());
                if replace && let Some(editor) = self.current().cloned() {
                    // shortcut: side by side ends when another note takes the tab; keep it
                    // (a new rendered half) if that is missed.
                    self.tabs[self.active].mirror = None;
                    // The note let go as when its tab closes: its place kept, Reopen brings it back.
                    if let Some(old) = editor.read(cx).path().map(Path::to_owned) {
                        remember_place(&editor, cx);
                        self.closed.push(old);
                    }
                    editor.update(cx, |e, cx| {
                        e.open(path, None, window, cx);
                        if let Some((line, column)) = place {
                            e.go_to_place_on_top(line, column, cx);
                        }
                    });
                    self.active
                } else {
                    let (text, disk) = match read(&path) {
                        Ok(read) => read,
                        Err(err) => return self.alert("Could not open the file", &err, window, cx),
                    };
                    let ix = self.add_note(path, &text, disk, window, cx);
                    if let Some((line, column)) = place {
                        self.tabs[ix]
                            .editor
                            .update(cx, |e, cx| e.go_to_place_on_top(line, column, cx));
                    }
                    ix
                }
            }
        };
        if let Some(heading) = heading {
            self.tabs[ix]
                .editor
                .update(cx, |e, cx| e.jump_to_heading(&heading, cx));
        }
        self.select(ix, window, cx);
    }

    /// A tab of the last session: its unsaved text from its draft, else its file. False if
    /// there is nothing to show (its file and draft are gone).
    pub fn restore(
        &mut self,
        state: TabState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let unsaved = state.draft.as_deref().and_then(session::read_draft);
        let (text, disk) = match (&state.path, &unsaved) {
            // The file as it was when the draft was written: a change made since, while
            // nevis was closed, is asked about before the draft is saved over it.
            // No file then (`Some(None)`): one made since is asked about too. Not known (an
            // older session): the file as it is now.
            (Some(path), Some(text)) => (text.clone(), state.disk.unwrap_or_else(|| file::stamp(path))),
            (Some(path), None) => match read(path) {
                Ok(read) => read,
                Err(err) => {
                    eprintln!("nevis-gpui: not restored: {err}");
                    return false;
                }
            },
            (None, Some(text)) => (text.clone(), None),
            (None, None) => return false,
        };
        let path = state.path.clone().unwrap_or_default();
        let options = crate::prefs::options(cx);
        let editor = cx.new(|cx| {
            let mut editor = Editor::new(path, &text, disk, crate::theme::style(cx), options, window, cx);
            if unsaved.is_some() {
                editor.set_unsaved();
            }
            editor
        });
        let draft = unsaved.and(state.draft);
        let ix = self.add(editor, draft, window, cx);
        let reading = state.reading && !state.side_by_side;
        // The caret after the view is set: leaving the rendered view keeps the scroll, not the caret's.
        self.tabs[ix].editor.update(cx, |e, cx| {
            e.set_reading(reading, cx);
            e.go_to_place_on_top(state.line, state.column, cx);
        });
        if state.side_by_side {
            self.set_side_by_side(ix, true, window, cx);
        }
        true
    }

    /// Asks the tab with `id` to close (its unsaved changes asked about first).
    fn close(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.index_of(id) else { return };
        let editor = self.tabs[ix].editor.clone();
        if editor.update(cx, |e, cx| e.may_close(window, cx)) {
            self.remove(id, window, cx);
        } else {
            // The question shows over the tab it is about.
            self.select(ix, window, cx);
        }
    }

    /// A tab's × pressed. From the keyboard on a background tab, the focus stays in the tab
    /// bar, on the × that takes its place (the new-tab + after the last), so the next can be
    /// closed too; closing the front tab, or by the pointer, puts the note in front as before.
    fn close_by_button(&mut self, id: EntityId, keyboard: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.index_of(id) else { return };
        let background = ix != self.active;
        self.close(id, window, cx);
        if keyboard && background && self.index_of(id).is_none() && self.bar_shown() && !window.has_active_prompt() {
            let next = self.tabs.get(ix).map_or(&self.new_tab_focus, |tab| &tab.close_focus);
            window.focus(next, cx);
        }
    }

    /// The tab with `id` goes (its draft with it); the window goes with its last tab.
    fn remove(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.index_of(id) else { return };
        let tab = self.tabs.remove(ix);
        if let Some(path) = tab.editor.read(cx).path() {
            remember_place(&tab.editor, cx);
            self.closed.push(path.to_owned());
        }
        if let Some(name) = &tab.draft {
            session::remove_draft(name);
        }
        if self.tabs.is_empty() {
            self.store_due = None;
            let me = cx.entity_id();
            if windows(cx).iter().any(|w| w.entity_id() != me) {
                // Once this window is gone: the others' tabs.
                cx.defer(|cx| {
                    let stored = store(cx);
                    report_store(stored, cx);
                });
            } else if session::enabled() {
                // nevis goes with its last window: nothing is left open (bar windows set aside).
                let dormant = cx
                    .try_global::<Dormant>()
                    .map(|d| d.0.clone())
                    .unwrap_or_default();
                // Every tab was answered for; only the windows set aside are at stake.
                if let Err(err) = session::store(&Session { windows: dormant }) {
                    eprintln!("nevis-gpui: session not kept: {err}");
                }
            }
            window.remove_window();
            return;
        }
        if ix < self.active || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        let active = self.active;
        self.select(active, window, cx);
    }

    fn step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.tabs.len() as isize;
        if count > 1 {
            let ix = (self.active as isize + by).rem_euclid(count) as usize;
            self.select(ix, window, cx);
        }
    }

    /// A single tab needs no tab bar, unless the settings say otherwise.
    fn bar_shown(&self) -> bool {
        self.tabs.len() > 1 || settings::get().tab_bar_always
    }

    /// The window's parts in F6's order, those shown: the sidebar, the tab bar, the find bar
    /// and the note; each as its first control and whether the focus is in it.
    fn regions(&self, window: &Window, cx: &App) -> Vec<(FocusHandle, bool)> {
        let mut regions = Vec::new();
        if let Some(sidebar) = self.sidebar_view() {
            let focus = sidebar.focus_handle(cx);
            let inside = focus.contains_focused(window, cx);
            regions.push((focus, inside));
        }
        if self.bar_shown() {
            let mut stops: Vec<&FocusHandle> = self.tabs.iter().map(|tab| &tab.close_focus).collect();
            stops.extend([&self.new_tab_focus, &self.settings_focus]);
            regions.push((stops[0].clone(), stops.iter().any(|stop| stop.is_focused(window))));
        }
        if let Some(editor) = self.current() {
            let find = editor.read(cx).find_bar_controls(cx);
            if let Some(first) = find.first() {
                regions.push((first.clone(), find.iter().any(|c| c.contains_focused(window, cx))));
            }
            let note = editor.focus_handle(cx);
            let inside = note.contains_focused(window, cx);
            regions.push((note, inside));
        }
        regions
    }

    /// F6 and Shift+F6, as GTK's: the focus to the next (or previous) part's first control.
    fn step_region(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let regions = self.regions(window, cx);
        let inside: Vec<bool> = regions.iter().map(|r| r.1).collect();
        if let Some(to) = region_after(&inside, forward) {
            window.focus(&regions[to].0, cx);
        }
    }

    /// Tab and Shift+Tab in the tab bar or the sidebar: its next (or previous) control, round
    /// again inside it; F6 leaves it.
    fn step_control(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.regions(window, cx).iter().position(|r| r.1) else {
            return if forward { window.focus_next(cx) } else { window.focus_prev(cx) };
        };
        // Round the window's tab order until back in this part: at most once round.
        for _ in 0..1000 {
            if forward { window.focus_next(cx) } else { window.focus_prev(cx) }
            if self.regions(window, cx).get(at).is_some_and(|r| r.1) {
                return;
            }
        }
    }

    /// Moves the tab with `id` to place `target` (the last, if past it).
    fn move_tab(
        &mut self,
        id: EntityId,
        target: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.index_of(id) else { return };
        let target = target.min(self.tabs.len() - 1);
        if target == ix {
            return;
        }
        let front = self.tabs[self.active].editor.entity_id();
        let tab = self.tabs.remove(ix);
        self.tabs.insert(target, tab);
        self.active = self.index_of(front).unwrap_or(0);
        self.bar.scroll_to_item(target);
        self.store_soon(cx);
        window.refresh();
        cx.notify();
    }

    fn move_current(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.current().map(|e| e.entity_id()) else {
            return;
        };
        let target = (self.active as isize + by).max(0) as usize;
        self.move_tab(id, target, window, cx);
    }

    /// Alt+`n`: tab `n`, Alt+9 the last.
    fn pick(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let ix = if n == 9 {
            self.tabs.len().saturating_sub(1)
        } else {
            n - 1
        };
        if ix < self.tabs.len() {
            self.select(ix, window, cx);
        }
    }

    fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.closed.pop() {
            self.open(path, None, How::NewTab, window, cx);
        }
    }

    fn open_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let paths = match picked.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(err)) => {
                    let err = err.to_string();
                    this.update_in(cx, |tabs, window, cx| {
                        tabs.alert("No file dialog", &err, window, cx)
                    })
                    .ok();
                    return;
                }
            };
            this.update_in(cx, |tabs, window, cx| {
                for path in paths {
                    tabs.open(path, None, How::NewTab, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn alert(&mut self, message: &str, detail: &str, window: &mut Window, cx: &mut Context<Self>) {
        eprintln!("nevis-gpui: {message}: {detail}");
        drop(window.prompt(PromptLevel::Critical, message, Some(detail), &["OK"], cx));
    }

    /// Writes the session (and drafts) soon: edits and tab changes come in bursts.
    fn store_soon(&mut self, cx: &mut Context<Self>) {
        if self.store_due.is_some() || !session::enabled() {
            return;
        }
        self.store_due = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            if this.update(cx, |tabs, _| tabs.store_due = None).is_err() {
                return;
            }
            // Taken here (the text is a cheap copy), written off the UI thread.
            let snapshot = cx.update(snapshot);
            let (written, result) = cx
                .background_spawn(async move { write_snapshot(&snapshot) })
                .await;
            cx.update(|cx| {
                drafts_written(&written, cx);
                report_store(result, cx);
            });
        }));
    }

    /// The tabs as they are now, for the session, and the unsaved text of each to write to its
    /// draft (when it changed since last written); drafts of tabs saved since let go.
    fn keep(&mut self, cx: &mut Context<Self>) -> (WindowState, Vec<DraftJob>) {
        let mut tabs = Vec::new();
        let mut kept = Vec::new();
        let mut jobs = Vec::new();
        for tab in &mut self.tabs {
            let side_by_side = tab.mirror.is_some();
            let editor = tab.editor.read(cx);
            let due = update_draft(
                (&mut tab.draft, &mut tab.drafted),
                editor.is_modified().then(|| editor.version()),
                session::remove_draft,
            );
            if let (Some(version), Some(name)) = (due, &tab.draft) {
                jobs.push(DraftJob { name: name.clone(), version, text: editor.rope.clone() });
            }
            let (line, column) = editor.caret_place();
            let path = editor.path().map(Path::to_owned);
            // An empty new note isn't kept (nor is it in GTK nevis).
            kept.push(path.is_some() || tab.draft.is_some());
            if path.is_some() || tab.draft.is_some() {
                tabs.push(TabState {
                    path,
                    draft: tab.draft.clone(),
                    line,
                    column,
                    reading: editor.is_reading(),
                    side_by_side,
                    disk: tab.draft.as_ref().map(|_| editor.disk()),
                });
            }
        }
        let state = WindowState {
            folder: self.folder.clone(),
            active: kept_active(&kept, self.active),
            tabs,
        };
        (state, jobs)
    }

    /// Before quitting: the cursor of every file remembered.
    fn remember_places(&self, cx: &App) {
        keep_places(&self.places(cx));
    }

    /// Where the cursor is in each tab's file: (path, line, column).
    fn places(&self, cx: &App) -> Vec<(String, u32, u32)> {
        self.tabs.iter().filter_map(|tab| place(&tab.editor, cx)).collect()
    }

    /// The editors of the tabs with unsaved changes, in tab order.
    fn unsaved(&self, cx: &App) -> Vec<Entity<Editor>> {
        to_ask(self.tabs.iter().map(|t| t.editor.read(cx).is_modified()))
            .into_iter()
            .map(|ix| self.tabs[ix].editor.clone())
            .collect()
    }

    /// The unsaved tabs, when this window closes and others stay: asked about all at once.
    /// False if the window may not close yet.
    fn may_leave_alone(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let unsaved = self.unsaved(cx);
        if unsaved.is_empty() {
            self.forget_all(cx);
            return true;
        }
        let message = match unsaved.as_slice() {
            [one] => format!("Save changes to “{}”?", one.read(cx).display_name()),
            many => format!("Save changes to {} notes?", many.len()),
        };
        let detail = "Your changes will be lost if you don't save them.";
        let answer = window.prompt(
            PromptLevel::Warning,
            &message,
            Some(detail),
            &["Cancel", "Don't Save", "Save"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.await.ok();
            let gone = this.update_in(cx, |tabs, window, cx| {
                match choice {
                    Some(2) => {
                        for editor in &unsaved {
                            // A new note opens the file dialog instead: the window stays.
                            if !editor.update(cx, |e, cx| e.save_now(window, cx)) {
                                return false;
                            }
                        }
                    }
                    Some(1) => {}
                    _ => return false,
                }
                tabs.forget_all(cx);
                window.remove_window();
                true
            });
            if gone.unwrap_or(false) {
                cx.update(|_, cx| {
                    let stored = store(cx);
                    report_store(stored, cx);
                })
                .ok();
            }
        })
        .detach();
        false
    }

    /// The window goes for good: its files' cursors remembered, its tabs (and drafts) let go.
    fn forget_all(&mut self, cx: &mut Context<Self>) {
        self.remember_places(cx);
        for tab in self.tabs.drain(..) {
            if let Some(name) = &tab.draft {
                session::remove_draft(name);
            }
        }
        self.store_due = None;
    }

    /// "● notes.md — ~/Documents"
    fn window_title(&self, cx: &App) -> String {
        let Some(editor) = self.current().map(|e| e.read(cx)) else {
            return "nevis".to_owned();
        };
        let mut title = editor.title();
        if let Some(folder) = editor
            .path()
            .and_then(Path::parent)
            .map(Path::to_owned)
            .or_else(|| self.folder.clone())
        {
            title.push_str(&format!(" — {}", tilde(&folder)));
        }
        title
    }

    fn tab_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The keys bound in the tab bar's context, as hard-coded until a frame has drawn.
        let mut context = gpui::KeyContext::default();
        context.add("Tabs");
        let keys = |action: &dyn gpui::Action, fallback: &str| {
            let bound = window.bindings_for_action_in_context(action, context.clone());
            (libnevis::keys::shortcut_text(&bound, fallback), libnevis::keys::shortcut_aria(&bound, fallback))
        };
        let (close_keys, new_keys) = (keys(&CloseTab, "Ctrl+W"), keys(&NewTab, "Ctrl+T"));
        let settings_keys = keys(&crate::prefs::OpenSettings, "Ctrl+,");
        let theme = cx.global::<Theme>();
        let c = &theme.colors;
        let (text, surface) = (hsla(c.text), hsla(c.surface));
        // Secondary text, as GTK nevis's: the text at about two thirds, readable on both.
        let muted = hsla(
            c.text
                .mix(c.surface, 0.32)
                .readable_on(c.surface, 4.5)
                .readable_on(c.background, 4.5),
        );
        let accent = hsla(c.accent);
        let font = fonts::font(theme.body.clone(), FontWeight::NORMAL);
        let body = theme.body.clone();
        let count = self.tabs.len();
        let ring = accent.opacity(0.7);
        let chips = self.tabs.iter().enumerate().map(|(ix, tab)| {
            let editor = tab.editor.read(cx);
            let id = tab.editor.entity_id();
            let name = editor.display_name();
            let front = ix == self.active;
            let unsaved = editor.is_modified();
            let dot = unsaved && self.hovered != Some(id);
            // Alt+1…8 pick the first eight tabs and Alt+9 the last, so those are the numbers shown.
            let number = if ix < 8 {
                Some(ix + 1)
            } else {
                (ix == count - 1).then_some(9)
            };
            let label = if unsaved {
                format!("{name}, unsaved")
            } else {
                name.clone()
            };
            // Persian pieces named in Vazirmatn, as the editor's runs: a fallback font garbles them.
            let weight = if front { FontWeight::SEMIBOLD } else { FontWeight::NORMAL };
            let color = if front || self.hovered == Some(id) { text } else { muted };
            let runs = fonts::by_script(&name)
                .into_iter()
                .map(|(len, persian)| TextRun {
                    len,
                    font: fonts::font(if persian { fonts::PERSIAN.into() } else { body.clone() }, weight),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                })
                .collect();
            let plain_name = name.clone();
            let name = StyledText::new(name).with_runs(runs);
            div()
                .id(("tab", id.as_u64()))
                .role(Role::Tab)
                .aria_label(label)
                .aria_selected(front)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .pl(px(10.))
                .pr(px(4.))
                .mr(px(4.))
                .rounded(px(8.))
                .text_color(muted)
                .hover(|s| s.text_color(text).bg(text.opacity(0.05)))
                .when(front, |d| d.text_color(text).bg(text.opacity(0.12)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        if let Some(ix) = this.index_of(id) {
                            this.select(ix, window, cx);
                        }
                    }),
                )
                .on_mouse_up(
                    MouseButton::Middle,
                    cx.listener(move |this, _, window, cx| this.close(id, window, cx)),
                )
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    let now = if *hovered {
                        Some(id)
                    } else {
                        this.hovered.filter(|h| *h != id)
                    };
                    if this.hovered != now {
                        this.hovered = now;
                        cx.notify();
                    }
                }))
                .on_drag(Dragged(id), |_, _, _, cx| cx.new(|_| gpui::Empty))
                // A tab dragged along the bar takes the place of each one whose middle it passes.
                .on_drag_move(cx.listener(
                    move |this, e: &gpui::DragMoveEvent<Dragged>, window, cx| {
                        let dragged = e.drag(cx).0;
                        let (Some(from), Some(to)) = (this.index_of(dragged), this.index_of(id))
                        else {
                            return;
                        };
                        let x = e.event.position.x;
                        let middle = e.bounds.center().x;
                        let inside = e.bounds.top() <= e.event.position.y
                            && e.event.position.y <= e.bounds.bottom();
                        if inside && ((from < to && x > middle) || (from > to && x < middle)) {
                            this.move_tab(dragged, to, window, cx);
                        }
                    },
                ))
                .when(self.alt, |d| {
                    d.children(number.map(|n| {
                        div()
                            .text_size(px(10.5))
                            .text_color(muted)
                            .mr(px(2.))
                            .child(n.to_string())
                    }))
                })
                .child(
                    div()
                        .py(px(5.))
                        .max_w(px(220.))
                        .truncate()
                        .child(name),
                )
                .child(
                    crate::theme::focus_button(div().id(("close", id.as_u64())), &tab.close_focus, ring)
                        .role(Role::Button)
                        // Ctrl+W closes the front tab only, so only its button names it.
                        .with_tooltip_label(&self.tooltips, match front {
                            true => Tooltip::new("Close tab").keys(close_keys.0.clone()),
                            false => Tooltip::new("Close tab"),
                        }.focus(&tab.close_focus))
                        // After the tooltip's: which tab it closes, for assistive technology.
                        .aria_label(close_label(&plain_name))
                        .when(front, |d| d.aria_keyshortcuts(close_keys.1.clone()))
                        .min_w(px(10.))
                        // The focus ring's 2 px inside the room it had.
                        .px(px(4.))
                        .my(px(2.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .text_color(if dot {
                            accent
                        } else if front || self.hovered == Some(id) {
                            muted
                        } else {
                            gpui::transparent_black()
                        })
                        .when(dot, |d| d.text_size(px(9.)))
                        .hover(|s| s.text_color(text).bg(text.opacity(0.1)))
                        // A background tab's ×, unseen until hovered, shows while focused (this
                        // replaces `focus_button`'s ring, so the ring again).
                        .focus_visible(move |s| s.text_color(text).border_color(ring))
                        .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                            this.close_by_button(id, event.is_keyboard(), window, cx)
                        }))
                        .child(if dot { "●" } else { "×" }),
                )
        });
        let new_tab = crate::theme::focus_button(div().id("new-tab"), &self.new_tab_focus, ring)
            .role(Role::Button)
            .with_tooltip_label(&self.tooltips, Tooltip::new("New tab").keys(new_keys.0).focus(&self.new_tab_focus))
            // After the tooltip's, which reads its text: chords left out.
            .aria_keyshortcuts(new_keys.1)
            .flex_none()
            .my(px(2.))
            .ml(px(2.))
            .px(px(8.))
            .py(px(1.))
            .rounded(px(8.))
            .text_color(muted)
            .cursor_pointer()
            .hover(|s| s.text_color(text).bg(text.opacity(0.08)))
            .on_click(cx.listener(|this, _, window, cx| this.new_tab(window, cx)))
            .child("+");
        div()
            .id("tab-bar")
            .key_context("TabBar")
            .role(Role::TabList)
            .flex()
            .flex_none()
            .items_center()
            .bg(surface)
            .font(font)
            .text_size(px(13.))
            .child(
                div()
                    .id("tab-strip")
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .pt(px(6.))
                    .px(px(6.))
                    .overflow_x_scroll()
                    .track_scroll(&self.bar)
                    .children(chips)
                    .child(new_tab),
            )
            .child(gear(&self.tooltips, &self.settings_focus, settings_keys, (muted, text, ring)))
    }
}

/// What a tab's close button says to assistive technology: "Close notes.md".
fn close_label(name: &str) -> String {
    format!("Close {name}")
}

/// F6's next part (`forward`) or previous one, round again, from the one the focus is in
/// (`inside`, one flag per part); from none, the first (or the last). None without parts.
fn region_after(inside: &[bool], forward: bool) -> Option<usize> {
    let count = inside.len();
    if count == 0 {
        return None;
    }
    Some(match inside.iter().position(|&i| i) {
        Some(at) if forward => (at + 1) % count,
        Some(at) => (at + count - 1) % count,
        None if forward => 0,
        None => count - 1,
    })
}

/// The page panel's margin in the frame and its corners (GTK nevis's `.nevis-island`).
const PAGE_MARGIN: f32 = 6.;
use crate::theme::PAGE_RADIUS;

/// The Settings gear: drawn, not a glyph ("⚙" may come out as a colour emoji), in the colour
/// of the "+" beside it.
fn gear(
    tooltips: &Entity<TooltipLayer>,
    focus: &FocusHandle,
    (keys, aria): (gpui::SharedString, gpui::SharedString),
    (muted, text, ring): (gpui::Hsla, gpui::Hsla, gpui::Hsla),
) -> impl IntoElement {
    crate::theme::focus_button(div().id("settings"), focus, ring)
        .role(Role::Button)
        .with_tooltip_label(tooltips, Tooltip::new("Settings").keys(keys).focus(focus))
        .aria_keyshortcuts(aria)
        .cursor_pointer()
        .on_click(|_, _, cx| cx.defer(|cx| crate::prefs::open(None, cx)))
        .flex_none()
        .mt(px(8.))
        .mb(px(2.))
        .mr(px(8.))
        .ml(px(4.))
        .px(px(6.))
        .py(px(2.))
        .rounded(px(8.))
        .text_color(muted)
        .hover(|s| s.text_color(text).bg(text.opacity(0.08)))
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let center = bounds.center();
                    let at = |r: f32, angle: f32| {
                        point(
                            center.x + px(r * angle.cos()),
                            center.y + px(r * angle.sin()),
                        )
                    };
                    // Eight teeth around a ring.
                    let mut teeth = PathBuilder::stroke(px(2.6));
                    for tooth in 0..8 {
                        let angle = tooth as f32 * std::f32::consts::FRAC_PI_4;
                        teeth.move_to(at(4.0, angle));
                        teeth.line_to(at(7.3, angle));
                    }
                    let mut ring = PathBuilder::stroke(px(2.4));
                    for step in 0..=32 {
                        let angle = step as f32 * std::f32::consts::TAU / 32.;
                        if step == 0 {
                            ring.move_to(at(4.3, angle));
                        } else {
                            ring.line_to(at(4.3, angle));
                        }
                    }
                    for path in [teeth, ring] {
                        match path.build() {
                            Ok(path) => window.paint_path(path, muted),
                            Err(err) => eprintln!("nevis-gpui: gear: {err}"),
                        }
                    }
                },
            )
            .size(px(16.)),
        )
}

/// A tab's draft as its text stands (`unsaved`: the version of text differing from the
/// file's): named, and the version to write to it if that text changed since last written
/// (`drafted` is set once it is); let go once the text is saved (or back to the file's).
fn update_draft(
    (draft, drafted): (&mut Option<String>, &mut Option<u64>),
    unsaved: Option<u64>,
    remove: impl FnOnce(&str),
) -> Option<u64> {
    match unsaved {
        Some(version) => {
            draft.get_or_insert_with(session::new_draft_name);
            (*drafted != Some(version)).then_some(version)
        }
        None => {
            if let Some(name) = draft.take() {
                remove(&name);
            }
            *drafted = None;
            None
        }
    }
}

/// Which tabs to ask about before closing or quitting (`modified`: whether each has unsaved
/// changes): every one that has, not only the first.
fn to_ask(modified: impl IntoIterator<Item = bool>) -> Vec<usize> {
    modified.into_iter().enumerate().filter_map(|(ix, m)| m.then_some(ix)).collect()
}

/// Where the tab in front (`active`) is among the tabs kept (`kept`: whether each is): the
/// next kept one if it isn't, else the last.
fn kept_active(kept: &[bool], active: usize) -> usize {
    let before = kept.iter().take(active).filter(|k| **k).count();
    before.min(kept.iter().filter(|k| **k).count().saturating_sub(1))
}

/// "~/Documents" for a folder in the home folder.
fn tilde(path: &Path) -> String {
    match std::env::home_dir().and_then(|home| path.strip_prefix(&home).ok().map(Path::to_owned)) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

fn remember_place(editor: &Entity<Editor>, cx: &App) {
    if let Some((path, line, column)) = place(editor, cx) {
        positions::keep(&path, line, column);
    }
}

/// `places` (path, line, column) remembered, in one write.
fn keep_places(places: &[(String, u32, u32)]) {
    positions::keep_all(places.iter().map(|(path, line, column)| (path.as_str(), *line, *column)));
}

/// Where the cursor is in the editor's file, if it has one: (path, line, column).
fn place(editor: &Entity<Editor>, cx: &App) -> Option<(String, u32, u32)> {
    let editor = editor.read(cx);
    let path = editor.path()?.to_string_lossy().into_owned();
    let (line, column) = editor.caret_place();
    Some((path, line, column))
}

/// Every window's tabs, as entities: a window being updated is out of `cx.windows()` meanwhile,
/// and a session written without it would drop its drafts.
#[derive(Default)]
struct Registry(Vec<gpui::WeakEntity<Tabs>>);

impl Global for Registry {}

/// The windows of tabs, oldest first (one closing may have none left).
fn windows(cx: &App) -> Vec<Entity<Tabs>> {
    let open = cx
        .try_global::<Registry>()
        .map_or(&[][..], |o| o.0.as_slice());
    open.iter().filter_map(|w| w.upgrade()).collect()
}

/// A tab's unsaved text to write to its draft.
struct DraftJob {
    name: String,
    version: u64,
    text: Rope,
}

/// Everything a store writes, taken on the UI thread.
struct Snapshot {
    /// Counted up by every snapshot: an older one is never written over a newer.
    generation: u64,
    drafts: Vec<DraftJob>,
    session: Session,
}

/// The generation last written; held while writing, so no two writes race.
static WRITTEN: Mutex<u64> = Mutex::new(0);

fn snapshot(cx: &mut App) -> Snapshot {
    static GENERATION: AtomicU64 = AtomicU64::new(1);
    let mut drafts = Vec::new();
    let mut kept: Vec<WindowState> = Vec::new();
    for w in windows(cx) {
        let (state, jobs) = w.update(cx, |tabs, cx| tabs.keep(cx));
        kept.push(state);
        drafts.extend(jobs);
    }
    kept.extend(
        cx.try_global::<Dormant>()
            .map(|d| d.0.clone())
            .unwrap_or_default(),
    );
    let generation = GENERATION.fetch_add(1, Ordering::Relaxed);
    Snapshot { generation, drafts, session: Session { windows: kept } }
}

/// Writes the drafts, then the session: the drafts written (name, version), and the first
/// error. Nothing if a newer snapshot was written already.
fn write_snapshot(snapshot: &Snapshot) -> (Vec<(String, u64)>, io::Result<()>) {
    let mut written = WRITTEN.lock().unwrap_or_else(PoisonError::into_inner);
    if *written > snapshot.generation {
        return (Vec::new(), Ok(()));
    }
    *written = snapshot.generation;
    let mut done = Vec::new();
    let mut result = Ok(());
    for job in &snapshot.drafts {
        match session::write_draft(&job.name, &job.text.to_string()) {
            Ok(()) => done.push((job.name.clone(), job.version)),
            Err(err) => {
                if result.is_ok() {
                    result = Err(err);
                }
            }
        }
    }
    // Written even if a draft wasn't: the other tabs are kept.
    let stored = session::store(&snapshot.session);
    (done, result.and(stored))
}

/// The drafts `written` are on disk: not written again until their text changes.
fn drafts_written(written: &[(String, u64)], cx: &mut App) {
    if written.is_empty() {
        return;
    }
    for w in windows(cx) {
        w.update(cx, |tabs, _| {
            for tab in &mut tabs.tabs {
                if let Some((_, version)) = written.iter().find(|(name, _)| tab.draft.as_ref() == Some(name)) {
                    tab.drafted = Some(*version);
                }
            }
        });
    }
}

/// The session couldn't be kept: said once (until it can be again), in a window of notes.
#[derive(Default)]
struct StoreFailing(bool);

impl Global for StoreFailing {}

fn report_store(result: io::Result<()>, cx: &mut App) {
    let was = std::mem::replace(&mut cx.default_global::<StoreFailing>().0, result.is_err());
    if let Err(err) = result {
        eprintln!("nevis-gpui: session not kept: {err}");
        if !was {
            let detail = format!("{err}. Save your notes: until then they may not come back after nevis quits.");
            alert_anywhere("Unsaved changes can't be kept for next time", &detail, cx);
        }
    }
}

/// A message in the window in front (or any window of notes).
fn alert_anywhere(message: &str, detail: &str, cx: &mut App) {
    let handle = cx
        .active_window()
        .or_else(|| cx.windows().into_iter().find(|w| w.downcast::<Tabs>().is_some()));
    let shown = handle.map(|handle| {
        handle.update(cx, |_, window, cx| {
            drop(window.prompt(PromptLevel::Critical, message, Some(detail), &["OK"], cx));
        })
    });
    if !matches!(shown, Some(Ok(()))) {
        eprintln!("nevis-gpui: no window for: {message}");
    }
}

/// Writes every window's tabs (and the windows set aside) as the session, and their drafts,
/// now.
pub fn store(cx: &mut App) -> io::Result<()> {
    if !session::enabled() {
        return Ok(());
    }
    let snapshot = snapshot(cx);
    let (written, result) = write_snapshot(&snapshot);
    drafts_written(&written, cx);
    result
}

/// The unsaved notes won't come back (the session couldn't be written on the way out, `err`,
/// or none is kept): asks about all of them at once, to save them (or quit without them, or
/// stay) instead of quitting.
fn ask_before_quitting(err: Option<String>, cx: &mut App) {
    if let Some(err) = &err {
        eprintln!("nevis-gpui: session not kept: {err}");
    }
    let handles: Vec<gpui::WindowHandle<Tabs>> =
        cx.windows().into_iter().filter_map(|w| w.downcast::<Tabs>()).collect();
    let unsaved: usize = handles
        .iter()
        .filter_map(|h| h.read(cx).ok())
        .map(|tabs| tabs.unsaved(cx).len())
        .sum();
    let Some(front) = handles.first().copied().filter(|_| unsaved > 0) else {
        return cx.quit();
    };
    let message = match unsaved {
        1 => "Save changes to your unsaved note?".to_owned(),
        n => format!("Save changes to {n} notes?"),
    };
    let detail = match err {
        Some(err) => format!("They can't be kept for next time ({err}). Your changes will be lost if you don't save them."),
        None => "Your changes will be lost if you don't save them.".to_owned(),
    };
    let shown = front.update(cx, |_, window, cx| {
        let answer = window.prompt(PromptLevel::Warning, &message, Some(&detail), &["Cancel", "Don't Save", "Save"], cx);
        cx.spawn(async move |_, cx| {
            let choice = answer.await.ok();
            cx.update(|cx| match choice {
                Some(1) => cx.quit(),
                Some(2) => {
                    // Each window saves its own; a new note opens the file dialog, and nevis stays.
                    for handle in handles {
                        let saved = handle.update(cx, |tabs, window, cx| {
                            tabs.unsaved(cx).into_iter().all(|e| e.update(cx, |e, cx| e.save_now(window, cx)))
                        });
                        if !matches!(saved, Ok(true)) {
                            return;
                        }
                    }
                    cx.quit();
                }
                _ => {}
            });
        })
        .detach();
    });
    if shown.is_err() {
        eprintln!("nevis-gpui: no window to ask in; nevis stays open");
    }
}

/// Ctrl+Q: everything kept for next time, nothing asked; then nevis quits. Where no session
/// is kept (measurement runs, or another nevis keeps it), every unsaved change is asked about
/// instead.
pub fn quit(cx: &mut App) {
    if !session::enabled() {
        return ask_before_quitting(None, cx);
    }
    // Every window's places, written once.
    let places: Vec<(String, u32, u32)> = windows(cx).iter().flat_map(|tabs| tabs.read(cx).places(cx)).collect();
    keep_places(&places);
    match store(cx) {
        Ok(()) => cx.quit(),
        Err(err) => ask_before_quitting(Some(err.to_string()), cx),
    }
}

/// A new window of tabs (`fill` adds them), its title following the tab in front.
pub fn open_window(
    folder: Option<PathBuf>,
    fill: impl FnOnce(&mut Tabs, &mut Window, &mut Context<Tabs>),
    cx: &mut App,
) -> Result<gpui::WindowHandle<Tabs>, String> {
    let app_id = std::env::var("NEVIS_APP_ID").unwrap_or_else(|_| crate::APP_ID.to_owned());
    let bounds = gpui::Bounds::centered(None, gpui::size(px(900.), px(1000.)), cx);
    let options = gpui::WindowOptions {
        window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
        titlebar: Some(gpui::TitlebarOptions {
            title: Some("nevis".into()),
            ..Default::default()
        }),
        app_id: Some(app_id),
        ..Default::default()
    };
    // Timing runs are unfocused windows: keep their full frame rate, or the numbers measure
    // GPUI's 30 fps cap for inactive windows.
    let options = if std::env::var_os("NEVIS_BENCH").is_some() {
        gpui::WindowOptions {
            inactive_frame_interval: None,
            low_power_frame_interval: None,
            ..options
        }
    } else {
        options
    };
    let handle = cx
        .open_window(options, |window, cx| {
            cx.new(|cx| {
                let mut tabs = Tabs::new(None, window, cx);
                if let Some(folder) = folder {
                    tabs.show_folder(folder, window, cx);
                }
                fill(&mut tabs, window, cx);
                if tabs.is_empty() {
                    tabs.new_tab(window, cx);
                }
                let active = tabs.active;
                tabs.select(active, window, cx);
                tabs
            })
        })
        .map_err(|err| err.to_string())?;
    handle
        .update(cx, |_, window, cx| {
            let tabs = cx.entity().downgrade();
            let open = &mut cx.default_global::<Registry>().0;
            open.retain(|w| w.upgrade().is_some());
            open.push(tabs.clone());
            window.on_window_should_close(cx, move |window, cx| {
                tabs.upgrade()
                    .is_none_or(|tabs| may_close_window(&tabs, window, cx))
            });
        })
        .map_err(|err| err.to_string())?;
    Ok(handle)
}

/// The window is asked to close: true if it may now. The last window keeps everything for
/// next time and asks nothing; one of several asks about its unsaved tabs, which then go.
fn may_close_window(tabs: &Entity<Tabs>, window: &mut Window, cx: &mut App) -> bool {
    // Without a session nothing comes back: every unsaved tab is asked about, as when one
    // window of several closes (no drafts to let go: none are written without a session).
    if !session::enabled() || windows(cx).iter().any(|w| w != tabs) {
        let may = tabs.update(cx, |tabs, cx| tabs.may_leave_alone(window, cx));
        if may {
            let stored = store(cx);
            report_store(stored, cx);
        }
        return may;
    }
    tabs.read(cx).remember_places(cx);
    match store(cx) {
        Ok(()) => true,
        Err(err) => {
            // Asked once this window's update is over.
            let err = err.to_string();
            cx.defer(move |cx| ask_before_quitting(Some(err), cx));
            false
        }
    }
}

impl Render for Tabs {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.window_title(cx);
        if title != self.title {
            if std::env::var_os("NEVIS_CONTROL").is_some() {
                // For flow scripts, which can't see the title bar.
                eprintln!("nevis-gpui: title: {title}");
            }
            window.set_window_title(&title);
            self.title = title;
        }
        crate::devhooks::drawing(self.current(), cx);
        let bar = self.bar_shown();
        let colors = &cx.global::<Theme>().colors;
        let page_color = hsla(colors.background);
        div()
            .key_context("Tabs")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(hsla(colors.surface))
            // A click anywhere here puts Settings away, and goes on to what was clicked.
            .capture_any_mouse_down(|_, _, cx| crate::prefs::close(cx))
            // Dev hooks: a picture left by `clip-image:` is what the next paste gets.
            .capture_action(cx.listener(|this, _: &crate::editor::Paste, window, cx| {
                if let Some(editor) = this.current().cloned()
                    && let Some(item) = crate::devhooks::pasted()
                {
                    editor.update(cx, |e, cx| e.paste_item(item, window, cx));
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &NewTab, w, cx| this.new_tab(w, cx)))
            .on_action(cx.listener(|this, _: &NewNote, w, cx| this.new_note(w, cx)))
            .on_action(cx.listener(|this, _: &NewFromTemplate, w, cx| this.pick_template(w, cx)))
            .on_action(cx.listener(|this, _: &DailyNote, w, cx| this.daily_note(w, cx)))
            .on_action(cx.listener(|this, _: &CloseTab, w, cx| {
                if let Some(id) = this.current().map(|e| e.entity_id()) {
                    this.close(id, w, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ReopenTab, w, cx| this.reopen(w, cx)))
            .on_action(cx.listener(|this, _: &NextControl, w, cx| this.step_control(true, w, cx)))
            .on_action(cx.listener(|this, _: &PreviousControl, w, cx| this.step_control(false, w, cx)))
            .on_action(cx.listener(|this, _: &NextRegion, w, cx| this.step_region(true, w, cx)))
            .on_action(cx.listener(|this, _: &PreviousRegion, w, cx| this.step_region(false, w, cx)))
            .on_action(cx.listener(|this, _: &NextTab, w, cx| this.step(1, w, cx)))
            .on_action(cx.listener(|this, _: &PrevTab, w, cx| this.step(-1, w, cx)))
            .on_action(cx.listener(|this, _: &MoveTabLeft, w, cx| this.move_current(-1, w, cx)))
            .on_action(cx.listener(|this, _: &MoveTabRight, w, cx| this.move_current(1, w, cx)))
            .on_action(cx.listener(|this, _: &Open, w, cx| this.open_dialog(w, cx)))
            .on_action(cx.listener(|_, _: &CloseWindow, window, cx| {
                let tabs = cx.entity();
                // Outside this update: closing reads every window's tabs.
                window.defer(cx, move |window, cx| {
                    if may_close_window(&tabs, window, cx) {
                        window.remove_window();
                    }
                });
            }))
            .on_action(cx.listener(|_, _: &NewWindow, _, cx| {
                cx.defer(|cx| {
                    if let Err(err) = open_window(None, |_, _, _| {}, cx) {
                        eprintln!("nevis-gpui: no window: {err}");
                    }
                });
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, w, cx| this.toggle_sidebar(w, cx)))
            .on_action(cx.listener(|this, _: &OpenFolder, w, cx| this.open_folder_dialog(w, cx)))
            .on_action(cx.listener(|this, _: &QuickOpen, w, cx| this.quick_open(w, cx)))
            .on_action(cx.listener(|this, _: &SearchFolder, w, cx| this.search_folder(w, cx)))
            .on_action(cx.listener(|this, _: &ToggleReading, w, cx| this.toggle_reading(w, cx)))
            .on_action(cx.listener(|this, _: &SideBySide, w, cx| this.toggle_side_by_side(w, cx)))
            .on_action(cx.listener(|this, _: &Tab1, w, cx| this.pick(1, w, cx)))
            .on_action(cx.listener(|this, _: &Tab2, w, cx| this.pick(2, w, cx)))
            .on_action(cx.listener(|this, _: &Tab3, w, cx| this.pick(3, w, cx)))
            .on_action(cx.listener(|this, _: &Tab4, w, cx| this.pick(4, w, cx)))
            .on_action(cx.listener(|this, _: &Tab5, w, cx| this.pick(5, w, cx)))
            .on_action(cx.listener(|this, _: &Tab6, w, cx| this.pick(6, w, cx)))
            .on_action(cx.listener(|this, _: &Tab7, w, cx| this.pick(7, w, cx)))
            .on_action(cx.listener(|this, _: &Tab8, w, cx| this.pick(8, w, cx)))
            .on_action(cx.listener(|this, _: &Tab9, w, cx| this.pick(9, w, cx)))
            .on_action(cx.listener(|this, _: &ShowPalette, w, cx| this.show_popup(Picker::commands, w, cx)))
            .on_action(cx.listener(|this, _: &ShowHelp, w, cx| this.show_popup(Help::new, w, cx)))
            .on_action(cx.listener(|this, _: &ShowOutline, w, cx| {
                if let Some(editor) = this.current().cloned() {
                    this.show_popup(|_, cx| Picker::outline(editor, cx), w, cx);
                }
            }))
            .on_action(cx.listener(|_, _: &About, w, cx| commands::about(w, cx)))
            .on_modifiers_changed(cx.listener(|this, e: &gpui::ModifiersChangedEvent, _, cx| {
                if this.alt != e.modifiers.alt {
                    this.alt = e.modifiers.alt;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .children(self.sidebar_view())
                    // The frame, as GTK nevis's: the tab bar, then the page as a rounded panel.
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .when(bar, |d| d.child(self.tab_bar(window, cx)))
                            .child(
                                div()
                                    .id("page")
                                    .flex_1()
                                    .min_h_0()
                                    .m(px(PAGE_MARGIN))
                                    .rounded(px(PAGE_RADIUS))
                                    .overflow_hidden()
                                    .bg(page_color)
                                    .role(Role::TabPanel)
                                    .children(self.page(cx)),
                            ),
                    ),
            )
            .children(self.popup_view())
            .children(self.command_popup.view())
            .child(self.tooltips.clone())
    }
}

impl Focusable for Tabs {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.current() {
            Some(editor) => editor.focus_handle(cx),
            None => cx.focus_handle(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `keys` does with the focus in `contexts` (outermost first): the action's name.
    fn bound(keys: &'static str, contexts: &[&str]) -> Option<&'static str> {
        let mut bindings = bindings();
        bindings.extend(crate::sidebar::bindings());
        bindings.push(KeyBinding::new("tab", libnevis::editor::Tab, Some("Text")));
        let keymap = gpui::Keymap::new(bindings);
        let stack: Vec<gpui::KeyContext> = contexts.iter().map(|c| gpui::KeyContext::parse(c).unwrap()).collect();
        let (found, _) = keymap.bindings_for_input(&[gpui::Keystroke::parse(keys).unwrap()], &stack);
        found.first().map(|b| b.action().name())
    }

    #[test]
    fn tab_and_f6_reach_the_buttons_and_enter_presses_one() {
        assert_eq!(bound("tab", &["Tabs", "TabBar"]), Some("tabs::NextControl"));
        assert_eq!(bound("shift-tab", &["Tabs", "Sidebar"]), Some("tabs::PreviousControl"));
        // The note keeps Tab (it indents); F6 leaves it.
        assert_eq!(bound("tab", &["Tabs", "Editor", "Text"]), Some("libnevis::Tab"));
        assert_eq!(bound("f6", &["Tabs", "Editor", "Text"]), Some("tabs::NextRegion"));
        assert_eq!(bound("shift-f6", &["Tabs", "Editor", "Text"]), Some("tabs::PreviousRegion"));
        assert_eq!(bound("f6", &["Tabs", "TabBar", "Button"]), Some("tabs::NextRegion"));
        // A focused button takes Enter and Space itself, as a click, not the sidebar's Activate.
        assert_eq!(bound("enter", &["Tabs", "Sidebar"]), Some("sidebar::Activate"));
        assert_eq!(bound("enter", &["Tabs", "Sidebar", "Button"]), None);
        assert_eq!(bound("space", &["Tabs", "TabBar", "Button"]), None);
    }

    #[test]
    fn f6_goes_round_the_parts_from_the_one_with_the_focus() {
        assert_eq!(region_after(&[false, true, false], true), Some(2));
        assert_eq!(region_after(&[false, false, true], true), Some(0));
        assert_eq!(region_after(&[true, false, false], false), Some(2));
        assert_eq!(region_after(&[false, false], true), Some(0));
        assert_eq!(region_after(&[false, false], false), Some(1));
        assert_eq!(region_after(&[], true), None);
    }

    #[test]
    fn a_close_button_names_its_tab() {
        assert_eq!(close_label("notes.md"), "Close notes.md");
        assert_eq!(close_label("یادداشت.md, unsaved"), "Close یادداشت.md, unsaved");
    }

    /// A headless window of `count` empty tabs (no session kept), drawn once.
    fn with_tabs(count: usize, test: impl AsyncFnOnce(gpui::WindowHandle<Tabs>, &mut gpui::AsyncApp) + 'static) {
        session::disable();
        let ran = std::rc::Rc::new(std::cell::Cell::new(false));
        let to_end = ran.clone();
        gpui_platform::headless().run(move |cx| {
            libnevis::fonts::load(cx);
            cx.set_global(crate::theme::resolve(Path::new("/nonexistent"), false));
            cx.set_global(crate::prefs::Current(settings::get()));
            libnevis::bind_default_keys(cx, libnevis::keys::DEFAULT_CONTEXT).unwrap();
            bind_keys(cx);
            let bounds = gpui::Bounds::new(point(px(0.), px(0.)), gpui::size(px(900.), px(700.)));
            let options = gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() };
            let window = cx
                .open_window(options, |window, cx| {
                    cx.new(|cx| {
                        let mut tabs = Tabs::new(None, window, cx);
                        for _ in 0..count {
                            tabs.new_tab(window, cx);
                        }
                        tabs
                    })
                })
                .unwrap();
            cx.spawn(async move |cx| {
                draw(window, cx);
                test(window, cx).await;
                to_end.set(true);
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        assert!(ran.get(), "the headless app quit before the test ran to its end");
    }

    fn draw(window: gpui::WindowHandle<Tabs>, cx: &mut gpui::AsyncApp) {
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx)).unwrap();
    }

    fn keys(window: gpui::WindowHandle<Tabs>, strokes: &'static str, cx: &mut gpui::AsyncApp) {
        for stroke in strokes.split_whitespace() {
            let stroke = gpui::Keystroke::parse(stroke).unwrap();
            cx.update_window(window.into(), move |_, window, cx| window.dispatch_keystroke(stroke, cx))
            .unwrap();
            draw(window, cx);
        }
    }

    /// Enter pressed and released, as GPUI's keyboard click on a focused button needs.
    fn press_enter(window: gpui::WindowHandle<Tabs>, cx: &mut gpui::AsyncApp) {
        let keystroke = gpui::Keystroke::parse("enter").unwrap();
        for event in [
            gpui::PlatformInput::KeyDown(gpui::KeyDownEvent { keystroke: keystroke.clone(), is_held: false, prefer_character_input: false }),
            gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke: keystroke.clone() }),
        ] {
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_event(event, cx);
            })
            .unwrap();
        }
        draw(window, cx);
    }

    /// F6 goes tab bar, find bar, note, round again, landing on each part's first control;
    /// Shift+F6 back; from a find-bar button too. Tab in the tab bar stays in it.
    #[test]
    fn f6_moves_between_the_parts_of_the_window() {
        with_tabs(2, async |window, cx| {
            window
                .update(cx, |tabs, w, cx| {
                    let editor = tabs.current().unwrap().clone();
                    w.focus(&editor.focus_handle(cx), cx);
                })
                .unwrap();
            draw(window, cx);
            keys(window, "ctrl-f", cx);
            let at = |cx: &mut gpui::AsyncApp| {
                window
                    .update(cx, |tabs, w, cx| {
                        let editor = tabs.current().unwrap().read(cx);
                        let find = editor.find_bar_controls(cx);
                        if tabs.tabs[0].close_focus.is_focused(w) {
                            "first close"
                        } else if tabs.tabs.iter().any(|t| t.close_focus.is_focused(w)) || tabs.new_tab_focus.is_focused(w) || tabs.settings_focus.is_focused(w) {
                            "tab bar"
                        } else if find[0].is_focused(w) {
                            "find field"
                        } else if find.iter().any(|c| c.is_focused(w)) {
                            "find button"
                        } else if editor.focus_handle(cx).is_focused(w) {
                            "note"
                        } else {
                            "elsewhere"
                        }
                    })
                    .unwrap()
            };
            assert_eq!(at(cx), "find field");
            keys(window, "f6", cx);
            assert_eq!(at(cx), "note");
            keys(window, "f6", cx);
            assert_eq!(at(cx), "first close");
            keys(window, "tab", cx);
            assert_eq!(at(cx), "tab bar");
            // Round the bar's ×, ×, + and gear, and back to the first ×: never out of it.
            keys(window, "tab tab tab", cx);
            assert_eq!(at(cx), "first close");
            keys(window, "shift-tab", cx);
            assert_eq!(at(cx), "tab bar");
            keys(window, "f6", cx);
            assert_eq!(at(cx), "find field");
            keys(window, "tab", cx);
            assert_eq!(at(cx), "find button");
            keys(window, "f6", cx);
            assert_eq!(at(cx), "note");
            keys(window, "shift-f6 shift-f6", cx);
            assert_eq!(at(cx), "first close");
        });
    }

    /// Enter on a background tab's × closes it and leaves the focus on the × now in its place
    /// (or on the + after the last); on the front tab's ×, the note in front gets the focus.
    #[test]
    fn enter_on_a_background_close_button_keeps_the_focus_in_the_bar() {
        with_tabs(4, async |window, cx| {
            let focus_close = |ix: usize, cx: &mut gpui::AsyncApp| {
                window.update(cx, |tabs, w, cx| w.focus(&tabs.tabs[ix].close_focus, cx)).unwrap();
                draw(window, cx);
            };
            // The fourth tab is in front.
            focus_close(1, cx);
            press_enter(window, cx);
            window
                .update(cx, |tabs, w, _| {
                    assert_eq!((tabs.tabs.len(), tabs.active), (3, 2));
                    assert!(tabs.tabs[1].close_focus.is_focused(w), "on the next ×");
                })
                .unwrap();
            window.update(cx, |tabs, w, cx| tabs.select(0, w, cx)).unwrap();
            focus_close(2, cx);
            press_enter(window, cx);
            window
                .update(cx, |tabs, w, _| {
                    assert_eq!(tabs.tabs.len(), 2);
                    assert!(tabs.new_tab_focus.is_focused(w), "the last tab closed: on the +");
                })
                .unwrap();
            focus_close(0, cx);
            press_enter(window, cx);
            window
                .update(cx, |tabs, w, cx| {
                    assert_eq!(tabs.tabs.len(), 1);
                    assert!(tabs.current().unwrap().focus_handle(cx).is_focused(w), "the front tab closed: the note");
                })
                .unwrap();
        });
    }

    /// The draft name, and what was written and removed, after each step.
    fn run(
        steps: &[Option<u64>],
        start: (Option<String>, Option<u64>),
    ) -> (Option<String>, Vec<String>, Vec<String>) {
        let (mut draft, mut drafted) = start;
        let (mut written, mut removed) = (Vec::new(), Vec::new());
        for unsaved in steps {
            let due = update_draft((&mut draft, &mut drafted), *unsaved, |name| {
                removed.push(name.to_owned())
            });
            if let (Some(version), Some(name)) = (due, &draft) {
                written.push(name.clone());
                drafted = Some(version);
            }
        }
        (draft, written, removed)
    }

    #[test]
    fn unsaved_text_gets_a_draft_written_once_per_change() {
        // Typed (version 3), the caret moved (still 3), typed again (4).
        let (draft, written, removed) = run(&[None, Some(3), Some(3), Some(4)], (None, None));
        let name = draft.expect("a draft");
        assert!(session::is_draft_name(&name));
        assert_eq!(written, [name.clone(), name]);
        assert!(removed.is_empty());
    }

    #[test]
    fn a_saved_note_lets_its_draft_go() {
        let (draft, written, removed) = run(&[Some(1), None], (None, None));
        assert_eq!(draft, None);
        assert_eq!(removed, written);
    }

    #[test]
    fn a_draft_brought_back_is_written_again_only_once_its_text_changes() {
        let (draft, written, _) = run(&[Some(0)], (Some("77".into()), Some(0)));
        assert_eq!((draft.as_deref(), written.len()), (Some("77"), 0));
        let (_, written, _) = run(&[Some(0), Some(1)], (Some("77".into()), Some(0)));
        assert_eq!(written, ["77"]);
    }

    #[test]
    fn a_draft_not_written_is_tried_again() {
        let (mut draft, mut drafted) = (None, None);
        // The write failed: `drafted` stays unset, so the same version is due again.
        assert_eq!(update_draft((&mut draft, &mut drafted), Some(3), |_| {}), Some(3));
        assert_eq!(update_draft((&mut draft, &mut drafted), Some(3), |_| {}), Some(3));
        drafted = Some(3);
        assert_eq!(update_draft((&mut draft, &mut drafted), Some(3), |_| {}), None);
    }

    #[test]
    fn every_unsaved_tab_is_asked_about() {
        assert_eq!(to_ask([false, true, false, true, true]), [1, 3, 4]);
        assert!(to_ask([false, false]).is_empty());
    }

    #[test]
    fn the_tab_in_front_is_counted_among_the_tabs_kept() {
        // a, an empty new note (not kept), b.
        assert_eq!(kept_active(&[true, false, true], 0), 0);
        assert_eq!(kept_active(&[true, false, true], 2), 1);
        // The empty note in front: the tab after it, or the last.
        assert_eq!(kept_active(&[true, false, true], 1), 1);
        assert_eq!(kept_active(&[true, true, false], 2), 1);
        assert_eq!(kept_active(&[false], 0), 0);
        assert_eq!(kept_active(&[], 0), 0);
    }
}

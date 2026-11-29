//! The folder sidebar (Ctrl+B), as GTK nevis's `sidebar.rs`: a folder's subfolders and text
//! files as a tree, folders first, numbers by value (`nevis_core::listing`). Each folder is
//! read in the background when it is first opened, and read again when it changes on disk.
//! The tab in front's file is highlighted, its folders opened down to it.
//!
//! A click opens a file (Ctrl+click: in a new tab) or opens and closes a folder; with the tree
//! focused, Up and Down move, Right and Left open and close a folder, Enter opens.
//! shortcut: no row menu yet (new note here, rename, move to trash: GTK's right click); they
//! need the name prompt (ticket 14). Its width is fixed (GTK's pane can be dragged).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use futures::StreamExt;
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Hsla,
    KeyBinding, MouseButton, PathBuilder, Pixels, Point, Role, ScrollStrategy, SharedString,
    Task, UniformListScrollHandle, Window, actions, canvas, div, point, prelude::*, px,
    uniform_list,
};
use nevis_core::listing;
use notify::Watcher;

use crate::finder;
use crate::fonts;
use crate::theme::{Theme, hsla};
use libnevis::tooltip::{Tooltip, TooltipLayer, WithTooltip};

actions!(
    sidebar,
    [
        /// The row above.
        RowUp,
        /// The row below.
        RowDown,
        /// Opens the folder, or goes into it.
        Expand,
        /// Closes the folder, or goes to the one it is in.
        Collapse,
        /// Opens the file, or opens or closes the folder.
        Activate,
        /// The chosen row's menu: new note here, rename, move to trash.
        RowMenu,
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys(bindings());
}

pub(crate) fn bindings() -> Vec<KeyBinding> {
    let context = Some("Sidebar");
    vec![
        KeyBinding::new("up", RowUp, context),
        KeyBinding::new("down", RowDown, context),
        KeyBinding::new("right", Expand, context),
        KeyBinding::new("left", Collapse, context),
        KeyBinding::new("enter", Activate, context),
        KeyBinding::new("space", Activate, context),
        KeyBinding::new("shift-f10", RowMenu, context),
        KeyBinding::new("menu", RowMenu, context),
    ]
}

/// The width of the sidebar (GTK nevis's pane starts at 240).
pub const WIDTH: f32 = 240.;
/// How far each level of the tree is indented, and the room for a folder's arrow.
const INDENT: f32 = 14.;
const ARROW: f32 = 16.;
const ROW: f32 = 26.;

pub enum Event {
    /// Open the file, in a tab of its own when `new_tab`.
    Open { path: PathBuf, new_tab: bool },
    /// The "+" above the tree: a new note.
    NewNote,
    /// A row's menu, at the pointer (right-click) or by the row (Shift+F10).
    Menu { path: PathBuf, is_dir: bool, at: Option<Point<Pixels>> },
}

#[derive(Clone)]
struct Entry {
    name: String,
    path: PathBuf,
    is_dir: bool,
}

/// One folder's entries, as the sidebar shows them.
fn list(folder: &Path) -> Vec<Entry> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut listed: Vec<Entry> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            // Links to folders are listed as folders (as GTK's listing does).
            let is_dir = entry.path().is_dir();
            listing::shown(&name, is_dir, false).then(|| Entry { name, path: entry.path(), is_dir })
        })
        .collect();
    listed.sort_by(|a, b| listing::order((&a.name, a.is_dir), (&b.name, b.is_dir)));
    listed
}

/// What a row shows: the name, without ".md" (every note has it).
fn shown_name(entry: &Entry) -> &str {
    let name = entry.name.as_str();
    match name.len().checked_sub(3) {
        Some(cut) if !entry.is_dir && name.is_char_boundary(cut) && name[cut..].eq_ignore_ascii_case(".md") => &name[..cut],
        _ => name,
    }
}

pub struct Sidebar {
    root: PathBuf,
    focus: FocusHandle,
    /// Each folder's entries, as last read.
    listed: HashMap<PathBuf, Vec<Entry>>,
    /// The folders shown open.
    open: HashSet<PathBuf>,
    /// The highlighted row's file or folder.
    chosen: Option<PathBuf>,
    /// The rows as shown: each entry and its depth.
    rows: Vec<(usize, Entry)>,
    scroll: UniformListScrollHandle,
    /// Bring the chosen row into view once it is listed.
    reveal: bool,
    watcher: Option<notify::RecommendedWatcher>,
    /// The window's tooltips (the "+"'s).
    tooltips: Entity<TooltipLayer>,
    /// The new-note button's focus.
    new_focus: FocusHandle,
    _changes: Option<Task<()>>,
}

impl EventEmitter<Event> for Sidebar {}

impl Sidebar {
    pub fn new(root: PathBuf, tooltips: Entity<TooltipLayer>, cx: &mut Context<Self>) -> Self {
        let mut sidebar = Sidebar {
            root: root.clone(),
            // A tab stop: Tab and F6 come to its rows.
            focus: cx.focus_handle().tab_stop(true),
            new_focus: cx.focus_handle().tab_stop(true),
            listed: HashMap::new(),
            open: HashSet::new(),
            chosen: None,
            rows: Vec::new(),
            scroll: UniformListScrollHandle::new(),
            reveal: false,
            watcher: None,
            tooltips,
            _changes: None,
        };
        sidebar.follow_disk(cx);
        sidebar.read(vec![root], cx);
        sidebar
    }

    /// Reads `folders` in the background; the tree shows them when that's done.
    fn read(&mut self, folders: Vec<PathBuf>, cx: &mut Context<Self>) {
        if let Some(watcher) = self.watcher.as_mut() {
            for folder in folders.iter().filter(|f| !self.listed.contains_key(*f)) {
                if let Err(err) = watcher.watch(folder, notify::RecursiveMode::NonRecursive) {
                    eprintln!("nevis-gpui: {} not followed: {err}", folder.display());
                }
            }
        }
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(async move { folders.into_iter().map(|f| { let l = list(&f); (f, l) }).collect::<Vec<_>>() })
                .await;
            this.update(cx, |s, cx| {
                s.listed.extend(read);
                s.relayout(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Reads again the listed folders when something in them changes on disk.
    fn follow_disk(&mut self, cx: &mut Context<Self>) {
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            if event.is_ok_and(|e| !matches!(e.kind, notify::EventKind::Access(_))) {
                // The receiver is gone only with the sidebar.
                tx.unbounded_send(()).ok();
            }
        });
        match watcher {
            Ok(watcher) => self.watcher = Some(watcher),
            Err(err) => return eprintln!("nevis-gpui: the sidebar won't follow the disk: {err}"),
        }
        self._changes = Some(cx.spawn(async move |this, cx| {
            while rx.next().await.is_some() {
                // Programs often write in several steps; look once they are done.
                cx.background_executor().timer(std::time::Duration::from_millis(200)).await;
                while rx.try_recv().is_ok() {}
                let folders = this.update(cx, |s, _| s.listed.keys().cloned().collect::<Vec<_>>());
                let Ok(folders) = folders else { break };
                let read = cx
                    .background_spawn(async move { folders.into_iter().map(|f| { let l = list(&f); (f, l) }).collect::<Vec<_>>() })
                    .await;
                if this.update(cx, |s, cx| {
                    s.listed.extend(read);
                    s.relayout(cx);
                }).is_err() {
                    break;
                }
            }
        }));
    }

    /// The rows from the root down through the open folders.
    fn relayout(&mut self, cx: &mut Context<Self>) {
        fn walk(s: &Sidebar, folder: &Path, depth: usize, rows: &mut Vec<(usize, Entry)>) {
            for entry in s.listed.get(folder).into_iter().flatten() {
                rows.push((depth, entry.clone()));
                if entry.is_dir && s.open.contains(&entry.path) {
                    walk(s, &entry.path, depth + 1, rows);
                }
            }
        }
        let mut rows = Vec::new();
        walk(self, &self.root, 0, &mut rows);
        self.rows = rows;
        if self.reveal && let Some(ix) = self.chosen_row() {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Center);
            self.reveal = false;
        }
        cx.notify();
    }

    fn chosen_row(&self) -> Option<usize> {
        let chosen = self.chosen.as_ref()?;
        self.rows.iter().position(|(_, e)| &e.path == chosen)
    }

    /// Highlights `file`'s row, opening the folders down to it.
    pub fn select(&mut self, file: &Path, cx: &mut Context<Self>) {
        if self.chosen.as_deref() == Some(file) {
            return;
        }
        self.chosen = Some(file.to_owned());
        let Ok(below) = file.strip_prefix(&self.root) else { return cx.notify() };
        let mut unread = Vec::new();
        let mut folder = self.root.clone();
        for part in below.parent().into_iter().flat_map(Path::components) {
            folder.push(part);
            self.open.insert(folder.clone());
            if !self.listed.contains_key(&folder) {
                unread.push(folder.clone());
            }
        }
        self.reveal = true;
        if unread.is_empty() {
            self.relayout(cx);
        } else {
            self.read(unread, cx);
        }
    }

    fn toggle(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        if !self.open.remove(&folder) {
            self.open.insert(folder.clone());
            if !self.listed.contains_key(&folder) {
                return self.read(vec![folder], cx);
            }
        }
        self.relayout(cx);
    }

    fn activate(&mut self, ix: usize, new_tab: bool, cx: &mut Context<Self>) {
        let Some((_, entry)) = self.rows.get(ix).cloned() else { return };
        self.chosen = Some(entry.path.clone());
        if entry.is_dir {
            self.toggle(entry.path, cx);
        } else {
            cx.emit(Event::Open { path: entry.path, new_tab });
            cx.notify();
        }
    }

    /// Asks for row `ix`'s menu, the row chosen.
    fn menu(&mut self, ix: usize, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let Some((_, entry)) = self.rows.get(ix).cloned() else { return };
        self.chosen = Some(entry.path.clone());
        cx.emit(Event::Menu { path: entry.path, is_dir: entry.is_dir, at });
        cx.notify();
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let ix = match self.chosen_row() {
            Some(ix) => (ix as isize + by).clamp(0, self.rows.len() as isize - 1) as usize,
            None => 0,
        };
        if let Some((_, entry)) = self.rows.get(ix) {
            self.chosen = Some(entry.path.clone());
            self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    /// Right opens a closed folder, Left closes an open one or goes up to the folder it is in.
    fn expand(&mut self, open: bool, cx: &mut Context<Self>) {
        let Some(ix) = self.chosen_row() else { return self.step(0, cx) };
        let (depth, entry) = self.rows[ix].clone();
        if entry.is_dir && self.open.contains(&entry.path) != open {
            self.toggle(entry.path, cx);
        } else if open && entry.is_dir {
            self.step(1, cx);
        } else if !open && depth > 0 {
            self.chosen = entry.path.parent().map(Path::to_owned);
            cx.notify();
        }
    }

    fn row(&self, ix: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = &cx.global::<Theme>().colors;
        let (depth, entry) = &self.rows[ix];
        let (depth, is_dir) = (*depth, entry.is_dir);
        let open = is_dir && self.open.contains(&entry.path);
        let chosen = self.chosen.as_ref() == Some(&entry.path);
        let muted = finder::muted(cx);
        let icon = if is_dir || chosen { hsla(c.accent) } else { muted };
        let note = listing::is_note(&entry.name);
        let name = SharedString::from(shown_name(entry).to_owned());
        div()
            .id(("row", ix))
            .role(Role::TreeItem)
            .aria_label(name.clone())
            .aria_level(depth + 1)
            .aria_selected(chosen)
            .when(is_dir, |d| d.aria_expanded(open))
            .h(px(ROW))
            .w_full()
            .pl(px(4.))
            .pr(px(10.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(6.))
            .text_color(hsla(c.text))
            .cursor_pointer()
            .when(!chosen, |d| d.hover(|s| s.bg(hsla(c.text).opacity(0.05))))
            .when(chosen, |d| d.bg(hsla(c.accent).opacity(0.12)))
            .on_click(cx.listener(move |s, e: &gpui::ClickEvent, _, cx| s.activate(ix, e.modifiers().control, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(move |s, e: &gpui::MouseDownEvent, _, cx| s.menu(ix, Some(e.position), cx)))
            .child(
                canvas(|_, _, _| {}, move |bounds, _, window, _| lead(bounds.origin, bounds.size.height, depth, is_dir, open, muted, window))
                    .w(px(INDENT * depth as f32 + ARROW))
                    .h_full(),
            )
            .child(canvas(|_, _, _| {}, move |bounds, _, window, _| page_or_folder(bounds.origin, is_dir, open, note, icon, window)).size(px(16.)).flex_none())
            .child(div().flex_1().min_w_0().truncate().child(finder::text(name, hsla(c.text), None, cx)))
    }
}

/// Before a row's icon: a guide line for each level above it, and a folder's arrow.
fn lead(origin: Point<Pixels>, height: Pixels, depth: usize, is_dir: bool, open: bool, color: Hsla, window: &mut Window) {
    let at = |x: f32, y: f32| point(origin.x + px(x), origin.y + px(y));
    let mut guides = PathBuilder::stroke(px(1.));
    for level in 0..depth {
        let x = level as f32 * INDENT + ARROW / 2. + 0.5;
        guides.move_to(at(x, 0.));
        guides.line_to(point(origin.x + px(x), origin.y + height));
    }
    paint(guides, color.opacity(0.28), window);
    if !is_dir {
        return;
    }
    let (x, y) = (depth as f32 * INDENT + ARROW / 2., f32::from(height) / 2.);
    let mut arrow = PathBuilder::stroke(px(1.4));
    if open {
        arrow.move_to(at(x - 3.5, y - 1.75));
        arrow.line_to(at(x, y + 1.75));
        arrow.line_to(at(x + 3.5, y - 1.75));
    } else {
        arrow.move_to(at(x - 1.75, y - 3.5));
        arrow.line_to(at(x + 1.75, y));
        arrow.line_to(at(x - 1.75, y + 3.5));
    }
    paint(arrow, color.opacity(0.9), window);
}

/// A 16 px icon: a folder (open or closed) or a page; a note's page starts with a heading.
fn page_or_folder(origin: Point<Pixels>, is_dir: bool, open: bool, note: bool, color: Hsla, window: &mut Window) {
    let at = |x: f32, y: f32| point(origin.x + px(x), origin.y + px(y));
    let shape = |points: &[(f32, f32)], fill: f32, window: &mut Window| {
        let points: Vec<_> = points.iter().map(|&(x, y)| at(x, y)).collect();
        let mut inside = PathBuilder::fill();
        inside.add_polygon(&points, true);
        paint(inside, color.opacity(fill), window);
        let mut edge = PathBuilder::stroke(px(1.25));
        edge.add_polygon(&points, true);
        paint(edge, color, window);
    };
    if is_dir {
        let back = [(1.5, 13.5), (1.5, 3.0), (5.6, 2.5), (7.1, 4.0), (14.5, 4.0), (14.5, 13.5)];
        if open {
            let mut edge = PathBuilder::stroke(px(1.25));
            let back: Vec<_> = back[..5].iter().chain([&(14.5, 7.0)]).map(|&(x, y)| at(x, y)).collect();
            edge.add_polygon(&back, false);
            paint(edge, color, window);
            shape(&[(1.5, 13.5), (3.9, 7.0), (15.2, 7.0), (12.8, 13.5)], 0.3, window);
        } else {
            shape(&back, 0.22, window);
        }
        return;
    }
    shape(&[(3.0, 1.5), (9.5, 1.5), (13.0, 5.0), (13.0, 14.5), (3.0, 14.5)], 0.1, window);
    let mut lines = PathBuilder::stroke(px(1.1));
    lines.move_to(at(9.5, 1.5));
    lines.line_to(at(9.5, 5.0));
    lines.line_to(at(13.0, 5.0));
    lines.move_to(at(5.6, 11.2));
    lines.line_to(at(10.4, 11.2));
    if !note {
        lines.move_to(at(5.6, 8.4));
        lines.line_to(at(10.4, 8.4));
    }
    paint(lines, color, window);
    if note {
        let mut heading = PathBuilder::stroke(px(1.7));
        heading.move_to(at(5.6, 8.4));
        heading.line_to(at(8.8, 8.4));
        paint(heading, color, window);
    }
}

fn paint(path: PathBuilder, color: Hsla, window: &mut Window) {
    match path.build() {
        Ok(path) => window.paint_path(path, color),
        Err(err) => eprintln!("nevis-gpui: sidebar icon: {err}"),
    }
}

impl Focusable for Sidebar {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Sidebar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>();
        let c = &theme.colors;
        let (text, accent) = (hsla(c.text), hsla(c.accent));
        let muted = finder::muted(cx);
        let title = self.root.file_name().map(|n| n.to_string_lossy().to_uppercase()).unwrap_or_default();
        let header = div()
            .flex()
            .items_center()
            .pt(px(12.))
            .pb(px(6.))
            .pl(px(18.))
            .pr(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(muted)
                    .child(title),
            )
            .child(
                crate::theme::focus_button(div().id("sidebar-new"), &self.new_focus, accent.opacity(0.7))
                    .role(Role::Button)
                    .with_tooltip_label(&self.tooltips, Tooltip::new("New note").keys("Ctrl+N").focus(&self.new_focus))
                    // The focus ring's 2 px inside the room it had, and no taller.
                    .px(px(8.))
                    .my(px(-2.))
                    .rounded(px(8.))
                    .text_color(muted)
                    .cursor_pointer()
                    .hover(|s| s.text_color(text).bg(text.opacity(0.08)))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::NewNote)))
                    .child("+"),
            );
        let count = self.rows.len();
        let tree = uniform_list("sidebar-rows", count, cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
            range.map(|ix| div().w_full().px(px(8.)).child(s.row(ix, cx))).collect::<Vec<_>>()
        }))
        .track_scroll(&self.scroll)
        .flex_1();
        div()
            .id("sidebar")
            .key_context("Sidebar")
            .track_focus(&self.focus)
            .role(Role::Tree)
            .aria_label("Folder")
            .w(px(WIDTH))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(hsla(c.surface))
            .font(fonts::font(theme.body.clone(), FontWeight::NORMAL))
            .text_size(px(13.5))
            .border_r_1()
            // No line between the sidebar and the frame (GTK nevis's separator is the frame's colour).
            .border_color(gpui::transparent_black())
            .focus_visible(|s| s.border_color(accent.opacity(0.7)))
            .on_mouse_down(MouseButton::Left, cx.listener(|s, _, window, cx| window.focus(&s.focus, cx)))
            .on_action(cx.listener(|s, _: &RowUp, _, cx| s.step(-1, cx)))
            .on_action(cx.listener(|s, _: &RowDown, _, cx| s.step(1, cx)))
            .on_action(cx.listener(|s, _: &Expand, _, cx| s.expand(true, cx)))
            .on_action(cx.listener(|s, _: &Collapse, _, cx| s.expand(false, cx)))
            .on_action(cx.listener(|s, _: &RowMenu, _, cx| {
                if let Some(ix) = s.chosen_row() {
                    s.menu(ix, None, cx);
                }
            }))
            .on_action(cx.listener(|s, _: &Activate, _, cx| {
                if let Some(ix) = s.chosen_row() {
                    s.activate(ix, false, cx);
                }
            }))
            .child(header)
            .child(tree)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_lists_folders_first_then_text_files_by_number() {
        let root = std::env::temp_dir().join(format!("nevis-sidebar-{}", std::process::id()));
        std::fs::create_dir_all(root.join("زبان")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        for name in ["note10.md", "note2.md", "photo.png", "todo.txt", ".draft.md"] {
            std::fs::write(root.join(name), "").unwrap();
        }
        let names: Vec<String> = list(&root).iter().map(|e| shown_name(e).to_owned()).collect();
        assert_eq!(names, ["زبان", "note2", "note10", "todo.txt"]);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

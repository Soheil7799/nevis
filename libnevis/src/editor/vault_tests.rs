//! The editor with a host's `Vault` and with none, in a headless GPUI window (no display
//! server). The vault here is in memory: nothing is read from disk.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::{AppContext, AsyncApp, Bounds, WindowBounds, WindowHandle, WindowOptions, point, px, size};
use nevis_core::style::Block;

use super::Editor;
use crate::blocks::Drawing;
use crate::vault::{Linked, Listing, Note, Vault};
use crate::{Options, Style};

/// Two notes, "Plans.md" (headings "Budget" and "Dates", tag "trip") and "Other.md".
struct Fake;

const PLANS: &str = "# Budget\nA lot.\n## Dates\nJune.\n";

impl Vault for Fake {
    fn root(&self, _note: Option<&Path>) -> Option<PathBuf> {
        Some(PathBuf::from("/fake"))
    }
    fn listing(&self, _note: Option<&Path>) -> Listing {
        let note = |path: &str| Note { path: path.to_owned(), tags: vec!["trip".to_owned()], ..Note::default() };
        Listing { files: vec!["Plans.md".to_owned(), "Other.md".to_owned()], notes: vec![note("Plans.md"), note("Other.md")], days: Vec::new() }
    }
    fn resolve(&self, link: &str, _note: Option<&Path>) -> Option<PathBuf> {
        (link == "Plans.md").then(|| PathBuf::from("/fake/Plans.md"))
    }
    fn read(&self, path: &Path) -> Option<String> {
        (path == Path::new("/fake/Plans.md")).then(|| PLANS.to_owned())
    }
    fn backlinks(&self, _note: &Path, _text: &str) -> Vec<Linked> {
        Vec::new()
    }
}

/// Runs `test` on an editor of a new note in a headless window, then quits.
fn with_editor(test: impl AsyncFnOnce(WindowHandle<Editor>, &mut AsyncApp) + 'static) {
    gpui_platform::headless().run(move |cx| {
        let style = Style::from_colors(gpui::white(), gpui::black(), gpui::blue());
        let bounds = Bounds { origin: point(px(0.), px(0.)), size: size(px(800.), px(600.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        let window = cx
            .open_window(options, |window, cx| cx.new(|cx| Editor::new(PathBuf::new(), "", None, style, Options::default(), window, cx)))
            .unwrap();
        cx.spawn(async move |cx| {
            test(window, cx).await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

/// `text` typed in, the caret at its end; what completes there, once the vault has answered.
async fn offers(window: WindowHandle<Editor>, text: &str, cx: &mut AsyncApp) -> Vec<String> {
    window
        .update(cx, |editor, _, cx| {
            let end = editor.rope.len_bytes();
            editor.apply(0..end, text, false);
            editor.place(text.len(), false);
            editor.look_for_completion(cx);
        })
        .unwrap();
    // The vault is asked in the background: waited for, up to half a second.
    let mut found = Vec::new();
    for _ in 0..20 {
        cx.background_executor().timer(Duration::from_millis(25)).await;
        found = window
            .update(cx, |editor, _, cx| {
                editor.look_for_completion(cx);
                editor.complete.offers.iter().map(|o| o.label.clone()).collect()
            })
            .unwrap();
        if !found.is_empty() {
            break;
        }
    }
    found
}

/// The embed `![[Plans]]` drawn, once the vault has found it: whether it was.
async fn embed_drawn(window: WindowHandle<Editor>, cx: &mut AsyncApp) -> bool {
    let source = "![[Plans]]";
    window
        .update(cx, |editor, _, cx| {
            editor.find("Plans.md");
            editor.look_up(cx);
        })
        .unwrap();
    for _ in 0..20 {
        cx.background_executor().timer(Duration::from_millis(25)).await;
        if window.update(cx, |editor, _, _| editor.reading.finding.is_none()).unwrap() {
            break;
        }
    }
    window
        .update(cx, |editor, window, _| {
            let end = editor.rope.len_bytes();
            editor.apply(0..end, source, false);
            let drawn = editor.drawing(Block::Embed, &(0..source.chars().count()), px(600.), window);
            drawn.is_some_and(|d| matches!(*d, Drawing::Embed(..)))
        })
        .unwrap()
}

#[test]
fn a_vault_completes_links_tags_and_headings_and_draws_embeds() {
    with_editor(async |window, cx| {
        window.update(cx, |editor, _, cx| editor.set_vault(Some(Arc::new(Fake)), cx)).unwrap();
        let links = offers(window, "See [[Pla", cx).await;
        assert_eq!(links.first().map(String::as_str), Some("Plans"), "{links:?}");
        assert_eq!(offers(window, "#tr", cx).await, ["#trip"]);
        assert_eq!(offers(window, "[[Plans#Da", cx).await, ["Dates"]);
        assert!(embed_drawn(window, cx).await);
    });
}

#[test]
fn a_link_completed_in_auto_closed_brackets_is_closed_once() {
    use gpui::{Action, EntityInputHandler, Focusable};
    with_editor(async |window, cx| {
        window
            .update(cx, |editor, window, cx| {
                window.focus(&editor.focus_handle(cx), cx);
                editor.set_vault(Some(Arc::new(Fake)), cx);
                for key in ["[", "[", "Pla"] {
                    editor.replace_text_in_range(None, key, window, cx);
                }
                assert_eq!(editor.text(), "[[Pla]]", "both brackets auto-closed");
            })
            .unwrap();
        for _ in 0..20 {
            cx.background_executor().timer(Duration::from_millis(25)).await;
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx)).unwrap();
            if window.read_with(cx, |editor, _| !editor.complete.offers.is_empty()).unwrap() {
                break;
            }
        }
        window
            .update(cx, |_, window, cx| window.dispatch_action(super::complete::CompleteAccept.boxed_clone(), cx))
            .unwrap();
        window
            .read_with(cx, |editor, _| assert_eq!((editor.text(), editor.cursor()), ("[[Plans]]".to_owned(), 9)))
            .unwrap();
    });
}

#[test]
fn a_composition_is_one_undo_step_and_undo_puts_back_the_caret_end() {
    use super::{Backspace, Redo, Undo};
    use gpui::EntityInputHandler;
    with_editor(async |window, cx| {
        window
            .update(cx, |editor, window, cx| {
                editor.replace_text_in_range(None, "a", window, cx);
                // Composition updates are not steps; the commit is one.
                editor.replace_and_mark_text_in_range(None, "n", None, window, cx);
                editor.replace_and_mark_text_in_range(None, "ni", None, window, cx);
                editor.replace_text_in_range(None, "に", window, cx);
                assert_eq!(editor.text(), "aに");
                editor.undo(&Undo, window, cx);
                assert_eq!(editor.text(), "a");
                // A caret the IME sets, even where it was, ends the typing step.
                editor.replace_text_in_range(None, "b", window, cx);
                editor.set_selected_text_range(2..2, window, cx);
                editor.replace_text_in_range(None, "c", window, cx);
                editor.undo(&Undo, window, cx);
                assert_eq!(editor.text(), "ab");
                // A selection made right to left, deleted: undo selects it again with the caret
                // at its start; redo puts the caret where the deletion left it.
                editor.select(2, 0, cx);
                editor.backspace(&Backspace, window, cx);
                assert_eq!(editor.text(), "");
                editor.undo(&Undo, window, cx);
                assert_eq!((editor.sel.clone(), editor.cursor()), (0..2, 0));
                editor.redo(&Redo, window, cx);
                assert_eq!(editor.sel, 0..0);
            })
            .unwrap();
    });
}

#[test]
fn with_no_vault_links_complete_to_nothing_and_embeds_show_as_written() {
    with_editor(async |window, cx| {
        assert!(offers(window, "See [[Pla", cx).await.is_empty());
        assert!(offers(window, "[[Plans#Da", cx).await.is_empty());
        // The note's own headings still complete, and callouts.
        assert_eq!(offers(window, "# Budget\n[[#Bu", cx).await, ["Budget"]);
        assert!(!offers(window, "> [!no", cx).await.is_empty());
        assert!(!embed_drawn(window, cx).await);
        // Drawn whole, rendered (where backlinks would be looked for): nothing to ask, no panic.
        window.update(cx, |editor, _, cx| editor.set_reading(true, cx)).unwrap();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx)).unwrap();
    });
}

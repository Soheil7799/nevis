//! A host that is not nevis: its own `Style` (colours and fonts nevis doesn't have), default
//! `Options`, no `Vault` and no settings. Typed into through the keys, then saved through the
//! library's own helper. Hosted in a headless GPUI window; the note is a new file in a fresh
//! temporary folder.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{AppContext, Bounds, Focusable, Keystroke, WindowBounds, WindowOptions, point, px, size};
use libnevis::editor::{Editor, Event};
use libnevis::{Options, Style};

#[test]
fn a_host_that_is_not_nevis_types_and_saves() {
    let dir = std::env::temp_dir().join(format!("libnevis-host-test-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("note.md");
    let seen: Rc<RefCell<Vec<Event>>> = Rc::default();
    let read: Rc<RefCell<Vec<(String, bool)>>> = Rc::default();
    let (heard, kept, file) = (seen.clone(), read.clone(), path.clone());
    gpui_platform::headless().run(move |cx| {
        libnevis::init(cx);
        libnevis::bind_default_keys(cx, "HostNote").unwrap();
        let style = Style::from_colors(gpui::rgb(0x202020).into(), gpui::rgb(0xe0e0e0).into(), gpui::rgb(0xff8800).into())
            .with_fonts("Host Sans", "Host Mono");
        let options = Options::default().with_key_context("HostNote");
        let bounds = Bounds { origin: point(px(0.), px(0.)), size: size(px(800.), px(600.)) };
        let window_options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        let window = cx
            .open_window(window_options, |window, cx| cx.new(|cx| Editor::new(file, "", None, style, options, window, cx)))
            .unwrap();
        let editor = window.entity(cx).unwrap();
        cx.subscribe(&editor, move |_, event: &Event, _| heard.borrow_mut().push(event.clone())).detach();
        cx.spawn(async move |cx| {
            cx.update_window(window.into(), |_, window, cx| {
                window.focus(&editor.focus_handle(cx), cx);
                // The input handler is set while drawing.
                window.draw(cx).clear(cx);
                for keys in ["h", "i"] {
                    window.dispatch_keystroke(Keystroke::parse(keys).unwrap(), cx);
                }
            })
            .unwrap();
            window
                .update(cx, |editor, window, cx| {
                    kept.borrow_mut().push((editor.text(), editor.is_modified()));
                    assert!(editor.save_now(window, cx));
                    kept.borrow_mut().push((editor.text(), editor.is_modified()));
                })
                .unwrap();
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert_eq!(*read.borrow(), [("hi".to_owned(), true), ("hi".to_owned(), false)]);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "hi");
    let seen = seen.borrow();
    for wanted in [Event::Edited, Event::DirtyChanged(true)] {
        assert!(seen.contains(&wanted), "no {wanted:?} in {seen:?}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The no-globals, no-environment, no-side-effects rules, checked in the source: a host's own
/// globals, settings and URL opening stay its own. Comments are skipped; the exceptions are
/// listed in `ALLOWED`.
#[test]
fn the_library_reads_no_environment_and_has_no_globals() {
    const BANNED: &[&str] = &[
        "impl Global",
        "impl gpui::Global",
        "set_global",
        "default_global",
        "std::env",
        "env::var",
        "config_home",
        "open_url",
    ];
    // (file, the line's text): each one justified.
    const ALLOWED: &[(&str, &str)] = &[
        // Only in the `bench` feature's build (the line above it says so).
        ("bench.rs", "return std::env::var(name).ok();"),
    ];
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut hits = Vec::new();
    let mut stack = vec![src.clone()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let name = path.strip_prefix(&src).unwrap().to_string_lossy().into_owned();
            // Unit tests only (`#[cfg(test)] mod vault_tests;` in editor.rs).
            if name.ends_with("_tests.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for (ix, line) in text.lines().enumerate() {
                // A file's unit tests are its last module: nothing after it counts.
                if line.starts_with("mod tests") {
                    break;
                }
                let code = line.trim();
                if code.starts_with("//") || ALLOWED.contains(&(name.as_str(), code)) {
                    continue;
                }
                if let Some(word) = BANNED.iter().find(|word| code.contains(*word)) {
                    hits.push(format!("{name}:{}: {word}", ix + 1));
                }
            }
        }
    }
    assert!(hits.is_empty(), "{hits:#?}");
}

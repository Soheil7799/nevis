//! The smallest host: one window, one `libnevis::Editor`, no settings and no vault.
//!
//! ```sh
//! cargo run -p libnevis --example embed -- some.md
//! ```
//!
//! With no path it opens a sample note, not saved anywhere. Ctrl+S saves a file given on the
//! command line; links and web addresses clicked are printed, never opened.
//! `LIBNEVIS_EMBED_APP_ID` sets the Wayland app id (`dev.shirvani.LibnevisEmbed` by default).

use std::path::PathBuf;

use gpui::{App, Bounds, Context, Entity, Focusable, Window, WindowBounds, WindowOptions, div, prelude::*, px, size};
use libnevis::editor::{Editor, Event};
use libnevis::{Options, Style};

/// The page behind the note: the editor draws on the host's background.
const BACKGROUND: u32 = 0x1e1e2e;

const SAMPLE: &str = "# libnevis\n\nA note in the **embed** example. Type here.\n\n- [ ] a task\n- a [[Link]] and <https://example.invalid>\n";

/// The window's root: the editor, and what the host does with its events.
struct Embed {
    editor: Entity<Editor>,
}

impl Embed {
    fn new(path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (path, text, stamp) = match path {
            Some(path) => {
                // The stamp first: a change made after it is noticed, not lost.
                let stamp = libnevis::file::stamp(&path);
                let text = match std::fs::read_to_string(&path) {
                    Ok(text) => text,
                    // A new file: the editor writes it on the first save.
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
                    Err(err) => {
                        eprintln!("embed: {}: {err}", path.display());
                        std::process::exit(1);
                    }
                };
                (path, text, stamp)
            }
            None => (PathBuf::new(), SAMPLE.to_owned(), None),
        };
        // A host's own colours; `Style::default()` is nevis's dark look.
        let style = Style::from_colors(gpui::rgb(BACKGROUND).into(), gpui::rgb(0xcdd6f4).into(), gpui::rgb(0x89b4fa).into());
        let editor = cx.new(|cx| Editor::new(path, &text, stamp, style, Options::default(), window, cx));
        cx.subscribe_in(&editor, window, Self::on_event).detach();
        window.focus(&editor.focus_handle(cx), cx);
        Embed { editor }
    }

    fn on_event(&mut self, editor: &Entity<Editor>, event: &Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::SaveRequested => {
                editor.update(cx, |editor, cx| editor.save_now(window, cx));
            }
            Event::SaveAsRequested { .. } => println!("save as: no path (run with a file to save)"),
            Event::OpenUrl(url) => println!("open url: {url}"),
            Event::Link { target, heading, .. } => println!("link: {target} {heading:?}"),
            Event::CloseRequested => window.remove_window(),
            _ => {}
        }
    }
}

impl Render for Embed {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(gpui::rgb(BACKGROUND)).child(self.editor.clone())
    }
}

fn main() {
    let path = std::env::args_os().nth(1).map(PathBuf::from);
    let app_id = std::env::var("LIBNEVIS_EMBED_APP_ID").unwrap_or_else(|_| "dev.shirvani.LibnevisEmbed".into());
    gpui_platform::application().run(move |cx: &mut App| {
        libnevis::init(cx);
        libnevis::fonts::load(cx);
        if let Err(err) = libnevis::bind_default_keys(cx, libnevis::keys::DEFAULT_CONTEXT) {
            eprintln!("embed: {err}");
        }
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let bounds = Bounds::centered(None, size(px(800.), px(600.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            app_id: Some(app_id),
            ..Default::default()
        };
        if let Err(err) = cx.open_window(options, |window, cx| cx.new(|cx| Embed::new(path, window, cx))) {
            eprintln!("embed: no window: {err}");
            cx.quit();
        }
    });
}

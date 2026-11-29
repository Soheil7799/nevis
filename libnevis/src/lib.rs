//! A Markdown and text editor for GPUI apps: one note's text, drawn and edited, in a window
//! the host owns, with right-to-left (Persian, Arabic) text and IME, Live Preview of Markdown,
//! a rendered view, find and replace, completion, spell checking and code colours. Its parts
//! are usable alone too: a text input ([`input`]), tooltips ([`tooltip`]), scrollbars
//! ([`scrollbar`]), selectable read-only text ([`select`]) and bidi helpers ([`bidi`],
//! [`words`]).
//!
//! The host supplies the look ([`Style`]), the behaviour ([`Options`], with its own commands for
//! the note's menu) and the notes around the open one ([`Vault`], optional); every effect
//! outside the editor comes back as an [`editor::Event`]. The library has no globals and reads
//! no settings file or environment variable (outside the `bench` feature's timing runs).
//! Fallible functions return [`Error`].
//!
//! ```no_run
//! use gpui::{App, AppContext as _};
//! use libnevis::{Options, Style, editor::Editor};
//!
//! fn open(window: &mut gpui::Window, cx: &mut App) -> gpui::Entity<Editor> {
//!     libnevis::init(cx);
//!     libnevis::bind_default_keys(cx, "Editor").expect("a valid key context");
//!     let path = "note.md".into();
//!     cx.new(|cx| Editor::new(path, "# Hello\n", None, Style::default(), Options::default(), window, cx))
//! }
//! ```
//!
//! `examples/embed.rs` is a whole host in about 100 lines. The README explains threading, saving
//! and sharing GPUI with the host; CHANGELOG.md lists each version's API changes.
//!
//! Cargo features, all on by default and additive: `preview` (Live Preview's drawing, pictures,
//! embeds and the rendered view), `diagrams` (Mermaid; turns on `preview`), `spell` (spell
//! checking), `syntax` (code colours) and `vault` (`Editor::set_vault`: links, completion and
//! backlinks through the host's `Vault`). With any of them off the editor still edits text,
//! without that part.
//!
//! Modules hidden from these docs (`blocks`, `lines`, `markdown`, …) are the editor's inner
//! parts, public for nevis's own app only: they are not part of the stable API.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod a11y;
#[doc(hidden)]
pub mod aids;
pub mod autoscroll;
#[doc(hidden)]
pub mod bench;
pub mod bidi;
#[doc(hidden)]
pub mod blocks;
pub mod caret;
#[doc(hidden)]
pub mod clock;
#[cfg(feature = "diagrams")]
#[doc(hidden)]
pub mod diagrams;
pub mod editor;
mod error;
pub mod file;
pub mod fonts;
#[doc(hidden)]
pub mod gutter;
pub mod history;
pub mod input;
pub mod keys;
#[doc(hidden)]
pub mod lines;
#[doc(hidden)]
pub mod markdown;
mod motion;
mod options;
#[doc(hidden)]
pub mod rendered;
pub mod scrollbar;
pub mod select;
#[doc(hidden)]
pub mod syntax;
pub mod theme;
pub mod tooltip;
pub mod vault;
pub mod words;

pub use error::Error;
pub use keys::{bind_default_keys, init};
pub use options::{MenuItem, Options};
pub use theme::Style;
pub use vault::Vault;
/// The core crate whose types appear in this API (`palettes::Palette` for
/// [`Style::from_palette`], `disk::Stamp`, `vault::Note`), so a host uses the same version.
pub use nevis_core;

/// Runs `test` in a headless GPUI app on what `open` made in it (a window, an entity), then
/// quits. Fails when the app quit before `test` ran to its end, and aborts the test binary
/// when it has not quit within 60 s (a missed quit would otherwise hang every test after it).
#[cfg(test)]
pub(crate) fn headless<T: 'static>(
    open: impl FnOnce(&mut gpui::App) -> T + 'static,
    test: impl AsyncFnOnce(T, &mut gpui::AsyncApp) + 'static,
) {
    use std::sync::mpsc;
    let (alive, watched) = mpsc::channel::<()>();
    let watchdog = std::thread::spawn(move || {
        // Disconnected once the app has quit (or the test panicked): nothing to do.
        if watched.recv_timeout(std::time::Duration::from_secs(60)) == Err(mpsc::RecvTimeoutError::Timeout) {
            eprintln!("libnevis test: the headless app did not quit within 60 s");
            std::process::abort();
        }
    });
    let ran = std::rc::Rc::new(std::cell::Cell::new(false));
    let to_end = ran.clone();
    gpui_platform::headless().run(move |cx| {
        let opened = open(cx);
        cx.spawn(async move |cx| {
            test(opened, cx).await;
            to_end.set(true);
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    drop(alive);
    watchdog.join().ok();
    assert!(ran.get(), "the headless app quit before the test ran to its end");
}

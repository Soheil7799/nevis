//! libnevis: nevis's GPUI editor as a library. The prose editor (`editor.rs`: one rope buffer,
//! bidi, IME, Live Preview of Markdown and its blocks, find, completion, spelling) and the parts
//! it is made of. nevis-editor (`app/`) hosts it in its tabs.
//!
//! shortcut: libnevis 01 extracted it as it was, so every module is public; later tickets give
//! it a small API.
//!
//! Its look comes from the host (`Style`), its behaviour too (`Options`, with the host's own
//! commands for the note's menu), and the notes around the open one (`Vault`, optional: the
//! editor reads no other note itself); the timing runs (`bench`, the `bench` feature) read the
//! environment, and only in that build. Fallible functions return `Error`.
//!
//! Cargo features, all on by default and additive: `preview` (Live Preview's drawing, pictures,
//! embeds and the rendered view), `diagrams` (Mermaid; turns on `preview`), `spell` (spell
//! checking), `syntax` (code colours) and `vault` (`Editor::set_vault`: links, completion and
//! backlinks through the host's `Vault`). With any of
//! them off the editor still edits text, without that part.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod a11y;
pub mod aids;
pub mod autoscroll;
pub mod bench;
pub mod bidi;
pub mod blocks;
pub mod caret;
pub mod clock;
#[cfg(feature = "diagrams")]
pub mod diagrams;
pub mod editor;
mod error;
pub mod file;
pub mod fonts;
pub mod gutter;
pub mod history;
pub mod input;
pub mod keys;
pub mod lines;
pub mod markdown;
mod motion;
mod options;
pub mod rendered;
pub mod scrollbar;
pub mod select;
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

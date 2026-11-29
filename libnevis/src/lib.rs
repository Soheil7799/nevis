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

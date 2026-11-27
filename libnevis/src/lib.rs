//! libnevis: nevis's GPUI editor as a library. The prose editor (`editor.rs`: one rope buffer,
//! bidi, IME, Live Preview of Markdown and its blocks, find, completion, spelling) and the parts
//! it is made of. nevis-editor (`app/`) hosts it in its tabs.
//!
//! shortcut: libnevis 01 extracted it as it was, so every module is public; later tickets give
//! it a small API.
//!
//! Its look comes from the host (`Style`), its behaviour too (`Options`), and the notes around
//! the open one (`Vault`, optional: the editor reads no other note itself); the timing runs
//! (`bench`, the `bench` feature) read the environment, and only in that build.

pub mod aids;
pub mod bench;
pub mod bidi;
pub mod blocks;
pub mod clock;
pub mod diagrams;
pub mod editor;
pub mod field;
pub mod file;
pub mod fonts;
pub mod gutter;
pub mod history;
pub mod keys;
pub mod lines;
pub mod markdown;
mod options;
pub mod rendered;
pub mod syntax;
pub mod theme;
pub mod vault;
pub mod words;

pub use keys::{bind_default_keys, init};
pub use options::Options;
pub use theme::Style;
pub use vault::Vault;

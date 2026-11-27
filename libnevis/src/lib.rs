//! libnevis: nevis's GPUI editor as a library. The prose editor (`editor.rs`: one rope buffer,
//! bidi, IME, Live Preview of Markdown and its blocks, find, completion, spelling) and the parts
//! it is made of. nevis-editor (`app/`) hosts it in its tabs.
//!
//! shortcut: libnevis 01 extracted it as it was, so every module is public and the editor still
//! reads nevis's `theme::Theme` global; later tickets give it a small API. Its behaviour comes
//! from the host (`Options`); the timing runs (`bench`, the `bench` feature) read the
//! environment, and only in that build.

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
pub mod lines;
pub mod markdown;
mod options;
pub mod rendered;
pub mod syntax;
pub mod theme;
pub mod words;

pub use options::Options;

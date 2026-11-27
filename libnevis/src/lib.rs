//! libnevis: nevis's GPUI editor as a library. The prose editor (`editor.rs`: one rope buffer,
//! bidi, IME, Live Preview of Markdown and its blocks, find, completion, spelling) and the parts
//! it is made of. nevis-editor (`app/`) hosts it in its tabs.
//!
//! shortcut: libnevis 01 extracted it as it was, so every module is public and the editor still
//! reads nevis's settings global (`prefs::Current`) and its environment (`devhooks`,
//! `bench`); later tickets give it a small API.

pub mod aids;
pub mod bench;
pub mod bidi;
pub mod blocks;
pub mod clock;
pub mod devhooks;
pub mod diagrams;
pub mod editor;
pub mod field;
pub mod file;
pub mod fonts;
pub mod gutter;
pub mod history;
pub mod lines;
pub mod markdown;
pub mod prefs;
pub mod rendered;
pub mod syntax;
pub mod theme;
pub mod words;

pub use theme::Style;

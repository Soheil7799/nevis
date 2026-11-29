//! nevis's toolkit-free core, shared by the GTK app and nevis-gpui: Markdown parsing and the
//! spans Live Preview styles, Obsidian's additions, diagram parsing and layout, themes,
//! settings, the session and other remembered state. No GTK, GLib or Pango here.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod anchors;
pub mod attachments;
pub mod backlinks;
pub mod classes;
pub mod color;
pub mod complete;
pub mod daily;
pub mod disk;
pub mod flowchart;
pub mod fuzzy;
pub mod gantt;
pub mod gtkcolors;
pub mod links;
pub mod listing;
pub mod lists;
pub mod markdown;
pub mod math;
pub mod names;
pub mod obsidian;
pub mod outline;
pub mod palettes;
pub mod positions;
pub mod sequence;
pub mod session;
pub mod search;
pub mod settings;
pub mod state;
pub mod style;
pub mod tables;
pub mod templates;
pub mod trash;
pub mod vault;
pub mod words;

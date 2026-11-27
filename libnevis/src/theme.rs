//! The colours and fonts the editor draws in: nevis's `Theme`, a global the host sets (nevis-editor
//! reads it from nevis's files and follows them, `app/src/theme.rs`).
//!
//! shortcut: libnevis 03, a global of nevis's own; the host is to hand the editor a `Style`.

use gpui::{App, Global, Hsla, Rgba, SharedString};
use nevis_core::color::Rgb;
use nevis_core::palettes::{Colors, Palette};

pub const DEFAULT_BODY: &str = "Inter";
pub const DEFAULT_MONO: &str = "JetBrains Mono";

/// The page panel's corners (GTK nevis's `.nevis-island`), which the find bar's top follows.
pub const PAGE_RADIUS: f32 = 12.;

/// The colours and fonts in use (a global, set at start and on every change).
#[derive(Clone, Debug)]
pub struct Theme {
    pub palette: Palette,
    pub colors: Colors,
    pub body: SharedString,
    pub mono: SharedString,
}

impl Global for Theme {}

impl Theme {
    /// Whether `other` draws differently (Colors follows from the palette).
    pub fn same_as(&self, other: &Theme) -> bool {
        self.palette == other.palette && self.body == other.body && self.mono == other.mono
    }
}

/// nevis's colour as GPUI's.
pub fn hsla(c: Rgb) -> Hsla {
    Rgba {
        r: c.r as f32,
        g: c.g as f32,
        b: c.b as f32,
        a: c.a as f32,
    }
    .into()
}

/// The dimmed text colour of the popups (the tab bar's).
pub fn muted(cx: &App) -> gpui::Hsla {
    let c = &cx.global::<Theme>().colors;
    hsla(
        c.text
            .mix(c.surface, 0.32)
            .readable_on(c.surface, 4.5)
            .readable_on(c.background, 4.5),
    )
}

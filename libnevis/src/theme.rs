//! The colours and fonts the editor draws in: a [`Style`] the host hands it
//! ([`Editor::new`](crate::editor::Editor::new), [`Editor::set_style`](crate::editor::Editor::set_style)).
//! nevis-editor makes one from nevis's theme (`app/src/theme.rs`); another host from its own
//! colours ([`Style::from_colors`]).

use gpui::{Hsla, Pixels, Rgba, SharedString, px};
use nevis_core::color::Rgb;
use nevis_core::palettes::{self, Colors, Palette};
use crate::caret::CaretBlink;

/// The text font unless the host names one.
pub const DEFAULT_BODY: &str = "Inter";
/// The code font unless the host names one.
pub const DEFAULT_MONO: &str = "JetBrains Mono";

/// How the editor looks: its colours, fonts, text size and the corners of the page it sits on.
///
/// Every colour the editor paints (headings, links, code, quotes, selection, syntax and the rest)
/// is derived from a palette as GTK nevis does (`nevis_core::palettes::Colors::from`), each made
/// readable on the background it is painted on.
///
/// From a host's own few colours (as loom's theme):
///
/// ```
/// use gpui::rgb;
/// use libnevis::Style;
///
/// let style = Style::from_colors(rgb(0x1e1e2e).into(), rgb(0xcdd6f4).into(), rgb(0x89b4fa).into())
///     .with_surface(rgb(0x181825).into())
///     .with_quiet(rgb(0x7f849c).into())
///     .with_line(rgb(0x313244).into())
///     .with_error(rgb(0xf38ba8).into())
///     .with_warning(rgb(0xf9e2af).into())
///     .with_success(rgb(0xa6e3a1).into())
///     .with_fonts("Inter", "JetBrains Mono");
/// # let _ = style;
/// ```
///
/// loom's theme fields map as: `pane` the background, `fg` the text, `accent` the accent (also
/// links and the selection's tint), `sidebar` (or `bubble`) the surface, `quiet` the quiet
/// colour, `line` the line colour, `err` the error, `wait` the warning, `ok` the success.
/// `window` and `on_accent` have no part in the editor (it draws inside the pane, and ticks a
/// done task in the background colour).
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    palette: Palette,
    line: Option<Rgb>,
    pub(crate) colors: Colors,
    pub(crate) body: SharedString,
    pub(crate) mono: SharedString,
    pub(crate) text_size: Pixels,
    pub(crate) line_height: f32,
    pub(crate) radius: Pixels,
    caret_blink: CaretBlink,
}

impl Style {
    /// Every colour from nevis's `palette` (`nevis_core::palettes`), in Inter and JetBrains Mono
    /// at 16 px.
    pub fn from_palette(palette: &Palette) -> Style {
        Style {
            palette: palette.clone(),
            line: None,
            colors: Colors::from(palette),
            body: DEFAULT_BODY.into(),
            mono: DEFAULT_MONO.into(),
            text_size: px(16.),
            line_height: 1.6,
            radius: px(12.),
            caret_blink: CaretBlink::default(),
        }
    }

    /// Every colour from three. The surface (popups, code blocks) is the background tinted
    /// towards the text, the quiet colour (comments, placeholders) the text faded halfway into the
    /// background, lines a fainter fade, and links and the selection's tint the accent. Syntax
    /// and Markdown roles take the accent's lightness and colourfulness at their usual hues:
    /// red errors, orange numbers and bullets, yellow types, green strings, cyan code, purple
    /// keywords. Each `with_` method below replaces one of these.
    pub fn from_colors(background: Hsla, text: Hsla, accent: Hsla) -> Style {
        let (background, text, accent) = (rgb(background), rgb(text), rgb(accent));
        let (lightness, chroma, _) = accent.oklch();
        let hue = |degrees: f64| Rgb::from_oklch(lightness, chroma.max(0.1), degrees);
        Style::from_palette(&Palette {
            id: String::new(),
            name: String::new(),
            background,
            foreground: text,
            surface: background.mix(text, 0.06),
            accent,
            comment: text.mix(background, 0.5),
            red: hue(25.),
            orange: hue(55.),
            yellow: hue(95.),
            green: hue(145.),
            cyan: hue(200.),
            blue: accent,
            purple: hue(305.),
        })
    }

    /// Popups and code blocks.
    #[must_use]
    pub fn with_surface(mut self, color: Hsla) -> Style {
        self.palette.surface = rgb(color);
        self.derived()
    }

    /// Comments, placeholders, struck-through text, URLs.
    #[must_use]
    pub fn with_quiet(mut self, color: Hsla) -> Style {
        self.palette.comment = rgb(color);
        self.derived()
    }

    /// Borders and rules (the default is the text faded into the background).
    #[must_use]
    pub fn with_line(mut self, color: Hsla) -> Style {
        self.line = Some(rgb(color));
        self.derived()
    }

    /// Misspellings, a find that can't be searched for, removed lines.
    #[must_use]
    pub fn with_error(mut self, color: Hsla) -> Style {
        self.palette.red = rgb(color);
        self.derived()
    }

    /// Numbers, bullets, types, changed lines.
    #[must_use]
    pub fn with_warning(mut self, color: Hsla) -> Style {
        (self.palette.orange, self.palette.yellow) = (rgb(color), rgb(color));
        self.derived()
    }

    /// Strings, added lines.
    #[must_use]
    pub fn with_success(mut self, color: Hsla) -> Style {
        self.palette.green = rgb(color);
        self.derived()
    }

    /// The text font and the code font, by family name (a missing one falls back to GPUI's
    /// default; the host loads font files).
    #[must_use]
    pub fn with_fonts(mut self, body: impl Into<SharedString>, mono: impl Into<SharedString>) -> Style {
        (self.body, self.mono) = (body.into(), mono.into());
        self
    }

    /// The body text's size (headings scale from it).
    #[must_use]
    pub fn with_text_size(mut self, size: Pixels) -> Style {
        self.text_size = size;
        self
    }

    /// Lines' height, as a multiple of the text size (1.6 by default).
    #[must_use]
    pub fn with_line_height(mut self, ratio: f32) -> Style {
        self.line_height = ratio;
        self
    }

    /// The corners of the page the editor sits on, which the find bar's top follows.
    #[must_use]
    pub fn with_radius(mut self, radius: Pixels) -> Style {
        self.radius = radius;
        self
    }

    /// How the caret blinks (GNOME's default: 600 ms phases, steady after 10 s idle).
    #[must_use]
    pub fn with_caret_blink(mut self, blink: CaretBlink) -> Style {
        self.caret_blink = blink;
        self
    }

    /// How the caret blinks.
    pub fn caret_blink(&self) -> CaretBlink {
        self.caret_blink
    }

    /// The text font's family.
    pub fn body_font(&self) -> &SharedString {
        &self.body
    }

    /// The code font's family.
    pub fn mono_font(&self) -> &SharedString {
        &self.mono
    }

    fn derived(mut self) -> Style {
        self.colors = Colors::from(&self.palette);
        if let Some(line) = self.line {
            (self.colors.rule, self.colors.border) = (line, line);
        }
        self
    }
}

impl Default for Style {
    /// Adwaita's dark palette: nevis's look with no settings and no GTK colours.
    fn default() -> Style {
        let palette = palettes::built_in()
            .into_iter()
            .find(|p| p.id == "adwaita-dark")
            .expect("Adwaita is built in");
        Style::from_palette(&palette)
    }
}

/// The dimmed text colour of popups (as nevis's tab bar's), from nevis's `colors`.
pub fn muted(c: &Colors) -> Hsla {
    hsla(
        c.text
            .mix(c.surface, 0.32)
            .readable_on(c.surface, 4.5)
            .readable_on(c.background, 4.5),
    )
}

/// A keyboard-focus ring: a 2 px border, transparent until the focus comes by keys. Hosts pass
/// the accent at 0.7 opacity, as the find bar's buttons have it.
pub fn focus_ring<E: gpui::InteractiveElement + gpui::Styled>(el: E, ring: Hsla) -> E {
    use gpui::Styled as _;
    el.border_2().border_color(gpui::transparent_black()).focus_visible(move |d| d.border_color(ring))
}

/// A button the keyboard reaches by `focus` (Tab, F6), with `focus_ring`'s ring, in the key
/// context "Button" (where the default keys leave Enter to press it); a click leaves the focus
/// where it was, so typing goes on in a field.
pub fn focus_button(el: gpui::Stateful<gpui::Div>, focus: &gpui::FocusHandle, ring: Hsla) -> gpui::Stateful<gpui::Div> {
    use gpui::InteractiveElement as _;
    let el = el
        .key_context("Button")
        .track_focus(focus)
        .on_mouse_down(gpui::MouseButton::Left, |_, window, _| window.prevent_default());
    focus_ring(el, ring)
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

fn rgb(c: Hsla) -> Rgb {
    let c = Rgba::from(c);
    Rgb {
        r: f64::from(c.r),
        g: f64::from(c.g),
        b: f64::from(c.b),
        a: f64::from(c.a),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::{self, Token};

    fn near(a: Hsla, b: Hsla) -> bool {
        let (a, b) = (Rgba::from(a), Rgba::from(b));
        [(a.r, b.r), (a.g, b.g), (a.b, b.b), (a.a, b.a)].iter().all(|(x, y)| (x - y).abs() < 0.002)
    }

    /// A style from a host's own colours (loom's Catppuccin-like ones) is what the editor paints in.
    #[test]
    fn a_hosts_colours_drive_the_editor() {
        let [pane, fg, accent, line, err] =
            [0x1e1e2e, 0xcdd6f4, 0x89b4fa, 0x313244, 0xf38ba8].map(|c| Hsla::from(gpui::rgb(c)));
        let style = Style::from_colors(pane, fg, accent)
            .with_line(line)
            .with_error(err)
            .with_fonts("Loom Sans", "Loom Mono");
        let c = &style.colors;
        assert!(near(hsla(c.background), pane) && near(hsla(c.text), fg) && near(hsla(c.accent), accent));
        assert!(near(hsla(c.border), line) && near(hsla(c.rule), line) && near(hsla(c.error), err));
        assert!(near(hsla(c.link), accent));

        let runs = syntax::runs("let x", &[(3, Token::Keyword), (2, Token::Plain)], None, &style);
        assert_eq!(runs[0].color, hsla(c.keyword));
        assert!(near(runs[1].color, fg));
        assert!(runs.iter().all(|r| r.font.family == "Loom Mono"));
        assert_ne!(style, Style::default());
    }
}

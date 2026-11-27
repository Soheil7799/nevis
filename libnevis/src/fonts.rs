//! Adapted from loom `ui/src/fonts.rs` at loom commit 910048c (MIT, same author).
//!
//! The fonts, inside the binary (their licences: `libnevis/fonts/OFL-*.txt`): Vazirmatn for Persian and
//! Arabic; Onest only in the tests.

use std::borrow::Cow;
use std::ops::Range;

use gpui::{App, Font, FontFallbacks, FontFeatures, FontStyle, FontWeight, Hsla, SharedString, StyledText, TextRun};

pub const PERSIAN: &str = "Vazirmatn";

const FILES: &[&[u8]] = &[
    include_bytes!("../fonts/Vazirmatn-Regular.ttf"),
    include_bytes!("../fonts/Vazirmatn-Bold.ttf"),
];

/// Makes the fonts available to the app's text (once, at start).
pub fn load(cx: &mut App) {
    let fonts = FILES.iter().map(|f| Cow::Borrowed(*f)).collect();
    if let Err(err) = cx.text_system().add_fonts(fonts) {
        eprintln!("nevis-gpui: fonts not loaded: {err}");
    }
}

/// Text in `family`, falling back to Vazirmatn for scripts it lacks.
pub fn font(family: SharedString, weight: FontWeight) -> Font {
    Font {
        family,
        features: FontFeatures::default(),
        fallbacks: Some(FontFallbacks::from_fonts(vec![PERSIAN.into()])),
        weight,
        style: FontStyle::Normal,
    }
}

fn arabic_script(c: char) -> bool {
    matches!(c as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)
}

/// `text` cut into (byte length, Persian?) pieces, to set the Persian ones in Vazirmatn (named
/// per run: a fallback font loses bold). A piece changes at a letter of the other script;
/// spaces, digits and punctuation stay with the piece they're in.
pub fn by_script(text: &str) -> Vec<(usize, bool)> {
    let mut out = Vec::new();
    let (mut start, mut current) = (0, None::<bool>);
    for (i, c) in text.char_indices().filter(|(_, c)| c.is_alphabetic()) {
        let rtl = arabic_script(c);
        match current {
            Some(r) if r != rtl => {
                out.push((i - start, r));
                start = i;
                current = Some(rtl);
            }
            None => current = Some(rtl),
            _ => {}
        }
    }
    if start < text.len() {
        out.push((text.len() - start, current == Some(true)));
    }
    out
}

/// `text` in `color`, Persian pieces named in Vazirmatn (as the editor's runs: a fallback font
/// splits the shaping, and Persian words then come out in the wrong order), with `mark`'s
/// bytes on its background.
pub fn text(text: impl Into<SharedString>, color: Hsla, mark: Option<(Range<usize>, Hsla)>, cx: &App) -> StyledText {
    let text: SharedString = text.into();
    // shortcut: libnevis 02, nevis's `Theme` global.
    let body = cx.global::<crate::theme::Theme>().body.clone();
    let mut runs = Vec::new();
    let mut at = 0;
    for (len, persian) in by_script(&text) {
        let family = if persian { PERSIAN.into() } else { body.clone() };
        let run = TextRun {
            len,
            font: font(family, FontWeight::NORMAL),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        // Cut at the mark's edges, which fall on character boundaries.
        let mut cuts = vec![at, at + len];
        if let Some((range, _)) = &mark {
            cuts.extend([range.start, range.end].into_iter().filter(|&c| at < c && c < at + len));
        }
        cuts.sort_unstable();
        for piece in cuts.windows(2) {
            let marked = mark.as_ref().filter(|(r, _)| r.start <= piece[0] && piece[1] <= r.end);
            runs.push(TextRun { len: piece[1] - piece[0], background_color: marked.map(|(_, c)| *c), ..run.clone() });
        }
        at += len;
    }
    runs.retain(|r| r.len > 0);
    StyledText::new(text).with_runs(runs)
}

#[cfg(test)]
mod tests {
    #[test]
    fn persian_pieces_are_split_out() {
        assert_eq!(
            super::by_script("loom در حالت dark"),
            [(5, false), ("در حالت ".len(), true), (4, false)]
        );
        assert_eq!(super::by_script("123"), [(3, false)]);
    }
}

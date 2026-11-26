//! Adapted from loom `ui/src/fonts.rs` at loom commit 910048c (MIT, same author).
//!
//! The fonts, inside the binary (their licences: `app/fonts/OFL-*.txt`): Vazirmatn for Persian and
//! Arabic; Onest only in the tests.

use std::borrow::Cow;

use gpui::{App, Font, FontFallbacks, FontFeatures, FontStyle, FontWeight};

/// GTK nevis's default text font (a system font; Onest's variable file draws no bold in GPUI).
pub const SANS: &str = "Inter";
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
pub fn font(family: &'static str, weight: FontWeight) -> Font {
    Font {
        family: family.into(),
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

//! Changing the look, as GTK nevis's `src/theme.rs` does: the palette chosen (`nevis/theme`),
//! and on top of it the text colour, the fonts and the light and dark palettes the mode switch
//! goes back to (`nevis/appearance`). Same files and format as GTK nevis; `crate::theme` reads
//! them, and `reload` repaints.

use std::path::{Path, PathBuf};

use gpui::App;
use nevis_core::color::Rgb;
use nevis_core::palettes::{self, Colors, Palette};

use crate::theme::{self, SYSTEM};

/// Light and dark versions of the same palette, for the mode switch.
const PAIRS: &[(&str, &str)] = &[
    ("adwaita-light", "adwaita-dark"),
    ("ayu-light", "ayu-mirage"),
    ("catppuccin-latte", "catppuccin-mocha"),
    ("github-light", "github-dark"),
    ("gruvbox-light", "gruvbox-dark"),
    ("rose-pine-dawn", "rose-pine"),
    ("solarized-light", "solarized-dark"),
];

/// Choices on top of the palette.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Appearance {
    pub text_color: Option<Rgb>,
    pub text_font: Option<String>,
    pub code_font: Option<String>,
    pub light: Option<String>,
    pub dark: Option<String>,
}

fn nevis(config: &Path) -> PathBuf {
    config.join("nevis")
}

/// The user's own themes: `<config>/nevis/themes/<id>.theme`.
pub fn themes_dir(config: &Path) -> PathBuf {
    nevis(config).join("themes")
}

/// The palette chosen: an id, or SYSTEM (also for an id that names no palette).
pub fn choice(config: &Path) -> String {
    let id = std::fs::read_to_string(nevis(config).join("theme")).unwrap_or_default();
    let id = id.trim();
    if id != SYSTEM && theme::find(&nevis(config), id).is_some() { id.to_owned() } else { SYSTEM.to_owned() }
}

/// Every palette that can be chosen: System first, then the user's own, then the built-in
/// ones (a user's theme of the same id stands in for a built-in one).
pub fn choices(config: &Path, dark: bool) -> Vec<Palette> {
    let mut ids: Vec<String> = std::fs::read_dir(themes_dir(config))
        .map(|entries| {
            entries
                .filter_map(|e| e.ok()?.file_name().to_str()?.strip_suffix(".theme").map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    ids.sort();
    let mut own: Vec<Palette> = ids
        .iter()
        .filter(|id| *id != SYSTEM && !id.contains(['/', '\\']))
        .filter_map(|id| palettes::read(id, &std::fs::read_to_string(themes_dir(config).join(format!("{id}.theme"))).ok()?))
        .collect();
    let built_in: Vec<Palette> = palettes::built_in().into_iter().filter(|p| !own.iter().any(|o| o.id == p.id)).collect();
    // A copy of a built-in theme still named as it ("Nord") says which file it is.
    for theme in &mut own {
        if built_in.iter().any(|p| p.name == theme.name) {
            theme.name = format!("{} ({})", theme.name, theme.id);
        }
    }
    std::iter::once(theme::system(config, dark)).chain(own).chain(built_in).collect()
}

/// The palettes of one mode, as the theme grid shows them.
pub fn of_mode(palettes: &[Palette], dark: bool) -> Vec<Palette> {
    palettes.iter().filter(|p| Colors::from(p).dark == dark).cloned().collect()
}

pub fn appearance(config: &Path) -> Appearance {
    parse(&std::fs::read_to_string(nevis(config).join("appearance")).unwrap_or_default())
}

/// "name = value" lines; unknown names and values that don't read are left out.
fn parse(text: &str) -> Appearance {
    let mut appearance = Appearance::default();
    for line in text.lines() {
        let Some((name, value)) = line.split_once('=') else { continue };
        let (name, value) = (name.trim(), value.trim());
        let named = (!value.is_empty()).then(|| value.to_owned());
        match name {
            "text-color" => appearance.text_color = Rgb::hex(value),
            "text-font" => appearance.text_font = named,
            "code-font" => appearance.code_font = named,
            "light" => appearance.light = named,
            "dark" => appearance.dark = named,
            _ => {}
        }
    }
    appearance
}

fn to_text(a: &Appearance) -> String {
    let mut text = String::new();
    let mut line = |name: &str, value: Option<String>| {
        if let Some(value) = value {
            text.push_str(&format!("{name} = {value}\n"));
        }
    };
    line("text-color", a.text_color.map(Rgb::to_hex));
    line("text-font", a.text_font.clone());
    line("code-font", a.code_font.clone());
    line("light", a.light.clone());
    line("dark", a.dark.clone());
    text
}

/// Written beside and renamed over: the theme watcher never reads half a file.
fn write_atomically(path: &Path, text: &str) {
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(path.with_extension("partial"), text))
        .and_then(|()| std::fs::rename(path.with_extension("partial"), path));
    if let Err(err) = written {
        eprintln!("nevis-gpui: {}: {err}", path.display());
    }
}

/// Changes the appearance and keeps it; false if it was so already.
fn edit_appearance(config: &Path, edit: impl FnOnce(&mut Appearance)) -> bool {
    let old = appearance(config);
    let mut new = old.clone();
    edit(&mut new);
    if new != old {
        write_atomically(&nevis(config).join("appearance"), &to_text(&new));
    }
    new != old
}

/// The other version, light or dark, of the palette `id`.
fn partner(id: &str) -> Option<&'static str> {
    PAIRS.iter().find_map(|&(light, dark)| if id == light { Some(dark) } else if id == dark { Some(light) } else { None })
}

/// Uses `id`'s palette from now on. `dark`: whether it turned out dark (with the text colour
/// on top); the mode switch comes back to it, and goes to its other version first.
fn choose_in(config: &Path, id: &str, dark: impl FnOnce() -> bool) {
    show_in(config, id);
    if id == SYSTEM {
        return;
    }
    let dark = dark();
    let partner = partner(id);
    edit_appearance(config, |a| {
        let (same, other) = if dark { (&mut a.dark, &mut a.light) } else { (&mut a.light, &mut a.dark) };
        *same = Some(id.to_owned());
        if let Some(partner) = partner {
            *other = Some(partner.to_owned());
        }
    });
}

/// Uses `id`'s palette from now on, remembering nothing more (the mode switch).
fn show_in(config: &Path, id: &str) {
    write_atomically(&nevis(config).join("theme"), &format!("{id}\n"));
}

/// The palette to go to for a dark mode, or a light one, from `current` (what is chosen now):
/// the one last chosen of that kind, the other version of this palette, or Adwaita's.
/// Coming back to this mode comes back to `current`.
fn switch_in(config: &Path, dark: bool, current: &str) -> String {
    edit_appearance(config, |a| *(if dark { &mut a.light } else { &mut a.dark }) = Some(current.to_owned()));
    let remembered = if dark { appearance(config).dark } else { appearance(config).light };
    let known = |id: &String| id == SYSTEM || theme::find(&nevis(config), id).is_some();
    let fallback = if dark { "adwaita-dark" } else { "adwaita-light" };
    remembered.filter(known).or_else(|| partner(current).map(str::to_owned)).unwrap_or_else(|| fallback.to_owned())
}

/// Settings → Theme: `id`'s palette everywhere, kept for next time.
pub fn choose(id: &str, cx: &mut App) {
    let config = theme::config_home();
    let dark = theme::system_dark(cx);
    choose_in(&config, id, || theme::resolve(&config, dark).colors.dark);
    theme::reload(cx);
}

/// Settings → Mode: a dark palette, or a light one.
pub fn set_dark(dark: bool, cx: &mut App) {
    if cx.global::<theme::Theme>().colors.dark == dark {
        return;
    }
    let config = theme::config_home();
    let id = switch_in(&config, dark, &choice(&config));
    show_in(&config, &id);
    theme::reload(cx);
}

/// Changes the text colour or the fonts, keeps them, and repaints.
pub fn change(edit: impl FnOnce(&mut Appearance), cx: &mut App) {
    if edit_appearance(&theme::config_home(), edit) {
        theme::reload(cx);
    }
}

/// "Open folder": the themes folder, made the first time with a README on the format.
pub fn themes_folder(config: &Path) -> std::io::Result<PathBuf> {
    let dir = themes_dir(config);
    std::fs::create_dir_all(&dir)?;
    let readme = dir.join("README.md");
    if !readme.exists() {
        std::fs::write(&readme, include_str!("../../../data/themes/README.md"))?;
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> PathBuf {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("nevis-gpui-look-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn appearance_round_trips_in_gtk_nevis_format() {
        let text = "text-color = #ff8800\ntext-font = Onest\ncode-font = Fira Code\nlight = nord-light\ndark = nord\n";
        let a = parse(text);
        assert_eq!(a.text_color, Rgb::hex("#ff8800"));
        assert_eq!(a.code_font.as_deref(), Some("Fira Code"));
        assert_eq!(to_text(&a), text);
        assert_eq!(to_text(&Appearance::default()), "");
    }

    #[test]
    fn choosing_writes_the_choice_and_remembers_the_mode() {
        let dir = config();
        choose_in(&dir, "gruvbox-dark", || true);
        assert_eq!(std::fs::read_to_string(dir.join("nevis/theme")).unwrap(), "gruvbox-dark\n");
        assert_eq!(choice(&dir), "gruvbox-dark");
        let a = appearance(&dir);
        assert_eq!((a.dark.as_deref(), a.light.as_deref()), (Some("gruvbox-dark"), Some("gruvbox-light")));
        // Read back by the theme the windows use.
        assert_eq!(theme::resolve(&dir, true).palette.id, "gruvbox-dark");
    }

    #[test]
    fn the_mode_switch_goes_to_the_partner_and_back() {
        let dir = config();
        choose_in(&dir, "solarized-dark", || true);
        let light = switch_in(&dir, false, "solarized-dark");
        assert_eq!(light, "solarized-light");
        show_in(&dir, &light);
        assert_eq!(switch_in(&dir, true, &light), "solarized-dark");
        // A palette with no partner: Adwaita, then back to it.
        let dir = config();
        choose_in(&dir, "dracula", || true);
        assert_eq!(switch_in(&dir, false, "dracula"), "adwaita-light");
        show_in(&dir, "adwaita-light");
        assert_eq!(switch_in(&dir, true, "adwaita-light"), "dracula");
        // A dark one chosen since is where dark mode goes back to.
        choose_in(&dir, "kanagawa", || true);
        assert_eq!(switch_in(&dir, false, "kanagawa"), "adwaita-light");
        assert_eq!(switch_in(&dir, true, "adwaita-light"), "kanagawa");
    }

    #[test]
    fn own_themes_are_listed_after_system_and_named_apart_from_built_in_ones() {
        let dir = config();
        let themes = themes_folder(&dir).unwrap();
        assert!(themes.join("README.md").exists());
        std::fs::write(themes.join("nord.theme"), "name = Mine Nord\nbackground = #000000\nforeground = #ffffff\n").unwrap();
        std::fs::write(themes.join("copy.theme"), "name = Dracula\nbackground = #000000\nforeground = #ffffff\n").unwrap();
        std::fs::write(themes.join("mine.theme"), "name = Mine\nbackground = #ffffff\nforeground = #000000\n").unwrap();
        let all = choices(&dir, true);
        let ids: Vec<&str> = all.iter().take(4).map(|p| p.id.as_str()).collect();
        assert_eq!(ids, [SYSTEM, "copy", "mine", "nord"]);
        // A copy named as a built-in one says which file it is; one of a built-in id replaces it.
        assert_eq!(all[1].name, "Dracula (copy)");
        assert_eq!(all.iter().filter(|p| p.id == "nord").count(), 1);
        assert_eq!(all[3].name, "Mine Nord");
        assert!(of_mode(&all, false).iter().any(|p| p.id == "mine"));
        assert!(!of_mode(&all, true).iter().any(|p| p.id == "mine"));
    }

    #[test]
    fn an_unknown_choice_is_system() {
        let dir = config();
        write_atomically(&dir.join("nevis/theme"), "nope\n");
        assert_eq!(choice(&dir), SYSTEM);
    }
}

//! nevis's colours and fonts, as the GTK app picks them (`src/theme.rs` at v0.3.0), read-only: the palette
//! chosen in `$XDG_CONFIG_HOME/nevis/theme` (a user theme in `nevis/themes/<id>.theme`, a
//! built-in one, or System: the GTK stylesheet's colours), the text colour and fonts in
//! `nevis/appearance`.
//!
//! The folders those come from are watched (inotify, through `notify`): a theme rewritten or
//! renamed into place (matugen does that) recolours the windows. A watcher instead of polling
//! on a timer keeps an idle window at zero wakeups (ticket 01's idle gate).

use std::ffi::OsStr;
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use futures::StreamExt;
use gpui::{App, AsyncApp, BorrowAppContext, Global, Hsla, SharedString, Task, WindowAppearance, px};
use nevis_core::color::Rgb;
use nevis_core::gtkcolors::Named;
use nevis_core::palettes::{self, Colors, Palette};
use notify::Watcher;

/// The palette that follows the GTK theme.
pub const SYSTEM: &str = "system";

pub use libnevis::theme::{DEFAULT_BODY, DEFAULT_MONO, focus_button, focus_ring, hsla};

use libnevis::Style;
use libnevis::caret::CaretBlink;

/// The page panel's corners (GTK nevis's `.nevis-island`), which the find bar's top follows.
pub const PAGE_RADIUS: f32 = 12.;

/// The colours and fonts in use (a global, set at start and on every change). The editors get
/// theirs as a `libnevis::Style` (`style`), pushed to them on every change (`tabs.rs`).
#[derive(Clone, Debug)]
pub struct Theme {
    pub palette: Palette,
    pub colors: Colors,
    pub body: SharedString,
    pub mono: SharedString,
    /// How the caret blinks: the desktop's setting, followed from start (`init`).
    pub caret_blink: CaretBlink,
}

impl Global for Theme {}

impl Theme {
    /// Whether `other` draws differently (Colors follows from the palette).
    pub fn same_as(&self, other: &Theme) -> bool {
        self.palette == other.palette && self.body == other.body && self.mono == other.mono
            && self.caret_blink == other.caret_blink
    }
}

/// The editor's look: the theme's, at the settings' text size (points, at 96 dpi as GTK's).
pub fn style(cx: &App) -> Style {
    let theme = cx.global::<Theme>();
    let points = cx.try_global::<crate::prefs::Current>().map_or(nevis_core::settings::DEFAULT_TEXT_SIZE, |c| c.0.text_size);
    Style::from_palette(&theme.palette)
        .with_fonts(theme.body.clone(), theme.mono.clone())
        .with_text_size(px(points as f32 * 4. / 3.))
        .with_radius(px(PAGE_RADIUS))
        .with_caret_blink(theme.caret_blink)
}

/// The dimmed text colour of the popups (the tab bar's).
pub fn muted(cx: &App) -> Hsla {
    libnevis::theme::muted(&cx.global::<Theme>().colors)
}

/// `$XDG_CONFIG_HOME`, by default `~/.config`, as GLib's user config folder (and
/// `nevis_core::settings`). Test runs set `XDG_CONFIG_HOME`, as with GTK nevis.
pub fn config_home() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| std::env::home_dir().unwrap_or_default().join(".config"))
}

/// The theme the files under `config` (a `$XDG_CONFIG_HOME`) choose; `dark` picks Adwaita's
/// dark or light palette when System finds no GTK colours.
pub fn resolve(config: &Path, dark: bool) -> Theme {
    let nevis = config.join("nevis");
    let choice = std::fs::read_to_string(nevis.join("theme")).unwrap_or_default();
    let mut palette = find(&nevis, choice.trim()).unwrap_or_else(|| system(config, dark));
    let appearance = std::fs::read_to_string(nevis.join("appearance")).unwrap_or_default();
    let value = |name: &str| {
        appearance
            .lines()
            .filter_map(|l| l.split_once('='))
            .find(|(n, _)| n.trim() == name)
            .map(|(_, v)| v.trim())
            .filter(|v| !v.is_empty())
    };
    if let Some(color) = value("text-color").and_then(Rgb::hex) {
        palette.foreground = color;
    }
    Theme {
        colors: Colors::from(&palette),
        palette,
        body: value("text-font").unwrap_or(DEFAULT_BODY).to_owned().into(),
        mono: value("code-font").unwrap_or(DEFAULT_MONO).to_owned().into(),
        caret_blink: CaretBlink::default(),
    }
}

/// The palette `id` names, the user's own before a built-in one; none for System or an id
/// that names none.
pub fn find(nevis: &Path, id: &str) -> Option<Palette> {
    if id == SYSTEM || id.is_empty() || id.contains(['/', '\\']) {
        return None;
    }
    std::fs::read_to_string(nevis.join("themes").join(format!("{id}.theme")))
        .ok()
        .and_then(|text| palettes::read(id, &text))
        .or_else(|| palettes::built_in().into_iter().find(|p| p.id == id))
}

/// System: the GTK stylesheet's colours, or Adwaita's when it names none.
pub fn system(config: &Path, dark: bool) -> Palette {
    let (named, _) = gtk_colors(config);
    palettes::from_gtk(&named).unwrap_or_else(|| {
        let fallback = if dark {
            "adwaita-dark"
        } else {
            "adwaita-light"
        };
        let mut palette = palettes::built_in()
            .into_iter()
            .find(|p| p.id == fallback)
            .expect("Adwaita is built in");
        (palette.id, palette.name) = (SYSTEM.to_owned(), "System".to_owned());
        palette
    })
}

/// The GTK theme's named colours, and the stylesheets they come from.
fn gtk_colors(config: &Path) -> (Named, Vec<PathBuf>) {
    let dir = config.join("gtk-4.0");
    let main = dir.join("gtk.css");
    let mut files = vec![main.clone()];
    let css = std::fs::read_to_string(&main).unwrap_or_default();
    let named = Named::read(&css, &mut |url| {
        let path = url
            .strip_prefix("file://")
            .map_or_else(|| dir.join(url), PathBuf::from);
        files.push(path.clone());
        std::fs::read_to_string(path).ok()
    });
    (named, files)
}

fn dark(cx: &App) -> bool {
    matches!(
        cx.window_appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

/// Whether System is dark: as on screen while it is in use (its mode is read at start, and
/// kept), else the desktop's mode now.
pub fn system_dark(cx: &App) -> bool {
    let now = cx.global::<Theme>();
    if now.palette.id == SYSTEM { now.colors.dark } else { dark(cx) }
}

/// Sets the theme, and follows its files from now on.
pub fn init(cx: &mut App) {
    let config = config_home();
    cx.set_global(resolve(&config, dark(cx)));
    follow_caret_blink(cx);
    match watch(config, cx) {
        Ok(watching) => cx.set_global(watching),
        Err(err) => eprintln!("nevis: themes not followed: {err}"),
    }
}

/// Reads how the desktop blinks the caret, and again whenever that changes (GNOME's
/// `cursor-blink*` keys, through `gsettings monitor`), all on a thread of its own: the
/// editors are restyled each time. Without `gsettings` it stays at GNOME's defaults.
fn follow_caret_blink(cx: &mut App) {
    let (tx, mut rx) = futures::channel::mpsc::unbounded();
    let spawned = std::thread::Builder::new()
        .name("nevis-caret-blink".into())
        // The receiver is gone only when the app quits.
        .spawn(move || follow_blink(OsStr::new("gsettings"), |blink| tx.unbounded_send(blink).is_ok()));
    if let Err(err) = spawned {
        eprintln!("nevis: the caret blink is not followed: {err}");
        return;
    }
    cx.spawn(async move |cx| {
        while let Some(blink) = rx.next().await {
            cx.update(|cx| cx.update_global::<Theme, _>(|theme, _| theme.caret_blink = blink));
        }
    })
    .detach();
}

/// The caret blink, read with `gsettings` (`program`), then again on each change: each one
/// handed to `send` until it returns false or the monitor stops.
fn follow_blink(program: &OsStr, mut send: impl FnMut(CaretBlink) -> bool) {
    // The monitor first, so a change during the first read is seen (the pipe keeps its line).
    let monitor = blink_monitor(program);
    // Each read gives up after 2 s, so a hung gsettings stalls no one.
    if !send(CaretBlink::try_from_gsettings_at(program).unwrap_or_default()) {
        if let Ok(mut monitor) = monitor {
            monitor.kill().ok();
            monitor.wait().ok();
        }
        return;
    }
    let mut monitor = match monitor {
        Ok(monitor) => monitor,
        Err(err) => {
            eprintln!("nevis: caret blink changes are not followed: gsettings monitor: {err}");
            return;
        }
    };
    if let Some(out) = monitor.stdout.take() {
        let mut stopped = false;
        // Bytes, not `lines`: a line that is not UTF-8 (another key's odd value) is skipped,
        // not the end of following.
        for line in BufReader::new(out).split(b'\n') {
            let Ok(line) = line else { break };
            let Ok(line) = std::str::from_utf8(&line) else { continue };
            if !is_blink_change(line) {
                continue;
            }
            // A failed read keeps the blink as it is (not GNOME's defaults).
            let Some(blink) = CaretBlink::try_from_gsettings_at(program) else { continue };
            if !send(blink) {
                stopped = true;
                break;
            }
        }
        if !stopped {
            eprintln!("nevis: gsettings monitor stopped: caret blink changes are no longer followed");
        }
    }
    monitor.kill().ok();
    monitor.wait().ok();
}

/// `gsettings monitor` (`program`) on GNOME's interface keys, killed when the thread that
/// started it ends (so nevis quitting leaves none behind).
fn blink_monitor(program: &OsStr) -> std::io::Result<Child> {
    let parent = std::process::id();
    let mut command = Command::new(program);
    command
        .args(["monitor", "org.gnome.desktop.interface"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // SAFETY: between fork and exec the child calls only prctl and getppid, which are
    // async-signal-safe, and reads errno.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM as libc::c_ulong) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            // nevis died before the prctl took: no one would ever stop this monitor.
            if libc::getppid() as u32 != parent {
                return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
    command.spawn()
}

/// Whether a `gsettings monitor` line ("key: value") is one of the caret blink's keys.
fn is_blink_change(line: &str) -> bool {
    line.split(':').next().is_some_and(|key| matches!(key.trim(), "cursor-blink" | "cursor-blink-time" | "cursor-blink-timeout"))
}

/// Reads the theme's files again (Settings wrote them, or another program did): the windows
/// are repainted if it draws differently.
pub fn reload(cx: &mut App) {
    let mut theme = resolve(&config_home(), system_dark(cx));
    theme.caret_blink = cx.global::<Theme>().caret_blink;
    if !theme.same_as(cx.global::<Theme>()) {
        cx.set_global(theme);
        cx.refresh_windows();
    }
}

/// The watcher and the task that reloads; dropping either stops the following.
struct Watching {
    _watcher: notify::RecommendedWatcher,
    _reload: Task<()>,
}

impl Global for Watching {}

fn watch(config: PathBuf, cx: &mut App) -> notify::Result<Watching> {
    let (tx, mut rx) = futures::channel::mpsc::unbounded();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if event.is_ok_and(|e| !matches!(e.kind, notify::EventKind::Access(_))) {
            // The receiver is gone only when the app quits.
            tx.unbounded_send(()).ok();
        }
    })?;
    // nevis's folder whole (the choice, appearance, themes), and the GTK stylesheets' folders
    // for System. Folders, not files: generators write a new file and rename it over the old.
    // Only folders that exist: this never creates any.
    let mut folders = vec![(config.join("nevis"), notify::RecursiveMode::Recursive)];
    for file in gtk_colors(&config).1 {
        if let Some(dir) = file
            .parent()
            .filter(|d| !folders.iter().any(|(f, _)| f == d))
        {
            folders.push((dir.to_owned(), notify::RecursiveMode::NonRecursive));
        }
    }
    for (folder, mode) in folders.iter().filter(|(f, _)| f.is_dir()) {
        watcher.watch(folder, *mode)?;
    }
    let reload = cx.spawn(async move |cx: &mut AsyncApp| {
        while rx.next().await.is_some() {
            // Generators write in several steps: look once they are done.
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            while rx.try_recv().is_ok() {}
            cx.update(|cx| {
                reload(cx);
                // A theme added or removed changes no colours, but Settings lists it.
                crate::prefs::themes_changed(cx);
            });
        }
    });
    Ok(Watching {
        _watcher: watcher,
        _reload: reload,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(files: &[(&str, &str)]) -> PathBuf {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("nevis-theme-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (path, text) in files {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    #[test]
    fn only_the_blink_keys_read_the_setting_again() {
        assert!(is_blink_change("cursor-blink: false"));
        assert!(is_blink_change("cursor-blink-time: 1000"));
        assert!(is_blink_change("cursor-blink-timeout: 5"));
        assert!(!is_blink_change("cursor-size: 24"));
        assert!(!is_blink_change("color-scheme: 'prefer-dark'"));
    }

    /// A fake `gsettings` (no dconf touched): `monitor` logs that it started, prints a line
    /// that is not UTF-8, then a blink change, and exits; `list-recursively` waits up to 1 s
    /// for the monitor to have started and answers 800 ms if it had, 2000 ms if not.
    #[test]
    fn the_blink_is_followed_from_before_the_first_read_past_odd_lines() {
        use std::os::unix::fs::PermissionsExt;
        let dir = config(&[]);
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("gsettings");
        std::fs::write(
            &script,
            r#"#!/bin/sh
log="$(dirname "$0")/log"
case "$1" in
monitor)
    echo monitor >> "$log"
    printf 'gtk-theme: \377\n'
    echo "cursor-blink-time: 800"
    ;;
list-recursively)
    for _ in $(seq 50); do grep -q monitor "$log" 2>/dev/null && break; sleep 0.02; done
    if grep -q monitor "$log" 2>/dev/null; then ms=800; else ms=2000; fi
    echo "org.gnome.desktop.interface cursor-blink-time $ms"
    ;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut sent = Vec::new();
        follow_blink(script.as_os_str(), |blink| {
            sent.push(blink.interval());
            true
        });
        let phase = Some(Duration::from_millis(400));
        assert_eq!(sent, [phase, phase], "the monitor started first, and outlived the odd line");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The stop signals' handler and pipe are the process's: one test holds them at a time.
    static SIGNAL_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// With nevis catching the stop signals (`service::catch_stop_signals`), the monitor
    /// still stops on SIGTERM, as systemd stops it (it used to keep them blocked, outlive nevis
    /// and hold a stop up for 10 s); nevis gets its own SIGTERM as a byte on the pipe.
    #[test]
    fn the_monitor_and_nevis_both_take_sigterm() {
        let _one_at_a_time = SIGNAL_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        use std::io::Read;
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::process::ExitStatusExt;
        let mut signals = crate::service::catch_stop_signals().unwrap();
        let dir = config(&[]);
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("gsettings");
        std::fs::write(&script, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Another test's fork may still hold the script open for writing (ETXTBSY).
        let mut child = (0..50)
            .find_map(|_| match blink_monitor(script.as_os_str()) {
                Err(err) if err.raw_os_error() == Some(libc::ETXTBSY) => {
                    std::thread::sleep(Duration::from_millis(20));
                    None
                }
                started => Some(started.unwrap()),
            })
            .unwrap();
        // SAFETY: a signal to a child of this test.
        unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
        let status = child.wait().unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(status.signal(), Some(libc::SIGTERM), "the monitor stops on SIGTERM");
        // SAFETY: raise only signals this process, whose handler `catch_stop_signals` set.
        unsafe { libc::raise(libc::SIGTERM) };
        let mut byte = [0u8];
        signals.read_exact(&mut byte).unwrap();
        crate::service::release_stop_signals();
    }

    /// Started with the stop signals blocked (as a program nevis 0.5.0 started was), nevis
    /// unblocks them, so they still reach it, and its children get none blocked.
    #[test]
    fn stop_signals_blocked_at_start_are_unblocked() {
        let _one_at_a_time = SIGNAL_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let blocked = || {
            let status = std::fs::read_to_string("/proc/thread-self/status").unwrap();
            let mask = status.lines().find_map(|l| l.strip_prefix("SigBlk:")).unwrap().trim().to_owned();
            u64::from_str_radix(&mask, 16).unwrap() & (1 << (libc::SIGTERM - 1)) != 0
        };
        std::thread::spawn(move || {
            // SAFETY: blocks SIGTERM in this test's own thread only.
            unsafe {
                let mut set: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&mut set);
                libc::sigaddset(&mut set, libc::SIGTERM);
                libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
            }
            assert!(blocked());
            let _signals = crate::service::catch_stop_signals().unwrap();
            assert!(!blocked(), "SIGTERM still blocked after catch_stop_signals");
            crate::service::release_stop_signals();
        })
        .join()
        .unwrap();
    }

    #[test]
    fn built_in_user_and_system_palettes() {
        let nord = config(&[("nevis/theme", "nord\n")]);
        assert_eq!(resolve(&nord, true).palette.name, "Nord");

        // A user's theme of a built-in id stands in for it.
        let own = config(&[
            ("nevis/theme", "nord"),
            (
                "nevis/themes/nord.theme",
                "name = Mine\nbackground = #102030\nforeground = #f0f0f0\n",
            ),
        ]);
        let theme = resolve(&own, true);
        assert_eq!(
            (theme.palette.name.as_str(), theme.palette.background),
            ("Mine", Rgb::hex("#102030").unwrap())
        );

        // Unknown or System with no GTK colours: Adwaita, of the window's mode.
        let none = config(&[("nevis/theme", "nope")]);
        assert_eq!(
            resolve(&none, false).palette.background,
            palettes::built_in()
                .into_iter()
                .find(|p| p.id == "adwaita-light")
                .unwrap()
                .background
        );

        // System from the GTK stylesheet, through an import.
        let gtk = config(&[
            ("nevis/theme", "system"),
            ("gtk-4.0/gtk.css", "@import 'colors.css';"),
            (
                "gtk-4.0/colors.css",
                "@define-color window_bg_color #111111; @define-color window_fg_color #eeeeee;",
            ),
        ]);
        assert_eq!(
            resolve(&gtk, false).palette.background,
            Rgb::hex("#111111").unwrap()
        );
    }

    #[test]
    fn appearance_gives_fonts_and_text_colour() {
        let plain = resolve(&config(&[]), true);
        assert_eq!(
            (plain.body.as_ref(), plain.mono.as_ref()),
            (DEFAULT_BODY, DEFAULT_MONO)
        );
        let set = resolve(
            &config(&[(
                "nevis/appearance",
                "text-font = Onest\ncode-font = Fira Code\ntext-color = #ff0000\n",
            )]),
            true,
        );
        assert_eq!(
            (set.body.as_ref(), set.mono.as_ref()),
            ("Onest", "Fira Code")
        );
        assert_eq!(set.palette.foreground, Rgb::hex("#ff0000").unwrap());
    }

    /// A theme renamed over the chosen one (as matugen writes it) reads as changed.
    #[test]
    fn a_rewritten_theme_reloads() {
        let dir = config(&[
            ("nevis/theme", "mine"),
            (
                "nevis/themes/mine.theme",
                "background = #000000\nforeground = #ffffff\n",
            ),
        ]);
        let before = resolve(&dir, true);
        let themes = dir.join("nevis/themes");
        std::fs::write(
            themes.join("mine.partial"),
            "background = #224466\nforeground = #ffffff\n",
        )
        .unwrap();
        std::fs::rename(themes.join("mine.partial"), themes.join("mine.theme")).unwrap();
        let after = resolve(&dir, true);
        assert!(!after.same_as(&before));
        assert!(resolve(&dir, true).same_as(&after));
    }
}

//! The caret's blink, for any text view: shown while typing or moving, blinking once the view
//! is focused and idle, steady after a while idle, hidden when the view or its window is not
//! focused. No timer runs while it is hidden or steady, so an idle view draws no frames.
//!
//! How it blinks comes from the host (`CaretBlink`, in `Style`): `CaretBlink::from_desktop`
//! reads GNOME's `cursor-blink`, `cursor-blink-time` and `cursor-blink-timeout`, which GTK
//! nevis follows through GTK. GPUI's `App::reduce_motion` keeps it steady.
//!
//! Adapted from gpui-kit (Longbridge, <https://github.com/longbridge/gpui-component>), commit
//! 1c59d66, crates/base/src/input/base/blink_cursor.rs. Licensed under the Apache License,
//! Version 2.0.
//!
//! ```no_run
//! use std::hash::Hash;
//! use gpui::{Context, FocusHandle, Window};
//! use libnevis::caret::{Caret, CaretBlink};
//!
//! struct MyField { focus: FocusHandle, caret: Caret, sel: std::ops::Range<usize> }
//!
//! impl MyField {
//!     fn new(cx: &mut Context<Self>) -> Self {
//!         MyField { focus: cx.focus_handle(), caret: Caret::new(cx), sel: 0..0 }
//!     }
//!     // In `render`: follows focus, and shows the caret again when the selection moved.
//!     fn before_drawing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
//!         let focus = self.focus.clone();
//!         let blink = CaretBlink::default();
//!         self.caret.sync(&focus, (self.sel.start, self.sel.end), blink, window, cx);
//!     }
//!     // In `paint`: draw the caret only when `self.caret.visible(cx)`.
//! }
//! ```

use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use gpui::{App, AppContext, Context, Entity, FocusHandle, Subscription, Task, Window, WindowId};

/// After typing or a move the caret stays shown this long before it blinks.
const PAUSE: Duration = Duration::from_millis(300);

/// How long `CaretBlink::from_desktop` waits for `gsettings` before it gives up on it.
const GSETTINGS_TIMEOUT: Duration = Duration::from_secs(2);

/// How the caret blinks: each shown or hidden phase's length (zero: steady), and the
/// idle time after which it stops, shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaretBlink {
    interval: Duration,
    idle_timeout: Option<Duration>,
}

impl CaretBlink {
    /// A caret that never blinks.
    pub const fn steady() -> Self {
        CaretBlink { interval: Duration::ZERO, idle_timeout: None }
    }

    /// Shown and hidden phases of `interval` each (zero: steady), for ever.
    pub const fn blinking(interval: Duration) -> Self {
        CaretBlink { interval, idle_timeout: None }
    }

    /// Stops blinking, shown, once `timeout` has passed since the last focus, edit or move.
    #[must_use]
    pub const fn with_idle_timeout(mut self, timeout: Duration) -> Self {
        self.idle_timeout = Some(timeout);
        self
    }

    /// Each phase's length, or `None` when steady.
    pub fn interval(&self) -> Option<Duration> {
        (!self.interval.is_zero()).then_some(self.interval)
    }

    /// The idle time after which blinking stops, if any (none when steady).
    pub fn idle_timeout(&self) -> Option<Duration> {
        self.interval().and(self.idle_timeout)
    }

    /// From `gsettings list-recursively org.gnome.desktop.interface`'s output: GNOME's
    /// defaults (a 1200 ms cycle, stopping after 10 s) where a key is missing.
    pub fn from_gsettings(listing: &str) -> Self {
        let value = |key: &str| {
            listing.lines().find_map(|line| {
                let mut words = line.split_whitespace().skip(1);
                (words.next() == Some(key)).then(|| words.next()).flatten()
            })
        };
        if value("cursor-blink") == Some("false") {
            return Self::steady();
        }
        // `cursor-blink-time` is a whole cycle: one shown and one hidden phase, held to GNOME's
        // schema range (a 2 ms cycle would redraw every caret 1000 times a second).
        let cycle = value("cursor-blink-time").and_then(|v| v.parse::<u64>().ok()).map_or(1200, |ms| ms.clamp(100, 2500));
        let timeout = value("cursor-blink-timeout").and_then(|v| v.parse::<u64>().ok()).unwrap_or(10);
        Self::blinking(Duration::from_millis(cycle / 2)).with_idle_timeout(Duration::from_secs(timeout))
    }

    /// The desktop's setting, read with `gsettings` (blocking for up to 2 s: run it off the
    /// main thread). GNOME's defaults where `gsettings` is missing, fails or hangs.
    /// A host follows a change by reading it again (nevis: on each `cursor-blink` line of
    /// `gsettings monitor org.gnome.desktop.interface`).
    pub fn from_desktop() -> Self {
        Self::try_from_desktop().unwrap_or_default()
    }

    /// As `from_desktop`, but `None` where `gsettings` is missing, fails or hangs: a host
    /// following changes keeps the blink it has rather than falling back to GNOME's defaults
    /// on a passing failure.
    pub fn try_from_desktop() -> Option<Self> {
        Self::try_from_gsettings_at("gsettings")
    }

    /// As `try_from_desktop`, with `gsettings` run from `program` (a path, or a name looked up
    /// on `PATH`).
    pub fn try_from_gsettings_at(program: impl AsRef<std::ffi::OsStr>) -> Option<Self> {
        let mut gsettings = Command::new(program);
        gsettings.args(["list-recursively", "org.gnome.desktop.interface"]);
        output_within(&mut gsettings, GSETTINGS_TIMEOUT).map(|listing| Self::from_gsettings(&listing))
    }

    /// This one as it applies now: steady under GPUI's reduced motion, every steady spelling
    /// one value (so a change between them is no change).
    fn effective(self, cx: &App) -> Self {
        if cx.reduce_motion() || self.interval().is_none() { Self::steady() } else { self }
    }

    /// How long until the caret next turns, `elapsed` after the last activity, or `None` when
    /// it stays shown from now on (steady, or idle past the timeout).
    fn delay(&self, paused: bool, elapsed: Duration) -> Option<Duration> {
        let interval = self.interval()?;
        let delay = if paused && elapsed < PAUSE { PAUSE - elapsed } else { interval };
        match self.idle_timeout() {
            Some(timeout) if elapsed >= timeout => None,
            Some(timeout) => Some(delay.min(timeout - elapsed)),
            None => Some(delay),
        }
    }
}

/// What `command` prints, if it exits successfully within `timeout`; killed when it does not.
/// Its output must fit a pipe's buffer (64 KB on Linux): it is read once it has exited.
fn output_within(command: &mut Command, timeout: Duration) -> Option<String> {
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                // Hung (or not to be waited on): no zombie left behind.
                child.kill().ok();
                child.wait().ok();
                return None;
            }
        }
    };
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    status.success().then_some(out)
}

impl Default for CaretBlink {
    /// GNOME's: 600 ms phases, stopping after 10 s idle.
    fn default() -> Self {
        Self::from_gsettings("")
    }
}

/// The blink's state and timer: an entity, so its timer can update it.
struct Blink {
    visible: bool,
    paused: bool,
    /// Counts starts, stops and pauses: a timer of an older one does nothing.
    epoch: usize,
    /// The last focus, edit or move; `None` while not focused.
    last_activity: Option<Instant>,
    policy: CaretBlink,
    task: Task<()>,
}

impl Blink {
    fn new(cx: &mut Context<Self>) -> Self {
        Blink {
            visible: false,
            paused: false,
            epoch: 0,
            last_activity: None,
            policy: CaretBlink::default().effective(cx),
            task: Task::ready(()),
        }
    }

    /// A new policy: a focused caret shows and blinks by it from now on, its idle time kept.
    fn set_policy(&mut self, policy: CaretBlink, cx: &mut Context<Self>) {
        let policy = policy.effective(cx);
        if policy != self.policy {
            self.policy = policy;
            if self.last_activity.is_some() {
                self.epoch = self.epoch.wrapping_add(1);
                self.set_visible(true, cx);
                self.schedule(cx);
            }
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        self.epoch = self.epoch.wrapping_add(1);
        self.last_activity = Some(cx.background_executor().now());
        self.paused = false;
        self.set_visible(true, cx);
        self.schedule(cx);
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        self.epoch = self.epoch.wrapping_add(1);
        self.last_activity = None;
        self.paused = false;
        self.task = Task::ready(());
        self.set_visible(false, cx);
    }

    /// Typing or a move: shown, blinking again after `PAUSE`. Nothing while not focused.
    fn pause(&mut self, cx: &mut Context<Self>) {
        if self.last_activity.is_none() {
            return;
        }
        self.epoch = self.epoch.wrapping_add(1);
        self.last_activity = Some(cx.background_executor().now());
        self.paused = true;
        self.set_visible(true, cx);
        self.schedule(cx);
    }

    fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible != visible {
            self.visible = visible;
            cx.notify();
        }
    }

    fn next_delay(&self, cx: &App) -> Option<Duration> {
        let elapsed = cx.background_executor().now() - self.last_activity?;
        self.policy.delay(self.paused, elapsed)
    }

    fn schedule(&mut self, cx: &mut Context<Self>) {
        self.task = Task::ready(());
        let Some(delay) = self.next_delay(cx) else {
            // Steady or idle: shown, and no timer.
            self.paused = false;
            self.set_visible(true, cx);
            return;
        };
        let epoch = self.epoch;
        let timer = cx.background_executor().timer(delay);
        self.task = cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |this, cx| {
                if epoch != this.epoch {
                    return;
                }
                if this.next_delay(cx).is_some() {
                    this.paused = false;
                    this.set_visible(!this.visible, cx);
                }
                this.schedule(cx);
            })
            .ok();
        });
    }
}

/// A text view's caret blink. Keep it in the view, call `sync` in its `render` and draw the
/// caret only while `visible`.
pub struct Caret {
    blink: Entity<Blink>,
    /// The hash of the view's selection as last synced.
    state: u64,
    /// The window the view was last synced in, and the subscriptions following the view's
    /// focus and that window's activation (set up again when the view moves to another).
    watching: Option<(WindowId, [Subscription; 4])>,
    _observe: Subscription,
}

impl std::fmt::Debug for Caret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Caret")
            .field("state", &self.state)
            .field("window", &self.watching.as_ref().map(|(window, _)| window))
            .finish_non_exhaustive()
    }
}

impl Caret {
    /// A caret for the view `cx` builds; it redraws that view when it turns.
    pub fn new<V: 'static>(cx: &mut Context<V>) -> Self {
        let blink = cx.new(Blink::new);
        let observe = cx.observe(&blink, |_, _, cx| cx.notify());
        Caret { blink, state: 0, watching: None, _observe: observe }
    }

    /// Call in the view's `render`: blinks by `blink` while `focus` is focused in an active
    /// window, and shows the caret again (pausing the blink) when `state`, the view's text and
    /// selection, changed since the last call.
    pub fn sync<V: 'static>(
        &mut self,
        focus: &FocusHandle,
        state: impl Hash,
        blink: CaretBlink,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        self.blink.update(cx, |b, cx| b.set_policy(blink, cx));
        let id = window.window_handle().window_id();
        if self.watching.as_ref().is_none_or(|(watched, _)| *watched != id) {
            self.watching = Some((id, self.watch(focus, window, cx)));
            // Focused before its first frame (or in its new window): no focus event comes now.
            let on = focus.is_focused(window) && window.is_window_active();
            self.blink.update(cx, |blink, cx| if on { blink.start(cx) } else { blink.stop(cx) });
        }
        let mut hasher = DefaultHasher::new();
        state.hash(&mut hasher);
        let state = hasher.finish();
        if state != self.state {
            self.state = state;
            self.blink.update(cx, Blink::pause);
        }
    }

    fn watch<V: 'static>(&self, focus: &FocusHandle, window: &mut Window, cx: &mut Context<V>) -> [Subscription; 4] {
        let blink = self.blink.downgrade();
        let on_focus = cx.on_focus(focus, window, move |_, window, cx| {
            if window.is_window_active() {
                blink.update(cx, Blink::start).ok();
            }
        });
        let blink = self.blink.downgrade();
        let on_blur = cx.on_blur(focus, window, move |_, _, cx| {
            blink.update(cx, Blink::stop).ok();
        });
        // Any key pauses it, one that changes nothing too (→ at the text's end), and before
        // the key bindings, which may take the key (gpui-kit's `intercept_keystrokes`).
        let blink = self.blink.downgrade();
        let pressed = focus.clone();
        let on_key = cx.intercept_keystrokes(move |_, window, cx| {
            if pressed.is_focused(window) {
                blink.update(cx, Blink::pause).ok();
            }
        });
        // An inactive window shows no caret, and runs no timer for it.
        let blink = self.blink.downgrade();
        let focus = focus.clone();
        let activation = cx.observe_window_activation(window, move |_, window, cx| {
            let on = window.is_window_active() && focus.is_focused(window);
            blink
                .update(cx, |blink, cx| if on { blink.start(cx) } else { blink.stop(cx) })
                .ok();
        });
        [on_focus, on_blur, on_key, activation]
    }

    /// Whether to draw the caret now.
    pub fn visible(&self, cx: &App) -> bool {
        self.blink.read(cx).visible
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HALF: Duration = Duration::from_millis(600);

    #[test]
    fn gnome_settings_give_the_policy() {
        let listing = "org.gnome.desktop.interface cursor-blink true\n\
                       org.gnome.desktop.interface cursor-blink-time 1000\n\
                       org.gnome.desktop.interface cursor-blink-timeout 5\n\
                       org.gnome.desktop.interface cursor-size 24\n";
        let blink = CaretBlink::from_gsettings(listing);
        assert_eq!(blink.interval(), Some(Duration::from_millis(500)));
        assert_eq!(blink.idle_timeout(), Some(Duration::from_secs(5)));
        let off = CaretBlink::from_gsettings("org.gnome.desktop.interface cursor-blink false\n");
        assert_eq!(off, CaretBlink::steady());
        // Held to the schema's 100..=2500 ms cycle.
        let time = |ms: &str| CaretBlink::from_gsettings(&format!("org.gnome.desktop.interface cursor-blink-time {ms}\n")).interval();
        assert_eq!(time("2"), Some(Duration::from_millis(50)));
        assert_eq!(time("99999"), Some(Duration::from_millis(1250)));
        assert_eq!(CaretBlink::default().interval(), Some(HALF));
        assert_eq!(CaretBlink::default().idle_timeout(), Some(Duration::from_secs(10)));
    }

    #[test]
    fn steady_never_schedules() {
        for policy in [
            CaretBlink::steady(),
            CaretBlink::blinking(Duration::ZERO).with_idle_timeout(HALF),
            CaretBlink::blinking(HALF).with_idle_timeout(Duration::ZERO),
        ] {
            assert_eq!(policy.delay(false, Duration::ZERO), None);
            assert_eq!(policy.delay(true, Duration::ZERO), None);
        }
    }

    #[test]
    fn a_pause_holds_the_caret_then_it_blinks() {
        let blink = CaretBlink::blinking(HALF);
        // Just typed: shown for the rest of the pause.
        assert_eq!(blink.delay(true, Duration::from_millis(100)), Some(Duration::from_millis(200)));
        // The pause over (or no pause): whole phases.
        assert_eq!(blink.delay(true, PAUSE), Some(HALF));
        assert_eq!(blink.delay(false, Duration::from_millis(100)), Some(HALF));
    }

    #[test]
    fn a_hung_or_failing_command_gives_nothing_in_time() {
        let mut echo = Command::new("echo");
        echo.arg("blink");
        assert_eq!(output_within(&mut echo, Duration::from_secs(5)).as_deref(), Some("blink\n"));
        let started = Instant::now();
        let mut sleep = Command::new("sleep");
        sleep.arg("10");
        assert_eq!(output_within(&mut sleep, Duration::from_millis(100)), None);
        assert!(started.elapsed() < Duration::from_secs(5), "killed at the timeout");
        assert_eq!(output_within(&mut Command::new("false"), Duration::from_secs(5)), None);
        assert_eq!(output_within(&mut Command::new("/nonexistent/gsettings"), Duration::from_secs(5)), None);
    }

    /// The blink's state machine as it runs, in a headless app (its windows are never active, so
    /// `Caret::sync` would not start it): what `visible` is at each step. Phases of 200 ms, each
    /// look 100 ms or more from a turn, so a loaded machine's late timers do not flip it.
    #[test]
    fn the_blink_turns_pauses_rests_and_stops() {
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let out = seen.clone();
        crate::headless(|cx| cx.new(Blink::new), async move |blink, cx| {
            let wait = async |ms: u64, cx: &mut gpui::AsyncApp| {
                cx.background_executor().timer(Duration::from_millis(ms)).await;
            };
            let look = |cx: &mut gpui::AsyncApp| out.borrow_mut().push(blink.read_with(cx, |b, _| b.visible));
            look(cx);
            // Typing while not focused shows nothing.
            blink.update(cx, |b, cx| b.pause(cx));
            look(cx);
            let policy = CaretBlink::blinking(Duration::from_millis(200)).with_idle_timeout(Duration::from_secs(2));
            blink.update(cx, |b, cx| {
                b.set_policy(policy, cx);
                b.start(cx);
            });
            look(cx);
            // Hidden for its second phase (200..400 ms).
            wait(300, cx).await;
            look(cx);
            // Typed: shown through the pause (300 ms), then hidden for a phase (300..500 ms).
            blink.update(cx, |b, cx| b.pause(cx));
            look(cx);
            wait(150, cx).await;
            look(cx);
            wait(250, cx).await;
            look(cx);
            // Idle past the timeout (2 s from the typing): shown, and it stays so.
            wait(1800, cx).await;
            look(cx);
            wait(250, cx).await;
            look(cx);
            // Blurred: hidden, and it stays so.
            blink.update(cx, |b, cx| b.stop(cx));
            wait(250, cx).await;
            look(cx);
            // Steady: shown, and it stays so.
            blink.update(cx, |b, cx| {
                b.set_policy(CaretBlink::steady(), cx);
                b.start(cx);
            });
            wait(250, cx).await;
            look(cx);
        });
        assert_eq!(*seen.borrow(), [false, false, true, false, true, true, false, true, true, false, true]);
    }

    struct Field {
        focus: FocusHandle,
        caret: Caret,
    }

    impl gpui::Render for Field {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
            use gpui::prelude::*;
            let focus = self.focus.clone();
            // The same state every frame: only a key can pause it.
            self.caret.sync(&focus, 0, CaretBlink::blinking(Duration::from_millis(200)), window, cx);
            gpui::div().track_focus(&self.focus).size_full()
        }
    }

    /// A key that changes nothing (no text, no selection) still shows the caret, and only in
    /// the focused view.
    #[test]
    fn a_key_that_changes_nothing_pauses_the_blink() {
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let out = seen.clone();
        let open = |cx: &mut App| {
            cx.open_window(gpui::WindowOptions::default(), |_, cx| cx.new(|cx| Field { focus: cx.focus_handle(), caret: Caret::new(cx) }))
                .unwrap()
        };
        crate::headless(open, async move |window, cx| {
            let draw = |cx: &mut gpui::AsyncApp| cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx)).unwrap();
            let key = |cx: &mut gpui::AsyncApp| {
                let event = gpui::KeyDownEvent {
                    keystroke: gpui::Keystroke::parse("right").unwrap(),
                    is_held: false,
                    prefer_character_input: false,
                };
                cx.update_window(window.into(), |_, window, cx| {
                    window.dispatch_event(gpui::PlatformInput::KeyDown(event), cx);
                })
                .unwrap();
            };
            draw(cx);
            let blink = window.read_with(cx, |field, _| field.caret.blink.clone()).unwrap();
            let look = |cx: &mut gpui::AsyncApp| out.borrow_mut().push(blink.read_with(cx, |b, _| b.visible));
            // A headless window is never active: start the blink as focus in an active one does.
            window.update(cx, |field, window, cx| window.focus(&field.focus, cx)).unwrap();
            blink.update(cx, Blink::start);
            // Phases of 200 ms; each look 100 ms from a turn.
            cx.background_executor().timer(Duration::from_millis(300)).await;
            look(cx);
            key(cx);
            look(cx);
            cx.background_executor().timer(Duration::from_millis(400)).await;
            look(cx);
            // Not focused: a key leaves it hidden.
            window.update(cx, |_, window, cx| window.blur(cx)).unwrap();
            blink.update(cx, Blink::start);
            cx.background_executor().timer(Duration::from_millis(300)).await;
            key(cx);
            look(cx);
        });
        // Hidden in its second phase, shown by the key; after the pause (300 ms) and into the
        // next phase, hidden again; with the view blurred a key does nothing.
        assert_eq!(*seen.borrow(), [false, true, false, false]);
    }

    #[test]
    fn idle_past_the_timeout_it_stops() {
        let blink = CaretBlink::blinking(HALF).with_idle_timeout(Duration::from_secs(10));
        // The last phase is cut at the timeout, then no timer: shown, no frames.
        assert_eq!(blink.delay(false, Duration::from_millis(9_800)), Some(Duration::from_millis(200)));
        assert_eq!(blink.delay(false, Duration::from_secs(10)), None);
        assert_eq!(blink.delay(true, Duration::from_secs(11)), None);
        // The timeout counts from the typing, pause included.
        let short = CaretBlink::blinking(HALF).with_idle_timeout(Duration::from_millis(200));
        assert_eq!(short.delay(true, Duration::from_millis(100)), Some(Duration::from_millis(100)));
    }
}

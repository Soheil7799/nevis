//! The caret's blink, for any text view: shown while typing or moving, blinking once the view
//! is focused and idle, steady after a while idle, hidden when the view or its window is not
//! focused. No timer runs while it is hidden or steady, so an idle view draws no frames.
//!
//! How it blinks comes from the host (`CaretBlink`, in `Style`): `CaretBlink::from_desktop`
//! reads GNOME's `cursor-blink`, `cursor-blink-time` and `cursor-blink-timeout`, which GTK
//! nevis follows through GTK. GPUI's `App::reduce_motion` keeps it steady.
//!
//! Adapted from gpui-kit (Longbridge, https://github.com/longbridge/gpui-component), commit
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
use std::time::{Duration, Instant};

use gpui::{App, AppContext, Context, Entity, FocusHandle, Subscription, Task, Window};

/// After typing or a move the caret stays shown this long before it blinks.
const PAUSE: Duration = Duration::from_millis(300);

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
        // `cursor-blink-time` is a whole cycle: one shown and one hidden phase.
        let cycle = value("cursor-blink-time").and_then(|v| v.parse::<u64>().ok()).unwrap_or(1200);
        let timeout = value("cursor-blink-timeout").and_then(|v| v.parse::<u64>().ok()).unwrap_or(10);
        Self::blinking(Duration::from_millis(cycle / 2)).with_idle_timeout(Duration::from_secs(timeout))
    }

    /// The desktop's setting, read with `gsettings` (blocking: run it off the main thread).
    /// GNOME's defaults where `gsettings` is missing or fails.
    // shortcut: reads it once, at start; follow `gsettings monitor` if a live change matters.
    pub fn from_desktop() -> Self {
        let listing = std::process::Command::new("gsettings")
            .args(["list-recursively", "org.gnome.desktop.interface"])
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
            .unwrap_or_default();
        Self::from_gsettings(&listing)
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
    /// Following the view's focus and window (set up at the first `sync`).
    watching: Vec<Subscription>,
    _observe: Subscription,
}

impl Caret {
    /// A caret for the view `cx` builds; it redraws that view when it turns.
    pub fn new<V: 'static>(cx: &mut Context<V>) -> Self {
        let blink = cx.new(Blink::new);
        let observe = cx.observe(&blink, |_, _, cx| cx.notify());
        Caret { blink, state: 0, watching: Vec::new(), _observe: observe }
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
        if self.watching.is_empty() {
            self.watch(focus, window, cx);
            // Focused before its first frame: no focus event comes now.
            if focus.is_focused(window) && window.is_window_active() {
                self.blink.update(cx, |blink, cx| blink.start(cx));
            }
        }
        let mut hasher = DefaultHasher::new();
        state.hash(&mut hasher);
        let state = hasher.finish();
        if state != self.state {
            self.state = state;
            self.blink.update(cx, |blink, cx| blink.pause(cx));
        }
    }

    fn watch<V: 'static>(&mut self, focus: &FocusHandle, window: &mut Window, cx: &mut Context<V>) {
        let blink = self.blink.downgrade();
        let on_focus = cx.on_focus(focus, window, move |_, window, cx| {
            if window.is_window_active() {
                blink.update(cx, |blink, cx| blink.start(cx)).ok();
            }
        });
        let blink = self.blink.downgrade();
        let on_blur = cx.on_blur(focus, window, move |_, _, cx| {
            blink.update(cx, |blink, cx| blink.stop(cx)).ok();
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
        self.watching = vec![on_focus, on_blur, activation];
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

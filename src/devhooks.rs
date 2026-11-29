//! Developer hooks, driven by environment variables (unused in normal runs):
//!
//! - `NEVIS_BENCH=1`: print how long it took until the file was on screen, then quit.
//!   With `NEVIS_T0=$(date +%s%N)` the time before `main()` (exec, linking) is included.
//! - `NEVIS_SNAPSHOT=out.png`: save a picture of the window once it is drawn, then quit.
//! - `NEVIS_ACTIONS=win.reading,win.switch-to:/path/a.md`: actions to run first (for the
//!   picture); `:` gives an action its string argument.
//! - `NEVIS_TYPE=text`: then type it at the cursor, as a user would (replacing the selection;
//!   in a field, a final newline presses Enter). In a text view, `{Tab}`, `{S-Tab}`, `{Enter}`
//!   and `{End}` press those keys, through the view's own key handlers; `{Line:N}` puts the
//!   cursor on line N (from 1) and scrolls it to the top.
//! - `NEVIS_PASTE_IMAGE=file.png`: then paste that image at the cursor (instead of what the
//!   clipboard holds, which test runs share with the desktop).
//! - `NEVIS_WAIT=ms`: how long to wait before typing and the picture (default 500).
//! - `NEVIS_SETTLE=ms`: how long to wait after typing, before the picture (default 300).
//! - `NEVIS_SESSION=1`: keep and restore the session, which these runs otherwise leave alone
//!   (with `XDG_STATE_HOME=/tmp/x`, away from the real one).
//! - `NEVIS_APP_ID=dev.shirvani.NevisTest`: a separate instance, leaving the real service alone.
//! - `NEVIS_BENCH=open|type|type-frames|scroll|idle` (built with `--features bench`): the timing
//!   runs of the GPUI move's ticket 01, the same as `nevis-gpui`'s (libnevis's `src/bench.rs`); each
//!   prints one `BENCH {json}` line on stdout and quits. See `timing` below.
//! - `NEVIS_TRACE=1 nevis-app --gapplication-service`: print checkpoints, and when each window's
//!   text is on screen.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gtk::{gdk, glib, prelude::*};

static START: OnceLock<Instant> = OnceLock::new();

pub fn mark_start() {
    START.get_or_init(Instant::now);
}

pub fn active() -> bool {
    static ACTIVE: OnceLock<bool> = OnceLock::new();
    *ACTIVE.get_or_init(|| {
        std::env::var_os("NEVIS_BENCH").is_some() || std::env::var_os("NEVIS_SNAPSHOT").is_some()
    })
}

/// With `NEVIS_BENCH` (or `NEVIS_TRACE`) set, prints how far into the run `label` was reached.
pub fn lap(label: &str) {
    static TRACE: OnceLock<bool> = OnceLock::new();
    if active() || *TRACE.get_or_init(|| std::env::var_os("NEVIS_TRACE").is_some()) {
        let ms = START.get().map_or(0.0, |s| s.elapsed().as_secs_f64() * 1000.0);
        eprintln!("  {ms:8.1} ms  {label}");
    }
}

/// Called once the window's content is in place; reports after the next painted frame.
pub fn content_ready(window: &gtk::ApplicationWindow) {
    // NEVIS_TRACE=1 on a long-running instance: print when each window's text is on screen
    // (ns since the epoch, to compare with the launching shell's `date +%s%N`).
    if std::env::var_os("NEVIS_TRACE").is_some() {
        on_next_paint(window, || {
            lap("text painted");
            eprintln!("nevis: text on screen at {}", epoch_ns());
        });
    }
    // Once per run: switching files fires this again, and the run must only end once.
    static REPORTED: AtomicBool = AtomicBool::new(false);
    if !active() || REPORTED.swap(true, Ordering::Relaxed) {
        return;
    }
    // Stamp the frame as it is painted: the report itself runs later, after other work
    // waiting on the same frame (highlighting, colouring code).
    let painted = Rc::new(Cell::new(None));
    let stamp = painted.clone();
    on_next_paint(window, move || stamp.set(Some((since_start_ms(), epoch_ns()))));
    let target = window.clone();
    crate::editor::after_next_frame(window, move || report(target, painted.get()));
}

/// Runs `f` inside the next frame's after-paint, once.
pub fn on_next_paint(window: &gtk::ApplicationWindow, f: impl FnOnce() + 'static) {
    let Some(clock) = window.frame_clock() else { return };
    let pending = RefCell::new(Some(f));
    let handler = Rc::new(RefCell::new(None));
    let handler_in = handler.clone();
    let id = clock.connect_after_paint(move |clock| {
        if let Some(f) = pending.borrow_mut().take() {
            f();
            if let Some(id) = handler_in.borrow_mut().take() {
                clock.disconnect(id);
            }
        }
    });
    *handler.borrow_mut() = Some(id);
    window.queue_draw();
}

fn since_start_ms() -> f64 {
    START.get().map_or(0.0, |s| s.elapsed().as_secs_f64() * 1000.0)
}

fn epoch_ns() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos())
}

/// `painted`: when the frame was painted, as (ms since main, ns since the epoch).
fn report(window: gtk::ApplicationWindow, painted: Option<(f64, u128)>) {
    if std::env::var_os("NEVIS_BENCH").is_some() {
        let (in_main, at) = painted.unwrap_or_else(|| (since_start_ms(), epoch_ns()));
        let since_launch = std::env::var("NEVIS_T0")
            .ok()
            .and_then(|t0| t0.trim().parse::<u128>().ok())
            .and_then(|t0| at.checked_sub(t0))
            .map(|ns| ns as f64 / 1e6);
        match since_launch {
            Some(ms) => eprintln!("nevis: text on screen {ms:.1} ms after launch ({in_main:.1} ms in main)"),
            None => eprintln!("nevis: text on screen {in_main:.1} ms after main()"),
        }
        #[cfg(feature = "bench")]
        if timing_run() {
            let first_ms = since_launch.unwrap_or(in_main);
            timing::start(&window, first_ms);
            return;
        }
    }
    // NEVIS_ACTIONS=win.reading,win.shortcuts: put the window in a state worth a picture, one
    // action at a time as a user would, so a file one of them opens has loaded before the next.
    let actions = std::env::var("NEVIS_ACTIONS").unwrap_or_default();
    let mut actions: Vec<String> = actions.split(',').filter(|a| !a.is_empty()).map(str::to_owned).collect();
    actions.reverse();
    glib::timeout_add_local(Duration::from_millis(150), move || {
        let Some(action) = actions.pop() else {
            finish(window.clone());
            return glib::ControlFlow::Break;
        };
        let (name, argument) = match action.split_once(':') {
            Some((name, argument)) => (name, Some(argument.to_variant())),
            None => (action.as_str(), None),
        };
        if WidgetExt::activate_action(&window, name, argument.as_ref()).is_err() {
            eprintln!("nevis: no action {name}");
        }
        glib::ControlFlow::Continue
    });
}

/// After the actions: typing, the picture and the exit.
fn finish(window: gtk::ApplicationWindow) {
    // Give deferred work (highlighting) time to land before typing, the picture and the exit.
    let wait = std::env::var("NEVIS_WAIT").ok().and_then(|ms| ms.parse().ok()).unwrap_or(500);
    glib::timeout_add_local_once(Duration::from_millis(wait), move || {
        let typed = type_text(&window) | paste_image(&window);
        let settle = std::env::var("NEVIS_SETTLE").ok().and_then(|ms| ms.parse().ok()).unwrap_or(300);
        let settle = Duration::from_millis(if typed { settle } else { 0 });
        // The picture right after a frame is painted (between frames a pending resize can
        // leave the window without a size), or after a second if the compositor isn't
        // drawing this window (another workspace, covered).
        glib::timeout_add_local_once(settle, move || {
            let painted = window.clone();
            let once = Rc::new(Cell::new(true));
            let fallback = once.clone();
            let late = window.clone();
            glib::timeout_add_local_once(Duration::from_secs(1), move || {
                if fallback.replace(false) {
                    finish_picture(&late);
                }
            });
            on_next_paint(&painted, move || {
                if once.replace(false) {
                    finish_picture(&window);
                }
            });
        });
    });
}

/// Saves the picture and quits.
fn finish_picture(window: &gtk::ApplicationWindow) {
    if let Some(path) = std::env::var_os("NEVIS_SNAPSHOT")
        && let Err(err) = snapshot(window, &path)
    {
        eprintln!("nevis: snapshot failed: {err}");
    }
    // Close the windows the normal way, so closing saves what it saves; if a "save changes?"
    // question holds one open, stop anyway shortly after.
    if WidgetExt::activate_action(window, "app.quit", None).is_err() {
        eprintln!("nevis: no app.quit action");
    }
    let app = window.application();
    glib::timeout_add_local_once(Duration::from_millis(300), move || {
        if let Some(app) = app {
            app.quit();
        }
    });
}

/// NEVIS_PASTE_IMAGE: the image pasting takes instead of the clipboard's.
pub fn pasted_image() -> Option<gtk::gdk::Texture> {
    std::env::var_os("NEVIS_PASTE_IMAGE").and_then(|path| gtk::gdk::Texture::from_filename(path).ok())
}

/// NEVIS_PASTE_IMAGE: pastes into the text view with the focus, as Ctrl+V would.
fn paste_image(window: &gtk::ApplicationWindow) -> bool {
    if std::env::var_os("NEVIS_PASTE_IMAGE").is_none() {
        return false;
    }
    let Some(view) = RootExt::focus(window).and_downcast::<gtk::TextView>() else {
        eprintln!("nevis: NEVIS_PASTE_IMAGE: no text view has focus");
        return false;
    };
    view.emit_paste_clipboard();
    true
}

/// NEVIS_TYPE: inserts the text where the focus is (a text view or field), as typing would.
fn type_text(window: &gtk::ApplicationWindow) -> bool {
    let Ok(text) = std::env::var("NEVIS_TYPE") else { return false };
    let focus = RootExt::focus(window);
    if let Some(view) = focus.clone().and_downcast::<gtk::TextView>() {
        let mut rest = text.as_str();
        while !rest.is_empty() {
            let (typed, key) = match rest.find('{').and_then(|open| Some((open, open + rest[open..].find('}')?))) {
                Some((open, close)) => (&rest[..open], Some(&rest[open + 1..close])),
                None => (rest, None),
            };
            if !typed.is_empty() {
                view.buffer().delete_selection(true, true);
                view.buffer().insert_interactive_at_cursor(typed, true);
            }
            if let Some(key) = key {
                press(&view, key);
            }
            rest = &rest[typed.len() + key.map_or(0, |key| key.len() + 2)..];
        }
    } else if let Some(field) = focus.and_downcast::<gtk::Editable>() {
        let (text, enter) = match text.strip_suffix('\n') {
            Some(text) => (text, true),
            None => (text.as_str(), false),
        };
        field.delete_selection();
        let mut position = field.position();
        field.insert_text(text, &mut position);
        field.set_position(position);
        // The focus is the field's inner GtkText; Enter there emits its "activate".
        if enter {
            field.emit_by_name::<()>("activate", &[]);
        }
    } else {
        eprintln!("nevis: NEVIS_TYPE: nothing to type into has focus");
        return false;
    }
    true
}

/// Presses `key` ("Tab", "S-Tab", "Enter", "End") in `view`: its key controllers first, as
/// GTK would, then the view's own binding for moving to the end.
fn press(view: &gtk::TextView, key: &str) {
    let (keyval, state) = match key {
        "Tab" => (gdk::Key::Tab, gdk::ModifierType::empty()),
        "S-Tab" => (gdk::Key::ISO_Left_Tab, gdk::ModifierType::SHIFT_MASK),
        "Enter" => (gdk::Key::Return, gdk::ModifierType::empty()),
        "End" => {
            let buffer = view.buffer();
            buffer.place_cursor(&buffer.end_iter());
            view.scroll_to_mark(&buffer.get_insert(), 0.0, false, 0.0, 0.0);
            return;
        }
        _ if key.starts_with("Line:") => {
            let buffer = view.buffer();
            let line = key[5..].parse::<i32>().unwrap_or(1) - 1;
            if let Some(iter) = buffer.iter_at_line(line) {
                buffer.place_cursor(&iter);
                let mark = buffer.create_mark(None, &iter, true);
                let view = view.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(100), move || {
                    view.scroll_to_mark(&mark, 0.0, true, 0.0, 0.0);
                });
            }
            return;
        }
        _ => return eprintln!("nevis: NEVIS_TYPE: no key {key}"),
    };
    let controllers = view.observe_controllers();
    for controller in (0..controllers.n_items()).filter_map(|i| controllers.item(i).and_downcast::<gtk::EventControllerKey>()) {
        if controller.emit_by_name::<bool>("key-pressed", &[&glib::translate::IntoGlib::into_glib(keyval), &0u32, &state]) {
            return;
        }
    }
    let character = if keyval == gdk::Key::Return { "\n" } else { "\t" };
    view.buffer().insert_interactive_at_cursor(character, true);
}

fn snapshot(window: &gtk::ApplicationWindow, path: &std::ffi::OsStr) -> Result<(), String> {
    // A window open over it (Settings) is what the actions were for: that one.
    let over = gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk::Window>().ok())
        .find(|w| w.is_visible() && w.transient_for().as_ref() == Some(window.upcast_ref()));
    let window = over.as_ref().unwrap_or(window.upcast_ref::<gtk::Window>());
    let content = window.child().ok_or("window has no content")?;
    // A window the compositor isn't drawing (another workspace) has its layout pending
    // forever: lay it out here, at its last size or else the size it opened at.
    let (width, height) = match (content.width(), content.height()) {
        (0, _) | (_, 0) => window.default_size(),
        size => size,
    };
    content.allocate(width.max(400), height.max(300), -1, None);
    let snap = gtk::Snapshot::new();
    // Draw the content now: copying its last frame gives nothing while a repaint is pending.
    window.snapshot_child(&content, &snap);
    let node = snap.to_node().ok_or("nothing was drawn")?;
    let renderer = window.renderer().ok_or("window has no renderer")?;
    renderer.render_texture(&node, None).save_to_png(path).map_err(|e| e.to_string())
}

/// Whether a Markdown note may open rendered (as the setting says): timing runs open it in
/// Live Preview, as `nevis-gpui` does, unless `NEVIS_BENCH_RENDERED=1`.
pub fn opens_rendered() -> bool {
    !timing_run() || std::env::var_os("NEVIS_BENCH_RENDERED").is_some_and(|v| v == "1")
}

/// Whether this is one of the `timing` runs (they skip debug-only checks that would skew them).
pub fn timing_run() -> bool {
    static RUN: OnceLock<bool> = OnceLock::new();
    *RUN.get_or_init(|| {
        cfg!(feature = "bench")
            && std::env::var("NEVIS_BENCH").is_ok_and(|m| ["open", "type", "type-frames", "scroll", "idle"].contains(&m.as_str()))
    })
}

/// The timing runs of ticket 01 (the GPUI move's go/no-go), measured as `nevis-gpui` measures
/// them (libnevis's `src/bench.rs`): each starts SETTLE after the first frame, records what the frame
/// clock presents, prints one `BENCH {json}` line on stdout and quits.
///
/// - `open`: only the first frame (with `NEVIS_T0`: from exec).
/// - `type`: a key every 33 ms at the end of the middle line; each key's latency is from the
///   edit to the end of the frame that shows it (after-paint).
/// - `type-frames`: a key in every frame's update phase; frame intervals and latencies.
/// - `scroll`: SCROLL_STEP px down every frame from the top, until the end; frame intervals.
/// - `idle`: context switches of all threads over 10 s.
#[cfg(feature = "bench")]
mod timing {
    use super::*;

    const SETTLE: Duration = Duration::from_secs(3);
    const KEYS: usize = 300;
    const KEY_EVERY: Duration = Duration::from_millis(33);
    const FRAME_KEYS: usize = 600;
    const SCROLL_STEP: f64 = 50.0;
    const SCROLL_FRAMES: usize = 12_000;
    const IDLE: Duration = Duration::from_secs(10);
    const TYPED: &str = "nevis types ";

    #[derive(Default)]
    struct Run {
        mode: String,
        first_ms: f64,
        running: bool,
        last_paint: Option<Instant>,
        frames: Vec<f64>,
        pending_key: Option<Instant>,
        latencies: Vec<f64>,
        typed: usize,
        finished: bool,
    }

    impl Run {
        fn next_char(&mut self) -> &'static str {
            let i = self.typed % TYPED.len();
            self.typed += 1;
            &TYPED[i..i + 1]
        }
    }

    fn stats(name: &str, values: &[f64]) -> String {
        let mut v = values.to_vec();
        v.sort_by(f64::total_cmp);
        let at = |p: f64| if v.is_empty() { -1.0 } else { v[((v.len() - 1) as f64 * p) as usize] };
        let over = v.iter().filter(|&&t| t > 25.0).count();
        let pct = if v.is_empty() { 0.0 } else { over as f64 * 100.0 / v.len() as f64 };
        format!(
            "\"{name}_n\":{},\"{name}_p50\":{:.2},\"{name}_p95\":{:.2},\"{name}_p99\":{:.2},\"{name}_max\":{:.2},\"{name}_over25\":{over},\"{name}_over25_pct\":{pct:.2}",
            v.len(),
            at(0.5),
            at(0.95),
            at(0.99),
            at(1.0)
        )
    }

    fn context_switches() -> u64 {
        let Ok(tasks) = std::fs::read_dir("/proc/self/task") else { return 0 };
        tasks
            .flatten()
            .filter_map(|t| std::fs::read_to_string(t.path().join("status")).ok())
            .flat_map(|status| {
                status
                    .lines()
                    .filter(|l| l.contains("ctxt_switches"))
                    .filter_map(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
                    .collect::<Vec<_>>()
            })
            .sum()
    }

    fn finish(window: &gtk::ApplicationWindow, run: &Rc<RefCell<Run>>, bytes: i32) {
        let mut r = run.borrow_mut();
        if std::mem::replace(&mut r.finished, true) {
            return;
        }
        let mut line = format!(
            "BENCH {{\"app\":\"gtk\",\"mode\":\"{}\",\"first_frame_ms\":{:.1},\"chars\":{bytes}",
            r.mode, r.first_ms
        );
        if !r.frames.is_empty() && r.mode != "type" {
            line += &format!(",{}", stats("frame", &r.frames));
        }
        if !r.latencies.is_empty() {
            line += &format!(",{}", stats("key", &r.latencies));
        }
        println!("{line}}}");
        finish_picture(window);
    }

    pub fn start(window: &gtk::ApplicationWindow, first_ms: f64) {
        let mode = std::env::var("NEVIS_BENCH").unwrap_or_default();
        println!("BENCH_FIRST_FRAME {first_ms:.1}");
        let run = Rc::new(RefCell::new(Run { mode: mode.clone(), first_ms, ..Default::default() }));
        let Some(view) = RootExt::focus(window).and_downcast::<gtk::TextView>() else {
            eprintln!("nevis: NEVIS_BENCH: no text view has focus");
            return finish(window, &run, 0);
        };
        let buffer = view.buffer();
        let chars = buffer.char_count();
        if mode == "open" {
            return finish(window, &run, chars);
        }
        if mode.starts_with("type") {
            // The end of the middle line, scrolled into view during the settle.
            if let Some(mut at) = buffer.iter_at_line(buffer.line_count() / 2) {
                if !at.ends_line() {
                    at.forward_to_line_end();
                }
                buffer.place_cursor(&at);
                view.scroll_to_mark(&buffer.get_insert(), 0.0, true, 0.0, 0.5);
            }
        }
        let Some(clock) = window.frame_clock() else {
            eprintln!("nevis: NEVIS_BENCH: no frame clock");
            return finish(window, &run, chars);
        };
        let painted = run.clone();
        clock.connect_after_paint(move |_| {
            let mut r = painted.borrow_mut();
            if !r.running {
                return;
            }
            let now = Instant::now();
            if let Some(last) = r.last_paint.replace(now) {
                r.frames.push((now - last).as_secs_f64() * 1e3);
            }
            if let Some(t0) = r.pending_key.take() {
                r.latencies.push(t0.elapsed().as_secs_f64() * 1e3);
            }
        });
        let window = window.clone();
        glib::timeout_add_local_once(SETTLE, move || {
            run.borrow_mut().running = true;
            match mode.as_str() {
                "idle" => {
                    let before = context_switches();
                    glib::timeout_add_local_once(IDLE, move || {
                        let per_s = (context_switches() - before) as f64 / IDLE.as_secs_f64();
                        println!("BENCH {{\"app\":\"gtk\",\"mode\":\"idle\",\"wakeups_per_s\":{per_s:.1}}}");
                        run.borrow_mut().finished = true;
                        finish_picture(&window);
                    });
                }
                "type" => {
                    glib::timeout_add_local(KEY_EVERY, move || {
                        let ch = {
                            let mut r = run.borrow_mut();
                            if r.typed >= KEYS {
                                drop(r);
                                let (window, run) = (window.clone(), run.clone());
                                glib::timeout_add_local_once(Duration::from_millis(300), move || finish(&window, &run, chars));
                                return glib::ControlFlow::Break;
                            }
                            r.pending_key = Some(Instant::now());
                            r.next_char()
                        };
                        buffer.insert_interactive_at_cursor(ch, true);
                        glib::ControlFlow::Continue
                    });
                }
                "type-frames" => {
                    view.add_tick_callback(move |_, _| {
                        let ch = {
                            let mut r = run.borrow_mut();
                            if r.typed >= FRAME_KEYS {
                                drop(r);
                                let (window, run) = (window.clone(), run.clone());
                                glib::idle_add_local_once(move || finish(&window, &run, chars));
                                return glib::ControlFlow::Break;
                            }
                            r.pending_key = Some(Instant::now());
                            r.next_char()
                        };
                        buffer.insert_interactive_at_cursor(ch, true);
                        glib::ControlFlow::Continue
                    });
                }
                "scroll" => {
                    let adjustment = view.vadjustment();
                    let stuck = Cell::new(0);
                    view.add_tick_callback(move |_, _| {
                        let Some(adjustment) = adjustment.as_ref() else {
                            finish(&window, &run, chars);
                            return glib::ControlFlow::Break;
                        };
                        let before = adjustment.value();
                        adjustment.set_value(before + SCROLL_STEP);
                        // At the end the value stops moving (the height is known by then).
                        stuck.set(if adjustment.value() <= before { stuck.get() + 1 } else { 0 });
                        if stuck.get() > 30 || run.borrow().frames.len() >= SCROLL_FRAMES {
                            finish(&window, &run, chars);
                            return glib::ControlFlow::Break;
                        }
                        glib::ControlFlow::Continue
                    });
                }
                other => {
                    eprintln!("nevis: NEVIS_BENCH={other}: not a mode");
                    finish(&window, &run, chars);
                }
            }
        });
    }
}

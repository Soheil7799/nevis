//! Timing hooks for ticket 01, the same in GTK nevis (`src/devhooks.rs`), driven by
//! `NEVIS_BENCH=<mode>`. Each prints one `BENCH {json}` line on stdout and quits.
//!
//! - `open`: the first frame with text on screen, then quit. With `NEVIS_T0=$(date +%s%N)`
//!   the time counts from exec (cold start with a small note, opening with a 1 MB one).
//! - `type`: a key every 33 ms (30 a second) at the end of the middle paragraph; each key's
//!   latency is from the edit to the end of presenting the frame that shows it (includes the
//!   wait for the next frame, not the compositor's own time).
//! - `type-frames`: a key at the start of every frame; frame intervals and edit-to-present.
//! - `scroll`: SCROLL_STEP px down every frame, top to bottom; frame intervals.
//! - `idle`: context switches of all the app's threads over 10 s (a wakeup count).
//!
//! Every mode starts SETTLE after the first frame, as loom's toolkit bench does.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{Context, Window};

use crate::editor::Editor;

const SETTLE: Duration = Duration::from_secs(3);
const KEYS: usize = 300;
const KEY_EVERY: Duration = Duration::from_millis(33);
const FRAME_KEYS: usize = 600;
/// How far one frame of a scroll run scrolls, in pixels.
pub const SCROLL_STEP: f32 = 50.;
/// A scroll run stops here even if the end isn't reached.
const SCROLL_FRAMES: usize = 12_000;
const IDLE: Duration = Duration::from_secs(10);
/// What `type` modes insert, a character at a time.
const TYPED: &str = "nevis types ";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Open,
    Type,
    TypeFrames,
    Scroll,
    Idle,
}

impl Mode {
    /// As `NEVIS_BENCH` names it.
    fn name(self) -> &'static str {
        match self {
            Mode::Open => "open",
            Mode::Type => "type",
            Mode::TypeFrames => "type-frames",
            Mode::Scroll => "scroll",
            Mode::Idle => "idle",
        }
    }
}

/// A timing run under way (`NEVIS_BENCH`, the `bench` feature only).
pub struct Bench {
    mode: Mode,
    /// Milliseconds between exec (`NEVIS_T0`) and `start`.
    exec_offset_ms: f64,
    start: Instant,
    first_asked: bool,
    first_ms: Option<f64>,
    running: bool,
    last_paint: Option<Instant>,
    frames: Vec<f64>,
    /// When the edit the next paint shows was made.
    pending_key: Option<Instant>,
    latencies: Vec<f64>,
    /// When this frame's layout started, and each frame's layout-to-paint-end time.
    pub layout_started: Option<Instant>,
    work: Vec<f64>,
    typed: usize,
    /// The scroll into the top paragraph at the last frame (`scroll`, one-paragraph notes).
    last_offset: Option<f32>,
}

impl Bench {
    /// The run `NEVIS_BENCH` names; `None` without the `bench` feature or the variable.
    pub fn from_env() -> Option<Self> {
        if !cfg!(feature = "bench") {
            return None;
        }
        let mode = match var("NEVIS_BENCH")?.as_str() {
            "open" => Mode::Open,
            "type" => Mode::Type,
            "type-frames" => Mode::TypeFrames,
            "scroll" => Mode::Scroll,
            "idle" => Mode::Idle,
            other => {
                eprintln!(
                    "libnevis: NEVIS_BENCH={other}: not a mode (open, type, type-frames, scroll, idle)"
                );
                return None;
            }
        };
        let now_ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let t0 = var("NEVIS_T0")
            .and_then(|t| t.trim().parse::<u128>().ok());
        let exec_offset_ms = t0.map_or(0.0, |t0| now_ns.saturating_sub(t0) as f64 / 1e6);
        Some(Bench {
            mode,
            exec_offset_ms,
            start: Instant::now(),
            first_asked: false,
            first_ms: None,
            running: false,
            last_paint: None,
            frames: Vec::new(),
            pending_key: None,
            latencies: Vec::new(),
            layout_started: None,
            work: Vec::new(),
            typed: 0,
            last_offset: None,
        })
    }

    fn since_exec_ms(&self) -> f64 {
        self.exec_offset_ms + self.start.elapsed().as_secs_f64() * 1e3
    }

    fn next_char(&mut self) -> &'static str {
        let i = self.typed % TYPED.len();
        self.typed += 1;
        &TYPED[i..i + 1]
    }
}

/// An environment variable: read only in the `bench` feature's build.
fn var(name: &str) -> Option<String> {
    #[cfg(feature = "bench")]
    return std::env::var(name).ok();
    #[cfg(not(feature = "bench"))]
    {
        let _ = name;
        None
    }
}

thread_local! {
    /// Milliseconds spent in each part of the layout (shaping, line geometry), for finding
    /// where a frame's time goes.
    static PARTS: std::cell::Cell<[f64; 2]> = const { std::cell::Cell::new([0.0; 2]) };
}

/// Adds the time since `since` to part `part` (0: shaping, 1: line geometry).
pub fn part(part: usize, since: Instant) {
    PARTS.with(|p| {
        let mut v = p.get();
        v[part] += since.elapsed().as_secs_f64() * 1e3;
        p.set(v);
    });
}

/// Sorted stats of `values` (ms) as JSON fields named `name_…`.
pub fn stats(name: &str, values: &[f64]) -> String {
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    let at = |p: f64| {
        if v.is_empty() {
            -1.0
        } else {
            v[((v.len() - 1) as f64 * p) as usize]
        }
    };
    let over = v.iter().filter(|&&t| t > 25.0).count();
    let pct = if v.is_empty() {
        0.0
    } else {
        over as f64 * 100.0 / v.len() as f64
    };
    format!(
        "\"{name}_n\":{},\"{name}_p50\":{:.2},\"{name}_p95\":{:.2},\"{name}_p99\":{:.2},\"{name}_max\":{:.2},\"{name}_over25\":{over},\"{name}_over25_pct\":{pct:.2}",
        v.len(),
        at(0.5),
        at(0.95),
        at(0.99),
        at(1.0)
    )
}

/// All of this process's context switches so far (every thread).
pub fn context_switches() -> u64 {
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return 0;
    };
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

fn finish(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(b) = editor.bench.as_ref() else {
        return;
    };
    let mut line = format!(
        "BENCH {{\"app\":\"gpui\",\"mode\":\"{}\",\"first_frame_ms\":{:.1},\"bytes\":{}",
        b.mode.name(),
        b.first_ms.unwrap_or(-1.0),
        editor.rope.len_bytes()
    );
    if !b.frames.is_empty() {
        line += &format!(",{}", stats("frame", &b.frames));
    }
    if !b.latencies.is_empty() {
        line += &format!(",{}", stats("key", &b.latencies));
    }
    if !b.work.is_empty() {
        line += &format!(",{}", stats("work", &b.work));
    }
    let parts = PARTS.with(|p| p.get());
    let frames = b.work.len().max(1) as f64;
    line += &format!(
        ",\"shape_ms_per_frame\":{:.2},\"geometry_ms_per_frame\":{:.2}",
        parts[0] / frames,
        parts[1] / frames
    );
    println!("{line}}}");
    cx.quit();
}

/// Called at the end of every paint of the editor.
pub fn painted(editor: &mut Editor, window: &mut Window, cx: &mut Context<Editor>) {
    let Some(b) = editor.bench.as_mut() else {
        return;
    };
    let now = Instant::now();
    if !b.first_asked {
        b.first_asked = true;
        // Runs once this frame has been presented: the request-frame callback finishes first.
        cx.spawn(async move |this, cx| {
            this.update(cx, first_presented).ok();
        })
        .detach();
    }
    if !b.running {
        return;
    }
    if let Some(last) = b.last_paint.replace(now) {
        b.frames.push((now - last).as_secs_f64() * 1e3);
    }
    if let Some(started) = b.layout_started.take() {
        b.work.push((now - started).as_secs_f64() * 1e3);
    }
    if let Some(t0) = b.pending_key.take() {
        cx.spawn(async move |this, cx| {
            let ms = t0.elapsed().as_secs_f64() * 1e3;
            this.update(cx, |editor, _| {
                if let Some(b) = editor.bench.as_mut() {
                    b.latencies.push(ms);
                }
            })
            .ok();
        })
        .detach();
    }
    let entity = cx.entity();
    match b.mode {
        Mode::Scroll => {
            // At the last paragraph; in a one-paragraph note, once scrolling stops moving it.
            let offset = f32::from(editor.top_offset());
            let (top, lines) = (editor.at_line(), editor.rope.len_lines());
            let Some(b) = editor.bench.as_mut() else {
                return;
            };
            let end = if lines > 1 {
                top + 1 >= lines
            } else {
                b.last_offset.replace(offset) == Some(offset)
            };
            if b.frames.len() >= SCROLL_FRAMES || end {
                b.running = false;
                return finish(editor, cx);
            }
            window.on_next_frame(move |_, cx| {
                entity.update(cx, |editor, cx| {
                    editor.pending_scroll += gpui::px(SCROLL_STEP);
                    cx.notify();
                });
            });
        }
        Mode::TypeFrames => {
            if b.typed >= FRAME_KEYS {
                b.running = false;
                // Let the last stamp land.
                cx.spawn(async move |this, cx| {
                    this.update(cx, finish).ok();
                })
                .detach();
                return;
            }
            window.on_next_frame(move |_, cx| entity.update(cx, type_one));
        }
        _ => {}
    }
}

fn type_one(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(b) = editor.bench.as_mut() else {
        return;
    };
    let ch = b.next_char();
    b.pending_key = Some(Instant::now());
    let at = editor.cursor();
    editor.apply(at..at, ch, true);
    cx.notify();
}

fn first_presented(editor: &mut Editor, cx: &mut Context<Editor>) {
    let Some(b) = editor.bench.as_mut() else {
        return;
    };
    let ms = b.since_exec_ms();
    b.first_ms = Some(ms);
    println!("BENCH_FIRST_FRAME {ms:.1}");
    let mode = b.mode;
    if mode == Mode::Open {
        return finish(editor, cx);
    }
    if matches!(mode, Mode::Type | Mode::TypeFrames) {
        // The end of the middle paragraph, scrolled into view during the settle.
        let middle = editor.rope.len_lines() / 2;
        let end = editor.rope.line_to_byte(middle) + editor.line_text(middle).len();
        editor.move_to(end, cx);
    }
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(SETTLE).await;
        let switches = this
            .update(cx, |editor, cx| {
                if let Some(b) = editor.bench.as_mut() {
                    b.running = true;
                }
                cx.notify();
                context_switches()
            })
            .ok()?;
        match mode {
            Mode::Idle => {
                cx.background_executor().timer(IDLE).await;
                let per_s = (context_switches() - switches) as f64 / IDLE.as_secs_f64();
                println!(
                    "BENCH {{\"app\":\"gpui\",\"mode\":\"idle\",\"wakeups_per_s\":{per_s:.1}}}"
                );
                this.update(cx, |_, cx| cx.quit()).ok();
            }
            Mode::Type => {
                for _ in 0..KEYS {
                    cx.background_executor().timer(KEY_EVERY).await;
                    this.update(cx, type_one).ok()?;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                this.update(cx, |editor, cx| {
                    if let Some(b) = editor.bench.as_mut() {
                        // Only key latencies count here: frames come only with keys.
                        b.frames.clear();
                    }
                    finish(editor, cx);
                })
                .ok();
            }
            _ => {}
        }
        Some(())
    })
    .detach();
}

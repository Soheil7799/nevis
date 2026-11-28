//! Tooltips: the timing rules on their own, the placement, and the whole layer in a headless
//! GPUI window (no display server) under a moving pointer, Escape and keyboard focus.

use std::time::{Duration, Instant};

use gpui::{
    AppContext, AsyncApp, Bounds, Context, Entity, FocusHandle, IntoElement, Keystroke, Modifiers, MouseMoveEvent,
    ParentElement, PlatformInput, Render, Styled, Window, WindowBounds, WindowHandle, WindowOptions, div, point,
    prelude::*, px, size,
};

use super::{Machine, Phase, Timer, Timing, Tooltip, TooltipLayer, WithTooltip, place};
use crate::Style;

const TIMING: Timing = Timing {
    show_delay: Duration::from_millis(500),
    hide_delay: Duration::from_millis(100),
    grace: Duration::from_millis(300),
};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn a_first_tooltip_waits_for_the_show_delay() {
    let (mut m, t0) = (Machine::default(), Instant::now());
    assert_eq!(m.enter("a", t0, &TIMING), Timer::After(ms(500)));
    assert_eq!((m.current(), m.shown()), (Some(&"a"), None));
    m.elapse(t0 + ms(500));
    assert_eq!(m.shown(), Some(&"a"));
}

#[test]
fn leaving_before_the_delay_shows_nothing() {
    let (mut m, t0) = (Machine::default(), Instant::now());
    m.enter("a", t0, &TIMING);
    assert_eq!(m.leave(&"a", t0 + ms(200), &TIMING), Timer::Stop);
    assert_eq!(m.current(), None);
    // No tooltip went, so no grace period: the next one waits too.
    assert_eq!(m.enter("b", t0 + ms(250), &TIMING), Timer::After(ms(500)));
}

#[test]
fn a_tooltip_stays_for_the_hide_delay_and_comes_back_on_return() {
    let (mut m, t0) = (Machine::default(), Instant::now());
    m.enter("a", t0, &TIMING);
    m.elapse(t0);
    assert_eq!(m.leave(&"a", t0, &TIMING), Timer::After(ms(100)));
    assert_eq!(m.shown(), Some(&"a"));
    assert_eq!(m.enter("a", t0 + ms(50), &TIMING), Timer::Stop);
    assert_eq!(m.current, Some(("a", Phase::Shown)));
    m.leave(&"a", t0 + ms(60), &TIMING);
    m.elapse(t0 + ms(160));
    assert_eq!(m.shown(), None);
}

#[test]
fn within_the_grace_period_the_next_tooltip_shows_at_once() {
    let (mut m, t0) = (Machine::default(), Instant::now());
    m.enter("a", t0, &TIMING);
    m.elapse(t0);
    // Straight from one to the next, whichever event comes first.
    assert_eq!(m.enter("b", t0 + ms(10), &TIMING), Timer::Stop);
    assert_eq!(m.leave(&"a", t0 + ms(10), &TIMING), Timer::Keep);
    assert_eq!(m.shown(), Some(&"b"));
    // Gone, then the next within the grace period, then one after it.
    m.leave(&"b", t0 + ms(20), &TIMING);
    m.elapse(t0 + ms(120));
    assert_eq!(m.enter("c", t0 + ms(420), &TIMING), Timer::Stop);
    m.leave(&"c", t0 + ms(430), &TIMING);
    m.elapse(t0 + ms(530));
    assert_eq!(m.enter("d", t0 + ms(831), &TIMING), Timer::After(ms(500)));
}

#[test]
fn a_dismissed_tooltip_stays_away_until_the_pointer_leaves() {
    let (mut m, t0) = (Machine::default(), Instant::now());
    m.enter("a", t0, &TIMING);
    m.elapse(t0);
    assert!(m.dismiss());
    assert!(!m.dismiss());
    assert_eq!(m.enter("a", t0, &TIMING), Timer::Keep);
    assert_eq!(m.current(), None);
    m.leave(&"a", t0, &TIMING);
    // No grace period after Escape.
    assert_eq!(m.enter("a", t0 + ms(10), &TIMING), Timer::After(ms(500)));
}

#[test]
fn a_press_dismisses_only_its_own_tooltip() {
    let (mut m, t0) = (Machine::default(), Instant::now());
    m.enter("a", t0, &TIMING);
    m.elapse(t0);
    // "a" leaving, the press lands on "b" before "b"'s enter: "a"'s tooltip is not "b"'s.
    m.leave(&"a", t0, &TIMING);
    assert!(!m.press(&"b"));
    assert_eq!(m.shown(), Some(&"a"));
    assert_eq!(m.dismissed, None);
    assert!(m.press(&"a"));
    assert_eq!(m.shown(), None);
    assert_eq!(m.enter("a", t0, &TIMING), Timer::Keep, "put away until the pointer leaves");
}

#[test]
fn zero_delays_show_and_hide_at_once() {
    let timing = Timing { show_delay: Duration::ZERO, hide_delay: Duration::ZERO, grace: Duration::ZERO };
    let (mut m, t0) = (Machine::default(), Instant::now());
    assert_eq!(m.enter("a", t0, &timing), Timer::Stop);
    assert_eq!(m.shown(), Some(&"a"));
    assert_eq!(m.leave(&"a", t0, &timing), Timer::Stop);
    assert_eq!(m.shown(), None);
}

#[test]
fn a_vanished_element_takes_its_tooltip_and_leaves_the_grace_period() {
    let (mut m, t0) = (Machine::default(), Instant::now());
    m.enter("a", t0, &TIMING);
    m.elapse(t0);
    m.forget(t0);
    assert_eq!(m.current(), None);
    assert_eq!(m.enter("b", t0 + ms(100), &TIMING), Timer::Stop);
}

fn bounds(x: f32, y: f32, w: f32, h: f32) -> Bounds<gpui::Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
}

#[test]
fn a_tooltip_sits_below_at_the_start_edge_inside_the_window() {
    let window = size(px(400.), px(300.));
    let tip = size(px(100.), px(24.));
    let at = |trigger, rtl| place(trigger, tip, window, rtl);
    // Below, its left edge on the element's in left-to-right text, its right edge in Persian.
    assert_eq!(at(bounds(50., 50., 30., 20.), false), point(px(50.), px(74.)));
    assert_eq!(at(bounds(150., 50., 30., 20.), true), point(px(80.), px(74.)));
    // No room below: above.
    assert_eq!(at(bounds(50., 270., 30., 20.), false), point(px(50.), px(242.)));
    // At the window's edges: moved in.
    assert_eq!(at(bounds(350., 50., 30., 20.), false), point(px(296.), px(74.)));
    assert_eq!(at(bounds(0., 50., 30., 20.), true), point(px(4.), px(74.)));
    // Wider than the window: its start stays in.
    assert_eq!(place(bounds(0., 0., 10., 10.), size(px(500.), px(20.)), window, false).x, px(4.));
}

/// Three elements with tooltips over a layer: `a` and `b` side by side, `c` focusable.
struct Probe {
    layer: Entity<TooltipLayer>,
    focus: FocusHandle,
    show_a: bool,
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let cell = |id: &'static str, x: f32| div().id(id).absolute().left(px(x)).top(px(100.)).w(px(80.)).h(px(30.));
        div()
            .size_full()
            .when(self.show_a, |d| d.child(cell("a", 100.).with_tooltip(&self.layer, Tooltip::new("Alpha"))))
            .child(cell("b", 180.).with_tooltip(&self.layer, Tooltip::new("Beta").keys("Ctrl+B")))
            .child(cell("c", 300.).track_focus(&self.focus).with_tooltip(&self.layer, Tooltip::new("Gamma").focus(&self.focus)))
            .child(self.layer.clone())
    }
}

fn with_probe(test: impl AsyncFnOnce(WindowHandle<Probe>, &mut AsyncApp) + 'static) {
    gpui_platform::headless().run(move |cx| {
        let bounds = bounds(0., 0., 600., 400.);
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        let window = cx
            .open_window(options, |window, cx| {
                let style = Style::from_colors(gpui::white(), gpui::black(), gpui::blue());
                let layer = cx.new(|cx| {
                    let mut layer = TooltipLayer::new(style, window, cx);
                    layer.set_timing(Timing { show_delay: ms(150), hide_delay: ms(30), grace: ms(200) });
                    layer
                });
                cx.new(|cx| Probe { layer, focus: cx.focus_handle(), show_a: true })
            })
            .unwrap();
        cx.spawn(async move |cx| {
            draw(window, cx);
            test(window, cx).await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

fn draw(window: WindowHandle<Probe>, cx: &mut AsyncApp) {
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx)).unwrap();
}

fn point_at(window: WindowHandle<Probe>, x: f32, y: f32, cx: &mut AsyncApp) {
    let moved = MouseMoveEvent { position: point(px(x), px(y)), pressed_button: None, modifiers: Modifiers::none() };
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(PlatformInput::MouseMove(moved), cx);
    })
    .unwrap();
    draw(window, cx);
}

fn key(window: WindowHandle<Probe>, keys: &'static str, cx: &mut AsyncApp) {
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_keystroke(Keystroke::parse(keys).unwrap(), cx);
    })
    .unwrap();
    draw(window, cx);
}

async fn wait(window: WindowHandle<Probe>, millis: u64, cx: &mut AsyncApp) {
    cx.background_executor().timer(ms(millis)).await;
    draw(window, cx);
}

fn shown(window: WindowHandle<Probe>, cx: &mut AsyncApp) -> Option<String> {
    window.read_with(cx, |probe, cx| probe.layer.read(cx).shown().map(|s| s.to_string())).unwrap()
}

#[test]
fn hover_waits_then_the_neighbour_shows_at_once_and_escape_puts_it_away() {
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = seen.clone();
    with_probe(async move |window, cx| {
        let note = |cx: &mut AsyncApp| log.borrow_mut().push(shown(window, cx));
        point_at(window, 140., 115., cx);
        note(cx); // On "a", before the show delay.
        wait(window, 250, cx).await;
        note(cx); // After it.
        point_at(window, 200., 115., cx);
        note(cx); // On "b": at once.
        key(window, "escape", cx);
        note(cx); // Put away,
        point_at(window, 210., 118., cx);
        note(cx); // and kept away while the pointer stays.
        point_at(window, 140., 115., cx);
        wait(window, 250, cx).await;
        note(cx); // On "a" again.
        window.update(cx, |probe, _, cx| {
            probe.show_a = false;
            cx.notify();
        })
        .unwrap();
        draw(window, cx);
        draw(window, cx);
        note(cx); // "a" removed: its tooltip with it.
    });
    let seen = seen.borrow();
    let seen: Vec<Option<&str>> = seen.iter().map(|s| s.as_deref()).collect();
    assert_eq!(seen, [None, Some("Alpha"), Some("Beta"), None, None, Some("Alpha"), None]);
}

#[test]
fn keyboard_focus_shows_the_tooltip_and_a_click_does_not() {
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = seen.clone();
    with_probe(async move |window, cx| {
        let note = |cx: &mut AsyncApp| log.borrow_mut().push(shown(window, cx));
        let focus = |cx: &mut AsyncApp, on: bool| {
            window
                .update(cx, |probe, window, cx| match on {
                    true => window.focus(&probe.focus, cx),
                    false => window.blur(cx),
                })
                .unwrap();
            draw(window, cx);
        };
        // After a key, as Tab would.
        key(window, "shift-a", cx);
        focus(cx, true);
        wait(window, 250, cx).await;
        note(cx);
        focus(cx, false);
        wait(window, 80, cx).await;
        note(cx);
        // After the pointer.
        point_at(window, 500., 300., cx);
        focus(cx, true);
        wait(window, 250, cx).await;
        note(cx);
    });
    let seen = seen.borrow();
    let seen: Vec<Option<&str>> = seen.iter().map(|s| s.as_deref()).collect();
    assert_eq!(seen, [Some("Gamma"), None, None]);
}

#[test]
fn an_element_removed_while_its_tooltip_waits_shows_none() {
    let seen = std::rc::Rc::new(std::cell::RefCell::new(None));
    let log = seen.clone();
    with_probe(async move |window, cx| {
        point_at(window, 140., 115., cx);
        wait(window, 50, cx).await;
        window
            .update(cx, |probe, _, cx| {
                probe.show_a = false;
                cx.notify();
            })
            .unwrap();
        draw(window, cx);
        // The show delay runs out with "a" gone.
        wait(window, 250, cx).await;
        *log.borrow_mut() = Some(shown(window, cx));
    });
    assert_eq!(*seen.borrow(), Some(None));
}

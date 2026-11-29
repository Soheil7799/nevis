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

/// Elements with tooltips over a layer: `a` and `b` side by side, `c` focusable, `h` below
/// them with a hoverable tooltip of its own content.
struct Probe {
    layer: Entity<TooltipLayer>,
    focus: FocusHandle,
    show_a: bool,
    /// How often `h`'s tooltip content was built.
    built: std::rc::Rc<std::cell::Cell<usize>>,
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let cell = |id: &'static str, x: f32| div().id(id).absolute().left(px(x)).top(px(100.)).w(px(80.)).h(px(30.));
        div()
            .size_full()
            .when(self.show_a, |d| d.child(cell("a", 100.).with_tooltip(&self.layer, Tooltip::new("Alpha"))))
            .child(cell("b", 180.).with_tooltip(&self.layer, Tooltip::new("Beta").keys("Ctrl+B")))
            .child(cell("l", 400.).top(px(200.)).with_tooltip(&self.layer, Tooltip::new(LONG)))
            .child(cell("c", 300.).track_focus(&self.focus).with_tooltip(&self.layer, Tooltip::new("Gamma").focus(&self.focus)))
            .child(cell("h", 100.).top(px(250.)).with_tooltip(&self.layer, {
                let built = self.built.clone();
                Tooltip::new("Hover").hoverable(true).content(move |_, _| {
                    built.set(built.get() + 1);
                    div().w(px(120.)).h(px(40.)).child("Rich").into_any_element()
                })
            }))
            .child(self.layer.clone())
    }
}

/// A text much longer than a tooltip's widest box: it has to wrap.
const LONG: &str = "loomd 0.7.5 runs your agents, jobs and bridges. It ran before this window (a service, or another window): closing this one leaves it running.";

fn with_probe(test: impl AsyncFnOnce(WindowHandle<Probe>, &mut AsyncApp) + 'static) {
    let open = |cx: &mut gpui::App| {
        let bounds = bounds(0., 0., 600., 400.);
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        cx.open_window(options, |window, cx| {
            let style = Style::from_colors(gpui::white(), gpui::black(), gpui::blue());
            let layer = cx.new(|cx| {
                let mut layer = TooltipLayer::new(style, window, cx);
                layer.set_timing(Timing { show_delay: ms(150), hide_delay: ms(30), grace: ms(200) });
                layer
            });
            cx.new(|cx| Probe { layer, focus: cx.focus_handle(), show_a: true, built: Default::default() })
        })
        .unwrap()
    };
    crate::headless(open, async |window, cx| {
        draw(window, cx);
        test(window, cx).await;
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

#[test]
fn a_hoverable_tooltip_stays_while_the_pointer_is_on_it_and_a_plain_one_does_not() {
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = seen.clone();
    with_probe(async move |window, cx| {
        let note = |cx: &mut AsyncApp| log.borrow_mut().push(shown(window, cx));
        // On "h", then across the gap onto its tooltip, and staying there past the hide delay.
        point_at(window, 140., 265., cx);
        wait(window, 250, cx).await;
        note(cx);
        point_at(window, 140., 282., cx);
        point_at(window, 110., 300., cx);
        wait(window, 80, cx).await;
        note(cx);
        // Back onto "h": still there; then away from both: gone after the hide delay.
        point_at(window, 140., 265., cx);
        wait(window, 80, cx).await;
        note(cx);
        point_at(window, 110., 300., cx);
        point_at(window, 500., 380., cx);
        wait(window, 80, cx).await;
        note(cx);
        // "b"'s tooltip is not hoverable: onto where it shows, it goes all the same.
        point_at(window, 200., 115., cx);
        wait(window, 250, cx).await;
        note(cx);
        point_at(window, 190., 140., cx);
        wait(window, 80, cx).await;
        note(cx);
        let built = window.read_with(cx, |probe, _| probe.built.get()).unwrap();
        assert!(built > 0, "the content was drawn");
    });
    let seen = seen.borrow();
    let seen: Vec<Option<&str>> = seen.iter().map(|s| s.as_deref()).collect();
    assert_eq!(seen, [Some("Hover"), Some("Hover"), Some("Hover"), None, Some("Beta"), None]);
}

/// A view drawn from its cache (as loom draws its chat and sidebar), holding two elements with
/// tooltips: `d` for the pointer, `e` focusable, and `f` for the pointer with a hover style, as
/// loom's buttons have (its hover redraws the view, so `f` gets a new hitbox after the pointer
/// came onto it).
struct Inner {
    layer: Entity<TooltipLayer>,
    focus: FocusHandle,
    /// Whether `f` is drawn.
    show_f: bool,
    /// How often the view was rendered (not taken from its cache).
    renders: usize,
    /// How often `f`'s tooltip was painted.
    painted: std::rc::Rc<std::cell::Cell<usize>>,
}

impl Render for Inner {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let cell = |id: &'static str, x: f32| div().id(id).absolute().left(px(x)).top(px(100.)).w(px(80.)).h(px(30.));
        let hovered = div().id("f").absolute().left(px(100.)).top(px(200.)).w(px(80.)).h(px(30.)).hover(|s| s.bg(gpui::red()));
        let painted = self.painted.clone();
        let phi = Tooltip::new("Phi").content(move |_, _| {
            let painted = painted.clone();
            gpui::canvas(|_, _, _| (), move |_, _, _, _| painted.set(painted.get() + 1)).w(px(20.)).h(px(10.)).into_any_element()
        });
        div()
            .size_full()
            .child(cell("d", 100.).with_tooltip(&self.layer, Tooltip::new("Delta")))
            .child(cell("e", 300.).track_focus(&self.focus).with_tooltip(&self.layer, Tooltip::new("Epsilon").focus(&self.focus)))
            .when(self.show_f, |d| d.child(hovered.with_tooltip(&self.layer, phi)))
    }
}

/// The window's root: the cached view while `show`, and the layer.
struct Outer {
    layer: Entity<TooltipLayer>,
    inner: Entity<Inner>,
    show: bool,
}

impl Render for Outer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let cached = gpui::StyleRefinement::default().size_full();
        div().size_full().when(self.show, |d| d.child(self.inner.clone().cached(cached))).child(self.layer.clone())
    }
}

/// Opens an `Outer` in a headless window, drawn once, runs `test` on it, and returns what
/// `test` noted (the tooltip shown at each note).
fn with_cached(test: impl AsyncFnOnce(WindowHandle<Outer>, &mut AsyncApp, &dyn Fn(&mut AsyncApp)) + 'static) -> Vec<Option<String>> {
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = seen.clone();
    let open = |cx: &mut gpui::App| {
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds(0., 0., 600., 400.))), ..Default::default() };
        cx.open_window(options, |window, cx| {
            let style = Style::from_colors(gpui::white(), gpui::black(), gpui::blue());
            let layer = cx.new(|cx| {
                let mut layer = TooltipLayer::new(style, window, cx);
                layer.set_timing(Timing { show_delay: ms(150), hide_delay: ms(30), grace: ms(200) });
                layer
            });
            let inner = cx.new(|cx| Inner { layer: layer.clone(), focus: cx.focus_handle(), show_f: true, renders: 0, painted: Default::default() });
            cx.new(|_| Outer { layer, inner, show: true })
        })
        .unwrap()
    };
    crate::headless(open, async move |window, cx| {
        outer_draw(window, cx);
        let note = move |cx: &mut AsyncApp| {
            let shown = window.read_with(cx, |outer, cx| outer.layer.read(cx).shown().map(|s| s.to_string())).unwrap();
            log.borrow_mut().push(shown);
        };
        test(window, cx, &note).await;
    });
    seen.take()
}

fn outer_draw(window: WindowHandle<Outer>, cx: &mut AsyncApp) {
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx)).unwrap();
}

/// The cached view goes, as a host closing a panel.
fn remove_inner(window: WindowHandle<Outer>, cx: &mut AsyncApp) {
    window
        .update(cx, |outer, _, cx| {
            outer.show = false;
            cx.notify();
        })
        .unwrap();
    outer_draw(window, cx);
    outer_draw(window, cx);
}

/// One move to (`x`, `y`), as loom sends, and nothing else.
fn move_to(window: WindowHandle<Outer>, x: f32, y: f32, cx: &mut AsyncApp) {
    let moved = MouseMoveEvent { position: point(px(x), px(y)), pressed_button: None, modifiers: Modifiers::none() };
    cx.update_window(window.into(), |_, window, cx| {
        window.dispatch_event(PlatformInput::MouseMove(moved), cx);
    })
    .unwrap();
}

fn inner<R>(window: WindowHandle<Outer>, cx: &mut AsyncApp, read: impl FnOnce(&Inner) -> R) -> R {
    window.read_with(cx, |outer, cx| read(outer.inner.read(cx))).unwrap()
}

/// `f` shown or hidden, the cached view redrawn with it or without it.
fn show_f(window: WindowHandle<Outer>, show: bool, cx: &mut AsyncApp) {
    window
        .update(cx, |outer, _, cx| {
            outer.inner.update(cx, |inner, cx| {
                inner.show_f = show;
                cx.notify();
            })
        })
        .unwrap();
    outer_draw(window, cx);
}

/// One move onto an element in a cached view and nothing else, then only frames: shown, kept
/// over frames that take the view from its cache, gone with the view. `d` has no hover style,
/// so the view stays cached throughout. `f` has one, as loom's buttons: the move redraws the
/// view (a new hitbox for `f`) before the layer's own notify draws frames from the cache.
#[test]
fn hovering_an_element_in_a_cached_view_shows_its_tooltip_until_the_view_goes() {
    for (y, text, redrawn) in [(115., "Delta", false), (215., "Phi", true)] {
        let seen = with_cached(async move |window, cx, note| {
            let before = inner(window, cx, |inner| inner.renders);
            move_to(window, 140., y, cx);
            outer_draw(window, cx);
            assert_eq!(inner(window, cx, |inner| inner.renders) > before, redrawn, "{text}: the move redrew the view");
            cx.background_executor().timer(ms(250)).await;
            outer_draw(window, cx);
            note(cx);
            let after = inner(window, cx, |inner| inner.renders);
            outer_draw(window, cx);
            outer_draw(window, cx);
            note(cx);
            assert_eq!(inner(window, cx, |inner| inner.renders), after, "{text}: drawn from the cache");
            remove_inner(window, cx);
            note(cx);
        });
        assert_eq!(seen, [Some(text.into()), Some(text.into()), None], "{text}");
    }
}

/// The view stays but is redrawn without the element: its tooltip goes, shown or waiting, and a
/// waiting one is never painted where the element was.
#[test]
fn an_element_gone_from_a_cached_view_takes_its_tooltip() {
    let seen = with_cached(async |window, cx, note| {
        // Gone while shown.
        move_to(window, 140., 215., cx);
        outer_draw(window, cx);
        cx.background_executor().timer(ms(250)).await;
        outer_draw(window, cx);
        note(cx);
        show_f(window, false, cx);
        outer_draw(window, cx);
        note(cx);
        // Back, then gone while waiting (past the grace period): the delay runs out with it gone.
        show_f(window, true, cx);
        move_to(window, 500., 380., cx);
        outer_draw(window, cx);
        cx.background_executor().timer(ms(300)).await;
        move_to(window, 140., 215., cx);
        outer_draw(window, cx);
        let painted = inner(window, cx, |inner| inner.painted.get());
        show_f(window, false, cx);
        cx.background_executor().timer(ms(250)).await;
        outer_draw(window, cx);
        note(cx);
        assert_eq!(inner(window, cx, |inner| inner.painted.get()), painted, "painted after it went");
    });
    assert_eq!(seen, [Some("Phi".into()), None, None]);
}

#[test]
fn keyboard_focus_in_a_cached_view_shows_its_tooltip_until_focus_or_the_view_goes() {
    let seen = with_cached(async |window, cx, note| {
        let focus = |cx: &mut AsyncApp, on: bool| {
            window
                .update(cx, |outer, window, cx| match on {
                    true => window.focus(&outer.inner.read(cx).focus.clone(), cx),
                    false => window.blur(cx),
                })
                .unwrap();
            outer_draw(window, cx);
        };
        let wait = async |cx: &mut AsyncApp, millis: u64| {
            cx.background_executor().timer(ms(millis)).await;
            outer_draw(window, cx);
            outer_draw(window, cx);
        };
        // After a key, as Tab would.
        cx.update_window(window.into(), |_, window, cx| {
            window.dispatch_keystroke(Keystroke::parse("shift-a").unwrap(), cx);
        })
        .unwrap();
        focus(cx, true);
        wait(cx, 250).await;
        note(cx);
        focus(cx, false);
        wait(cx, 80).await;
        note(cx);
        // Focused again, then the view goes with the focus still on its element.
        focus(cx, true);
        wait(cx, 250).await;
        note(cx);
        remove_inner(window, cx);
        note(cx);
    });
    assert_eq!(seen, [Some("Epsilon".into()), None, Some("Epsilon".into()), None]);
}


#[test]
fn a_long_tooltip_wraps_inside_its_widest_box() {
    with_probe(async move |window, cx| {
        point_at(window, 440., 215., cx);
        wait(window, 250, cx).await;
        assert_eq!(shown(window, cx).as_deref(), Some(LONG));
        cx.update_window(window.into(), |_, window, _| {
            let scene = window.rendered_scene();
            // The tooltip's box: the one bordered quad.
            let tip = scene.quads.iter().find(|q| q.border_widths.top.0 > 0.).expect("the tooltip's box").bounds;
            let scale = window.scale_factor();
            assert!(tip.size.width.0 <= 360. * scale + 0.5, "box {tip:?} wider than 360 px");
            assert!(tip.size.height.0 > 40. * scale, "box {tip:?} holds one line only: the text did not wrap");
            let glyphs: Vec<_> = scene.monochrome_sprites.iter().map(|s| s.bounds).chain(scene.subpixel_sprites.iter().map(|s| s.bounds)).collect();
            assert!(!glyphs.is_empty());
            for g in glyphs {
                assert!(g.origin.x >= tip.origin.x && g.origin.x + g.size.width <= tip.origin.x + tip.size.width, "glyph {g:?} outside {tip:?}");
            }
        })
        .unwrap();
    });
}

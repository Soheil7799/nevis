// Adapted from gpui-kit (Longbridge, <https://github.com/longbridge/gpui-component>), commit
// 1c59d66, crates/base/src/auto_scroll.rs. Licensed under the Apache License, Version 2.0.

//! How fast a drag selection scrolls a view when the pointer is near or past its top or
//! bottom edge, and a timer that keeps scrolling while the pointer is held there.
//!
//! The editor uses [`delta`] and [`TICK`] with its own timer. A host with its own scrolling
//! view (a chat's virtual list under [`select`](crate::select)) drives an [`Autoscroll`] from
//! its window-level drag listener:
//!
//! ```no_run
//! use std::cell::RefCell;
//! use std::rc::Rc;
//!
//! use gpui::{ListState, MouseButton, MouseMoveEvent, Window};
//! use libnevis::autoscroll::Autoscroll;
//!
//! fn drag_listener(list: ListState, scroll: Rc<RefCell<Autoscroll>>, window: &mut Window) {
//!     window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
//!         if !phase.bubble() {
//!             return;
//!         }
//!         if e.pressed_button != Some(MouseButton::Left) {
//!             return scroll.borrow_mut().stop();
//!         }
//!         let list = list.clone();
//!         let view = list.viewport_bounds();
//!         scroll.borrow_mut().update(e.position, view, window, cx, move |delta, _at, window, _| {
//!             // The host also moves the selection's head to `_at` here.
//!             list.scroll_by(delta);
//!             window.refresh();
//!             // Nothing left to scroll: no more ticks.
//!             list.is_scrolled_to_end() != Some(true) || delta < gpui::px(0.)
//!         });
//!     });
//! }
//! ```

use std::cell::Cell;
use std::rc::Rc;

use gpui::{App, Bounds, Pixels, Point, Task, Window, px};

/// How often a drag held past the edge scrolls again.
pub const TICK: std::time::Duration = std::time::Duration::from_millis(16);

/// The scroll per tick for a drag at `y`: positive toward the bottom, `None` away from the
/// edges. It starts 16 px inside `bounds` (a full-screen window leaves the pointer no room
/// outside) and ramps from 12 to 64 px over the 96 px around each edge.
pub fn delta(y: Pixels, bounds: Bounds<Pixels>) -> Option<Pixels> {
    const MIN_SPEED: f32 = 12.0;
    const MAX_SPEED: f32 = 64.0;
    const INNER_ZONE: f32 = 16.0;
    const OUTER_RAMP: f32 = 80.0;

    let bottom_trigger = bounds.bottom() - px(INNER_ZONE);
    let top_trigger = bounds.top() + px(INNER_ZONE);
    let speed = |past: Pixels| {
        let t = (past / px(INNER_ZONE + OUTER_RAMP)).min(1.0);
        px(MIN_SPEED + t * (MAX_SPEED - MIN_SPEED))
    };
    if y > bottom_trigger {
        Some(speed(y - bottom_trigger))
    } else if y < top_trigger {
        Some(-speed(top_trigger - y))
    } else {
        None
    }
}

/// Where a drag is held: the pointer, and the bounds of the view it scrolls.
type Held = (Point<Pixels>, Bounds<Pixels>);

/// A drag's autoscroll for a host's own view: while the pointer is held near or past the
/// view's top or bottom edge, a tick every [`TICK`] with the [`delta`] for where it is now.
/// Dropping it stops the ticks.
#[derive(Default)]
pub struct Autoscroll {
    /// The pointer and the view's bounds as the last move saw them; `None` once stopped.
    at: Rc<Cell<Option<Held>>>,
    task: Option<Task<()>>,
}

impl std::fmt::Debug for Autoscroll {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Autoscroll").field("at", &self.at.get()).field("running", &self.is_running()).finish()
    }
}

impl Autoscroll {
    /// A drag moved to `at` over a view at `bounds`. Near or past an edge it starts (or goes
    /// on) calling `tick(delta, at, window, cx)` every [`TICK`], with the pointer's latest
    /// point, until the pointer moves away from the edges, `tick` returns false (nothing left
    /// to scroll, the view gone), the window closes, or [`stop`](Self::stop). While ticks
    /// run, a later `update` only moves the point and its `tick` is dropped.
    pub fn update(
        &mut self,
        at: Point<Pixels>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
        mut tick: impl FnMut(Pixels, Point<Pixels>, &mut Window, &mut App) -> bool + 'static,
    ) {
        if delta(at.y, bounds).is_none() {
            return self.stop();
        }
        let running = self.is_running();
        self.at.set(Some((at, bounds)));
        if running {
            return;
        }
        let held = self.at.clone();
        self.task = Some(window.spawn(cx, async move |cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let Some((at, bounds)) = held.get() else { break };
                let Some(delta) = delta(at.y, bounds) else { break };
                // An error: the window is gone, so nothing is left to scroll.
                if !cx.update(|window, cx| tick(delta, at, window, cx)).unwrap_or(false) {
                    break;
                }
            }
            held.set(None);
        }));
    }

    /// The drag ended (or the host is done with it): no more ticks.
    pub fn stop(&mut self) {
        self.at.set(None);
        self.task = None;
    }

    /// Ticks are under way: the last [`update`](Self::update) was near or past an edge, and
    /// no tick has said stop since.
    pub fn is_running(&self) -> bool {
        self.task.is_some() && self.at.get().is_some()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::time::Duration;

    use gpui::{AppContext, AsyncApp, WindowBounds, WindowOptions, div, point, size};

    use super::*;

    #[test]
    fn still_in_the_middle_and_ramping_at_both_edges() {
        let bounds = Bounds::new(point(px(0.), px(100.)), size(px(200.), px(100.)));
        assert_eq!(delta(px(150.), bounds), None);
        // Just inside the inner zone: the slowest speed, each way.
        assert_eq!(delta(px(184.1), bounds).map(|d| d.round()), Some(px(12.)));
        assert_eq!(delta(px(115.9), bounds).map(|d| d.round()), Some(px(-12.)));
        // As far past one edge as the other: as fast, the other way.
        let (top, bottom) = (delta(px(80.), bounds).unwrap(), delta(px(220.), bounds).unwrap());
        assert_eq!(top, -bottom);
        assert!(bottom > px(12.) && bottom < px(64.));
        // Far past: capped.
        assert_eq!(delta(px(1000.), bounds), Some(px(64.)));
        assert_eq!(delta(px(-1000.), bounds), Some(px(-64.)));
    }

    struct Empty;

    impl gpui::Render for Empty {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
            div()
        }
    }

    async fn wait(cx: &mut AsyncApp, ticks: u32) {
        cx.background_executor().timer(TICK * ticks + Duration::from_millis(5)).await;
    }

    /// Waits until `done` holds, up to 2 s (ticks come late on a loaded machine); whether it did.
    async fn until(cx: &mut AsyncApp, done: impl Fn() -> bool) -> bool {
        for _ in 0..400 {
            if done() {
                return true;
            }
            cx.background_executor().timer(Duration::from_millis(5)).await;
        }
        done()
    }

    #[test]
    fn ticks_while_held_at_an_edge_and_stops_when_moved_away_or_told() {
        // The view the ticks scroll: 100 px tall from y = 100.
        let view = Bounds::new(point(px(0.), px(100.)), size(px(200.), px(100.)));
        let open = move |cx: &mut gpui::App| {
            let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(view)), ..Default::default() };
            cx.open_window(options, |_, cx| cx.new(|_| Empty)).unwrap()
        };
        crate::headless(open, async move |window, cx| {
            let seen: Rc<RefCell<Vec<(Pixels, Pixels)>>> = Rc::default();
            let scroll = Rc::new(RefCell::new(Autoscroll::default()));
            // A move to `y`; its ticks say stop once `stop_after` are logged.
            let update = |y: f32, stop_after: usize, cx: &mut AsyncApp| {
                let (log, scroll) = (seen.clone(), scroll.clone());
                window
                    .update(cx, |_, window, cx| {
                        scroll.borrow_mut().update(point(px(10.), px(y)), view, window, cx, move |delta, at, _, _| {
                            log.borrow_mut().push((delta.round(), at.y));
                            log.borrow().len() < stop_after
                        });
                    })
                    .unwrap();
            };
            // Past the bottom edge: ticks downward, at the pointer's latest point.
            update(230., usize::MAX, cx);
            assert!(scroll.borrow().is_running());
            assert!(until(cx, || !seen.borrow().is_empty()).await, "no tick at the edge");
            update(300., usize::MAX, cx);
            assert!(until(cx, || seen.borrow().last().is_some_and(|(_, y)| *y == px(300.))).await, "no tick at the new point");
            // Back in the middle: stopped.
            update(150., usize::MAX, cx);
            assert!(!scroll.borrow().is_running());
            let ticks = seen.borrow().len();
            assert!(ticks >= 2, "{:?}", seen.borrow());
            assert!(seen.borrow().iter().all(|(d, _)| *d > px(0.)));
            assert_eq!(seen.borrow().last().copied(), Some((px(64.), px(300.))));
            wait(cx, 3).await;
            assert_eq!(seen.borrow().len(), ticks, "no tick after moving away");
            // Above the top: upward, until a tick says nothing is left to scroll.
            seen.borrow_mut().clear();
            update(90., 2, cx);
            assert!(until(cx, || !scroll.borrow().is_running()).await, "still ticking after told to stop");
            wait(cx, 3).await;
            assert_eq!(seen.borrow().len(), 2);
            assert!(seen.borrow().iter().all(|(d, _)| *d < px(0.)));
            // Started again, then stopped by the host.
            update(90., usize::MAX, cx);
            scroll.borrow_mut().stop();
            wait(cx, 3).await;
            assert_eq!(seen.borrow().len(), 2);
        });
    }
}

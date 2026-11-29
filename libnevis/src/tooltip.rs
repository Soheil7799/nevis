//! Tooltips drawn in an overlay: a line of text (and the shortcut that does the same) shown
//! while the pointer rests on an element, or while the keyboard has focused it.
//!
//! One [`TooltipLayer`] per window, rendered as a child of the window's root view, draws them
//! all; elements ask it for theirs with [`WithTooltip::with_tooltip`] (the host hands the layer
//! to whatever draws them: libnevis keeps no globals):
//!
//! ```no_run
//! use gpui::{div, prelude::*, Context, Entity, Window};
//! use libnevis::tooltip::{Tooltip, TooltipLayer, WithTooltip};
//!
//! struct Root {
//!     tooltips: Entity<TooltipLayer>,
//! }
//!
//! impl Root {
//!     fn new(window: &mut Window, cx: &mut Context<Self>) -> Root {
//!         let tooltips = cx.new(|cx| TooltipLayer::new(libnevis::Style::default(), window, cx));
//!         Root { tooltips }
//!     }
//! }
//!
//! impl Render for Root {
//!     fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
//!         div()
//!             .size_full()
//!             .child(div().id("close").child("×").with_tooltip(&self.tooltips, Tooltip::new("Close tab").keys("Ctrl+W")))
//!             .child(self.tooltips.clone())
//!     }
//! }
//! ```
//!
//! How it behaves ([`Timing`] sets the times):
//! - It shows after the pointer rests on the element for the show delay, and stays for the
//!   hide delay after the pointer leaves.
//! - Grace period: while one shows, or within the grace period after it went, the next
//!   element's tooltip shows at once.
//! - Focus: an element given its focus handle ([`Tooltip::focus`]) shows its tooltip when the
//!   keyboard focuses it (Tab), not when a click does, and hides it when focus leaves.
//! - Escape, or a press on the element, puts it away until the pointer leaves the element.
//!   Escape still goes on to whatever else handles it.
//! - It never takes focus or the pointer: the element under it stays hovered and clickable.
//!   A [`hoverable`](Tooltip::hoverable) tooltip takes the pointer instead: it stays while
//!   the pointer is on it (it may cross the gap from the element within the hide delay), and
//!   what it holds can be clicked.
//! - Text by default; [`Tooltip::content`] draws anything else in its box instead.
//! - In a view drawn from its cache (`AnyView::cached`, `Entity::cached`) it works the same:
//!   the element's hitbox and listeners are kept with the view's cached frame, so the layer
//!   keeps the element as long as the pointer is on it there (or the keyboard's focus, or the
//!   pointer is on a hoverable tooltip). Nothing for the cached view to call.
//! - It sits below the element, above when there is no room below, inside the window. It
//!   starts at the element's start edge in the text's direction: the left edge for
//!   left-to-right text, the right edge for Persian, whose text is also right-aligned and
//!   puts the shortcut on its left.
//! - Colours, font and size come from the layer's [`Style`] (`set_style`).
//! - Assistive technology reads the text as the element's description, and the shortcut as
//!   its keyboard shortcut. The element's name stays its `aria_label`; for an element named
//!   by its tooltip, `with_tooltip_label` makes the text its name only, said once.
//!
//! Modelled on gpui-base's `TooltipOverlay` (Longbridge gpui-kit, Apache-2.0, commit 1c59d66,
//! `crates/base/src/tooltip.rs` and `crates/component/src/tooltip.rs`): one overlay per
//! window that owns the show delay and the grace switch, a trigger that records its bounds
//! while drawn, only the current trigger may hide it, a press dismisses it, and a trigger no
//! longer drawn takes its tooltip with it. Unlike GPUI's own `.tooltip()`, it is placed by the
//! element rather than the pointer, and adds focus tooltips, Escape and right-to-left
//! placement. Replaces loom's `ui/src/tooltip.rs` (text in a themed box, `Role::Tooltip`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Context, DispatchPhase, Entity, FocusHandle, GlobalElementId, Hitbox,
    HitboxBehavior, HitboxId, IntoElement, MouseDownEvent, MouseExitEvent, MouseMoveEvent, ParentElement, Pixels,
    Point, Render, Role, SharedString, Size, StatefulInteractiveElement, Styled, Subscription, Task, Window, canvas,
    deferred, div, point, prelude::*, px, size,
};

use crate::theme::{Style, hsla, muted};
use crate::{bidi, fonts};

/// Above popups and menus (gpui-kit's tooltip priority).
const PRIORITY: usize = 200;
/// Between the element and its tooltip.
const GAP: Pixels = px(4.);
/// The least room kept between a tooltip and the window's edges.
const MARGIN: Pixels = px(4.);
/// Longer text wraps.
const MAX_WIDTH: Pixels = px(360.);

/// How long tooltips wait. The same for every element in the layer's window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    /// How long the pointer rests on an element (or the keyboard's focus stays) before its
    /// tooltip shows. 500 ms by default, as GPUI's and gpui-kit's.
    pub show_delay: Duration,
    /// How long a tooltip stays after the pointer leaves its element. 100 ms by default.
    pub hide_delay: Duration,
    /// For how long after a tooltip went the next element's tooltip shows at once. 500 ms by
    /// default, as GTK's tooltip browse mode.
    pub grace: Duration,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing {
            show_delay: Duration::from_millis(500),
            hide_delay: Duration::from_millis(100),
            grace: Duration::from_millis(500),
        }
    }
}

/// Draws a tooltip's content, each frame it shows.
type Content = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// What an element's tooltip says: its text, and optionally the shortcut that does the same
/// (drawn dimmed after it).
#[derive(Clone)]
pub struct Tooltip {
    text: SharedString,
    keys: Option<SharedString>,
    focus: Option<FocusHandle>,
    hoverable: bool,
    content: Option<Content>,
}

impl std::fmt::Debug for Tooltip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tooltip")
            .field("text", &self.text)
            .field("keys", &self.keys)
            .field("focus", &self.focus)
            .field("hoverable", &self.hoverable)
            .field("content", &self.content.is_some())
            .finish()
    }
}

impl Tooltip {
    /// A tooltip reading `text`.
    pub fn new(text: impl Into<SharedString>) -> Tooltip {
        Tooltip { text: text.into(), keys: None, focus: None, hoverable: false, content: None }
    }

    /// The pointer may move onto the tooltip without it going (crossing the gap within the
    /// hide delay), and it takes the pointer: what [`content`](Self::content) draws in it can
    /// be hovered and clicked. It goes once the pointer is on neither it nor the element.
    #[must_use]
    pub fn hoverable(mut self, hoverable: bool) -> Tooltip {
        self.hoverable = hoverable;
        self
    }

    /// Draws `content` in the tooltip's box instead of the text (the shortcut stays after it).
    /// The text is still what assistive technology reads. Called each frame the tooltip shows;
    /// give it [`hoverable`](Self::hoverable) if what it draws is to be clicked.
    #[must_use]
    pub fn content(mut self, content: impl Fn(&mut Window, &mut App) -> AnyElement + 'static) -> Tooltip {
        self.content = Some(Rc::new(content));
        self
    }

    /// The shortcut that does what the element does, as people type it ("Ctrl+W").
    #[must_use]
    pub fn keys(mut self, keys: impl Into<SharedString>) -> Tooltip {
        self.keys = Some(keys.into());
        self
    }

    /// The element's focus handle (the one it tracks): the tooltip also shows while the
    /// keyboard has focused it.
    #[must_use]
    pub fn focus(mut self, handle: &FocusHandle) -> Tooltip {
        self.focus = Some(handle.clone());
        self
    }
}

/// Gives an element a [`Tooltip`], drawn by its window's [`TooltipLayer`].
pub trait WithTooltip: StatefulInteractiveElement + ParentElement + Sized {
    /// Has `layer` show `tooltip` while the pointer rests on this element or the keyboard
    /// focuses it, and gives assistive technology its text as this element's description.
    ///
    /// The element needs an id unique among its siblings (it is `Stateful`), and no other
    /// tooltip; its hover listener and children stay its own.
    #[must_use]
    fn with_tooltip(self, layer: &Entity<TooltipLayer>, tooltip: Tooltip) -> Self {
        attach(self.aria_description(tooltip.text.clone()), layer, tooltip)
    }

    /// [`with_tooltip`](Self::with_tooltip) for an element named by its tooltip (an icon
    /// button): the text becomes its `aria_label` and not its description too, so a screen
    /// reader says it once.
    #[must_use]
    fn with_tooltip_label(self, layer: &Entity<TooltipLayer>, tooltip: Tooltip) -> Self {
        attach(self.aria_label(tooltip.text.clone()), layer, tooltip)
    }
}

/// The tooltip and its shortcut on `this`, which has its text for assistive technology already.
fn attach<E: WithTooltip>(this: E, layer: &Entity<TooltipLayer>, tooltip: Tooltip) -> E {
    let this = match &tooltip.keys {
        Some(keys) => this.aria_keyshortcuts(keys.clone()),
        None => this,
    };
    let layer = layer.clone();
    // Over the whole element, out of its layout: it reads the bounds and the pointer.
    this.child(
        canvas(move |bounds, window, cx| arm(layer, tooltip, bounds, window, cx), |_, armed, window, cx| listen(armed, window, cx))
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
    )
}

impl<E: StatefulInteractiveElement + ParentElement> WithTooltip for E {}

/// A window's tooltips: render it as a child of the window's root view (it takes no room).
pub struct TooltipLayer {
    style: Style,
    timing: Timing,
    machine: Machine<GlobalElementId>,
    /// The current element's tooltip.
    tip: Option<Tooltip>,
    /// Set by the current element while it is drawn; the overlay reads it in the same frame
    /// only while a tooltip shows, and `render` clears it each frame.
    seen: Rc<Cell<Option<Hitbox>>>,
    /// The current element's hitbox as last drawn (set at `enter` and each frame it is
    /// drawn): where a view drawn from its cache still has it.
    drawn: Rc<RefCell<Option<Hitbox>>>,
    /// A hoverable tooltip's hitbox this frame, and whether the pointer was on it.
    tip_hitbox: Rc<Cell<Option<HitboxId>>>,
    over_tip: Rc<Cell<bool>>,
    timer: Option<Task<()>>,
    _escape: Subscription,
}

impl std::fmt::Debug for TooltipLayer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TooltipLayer")
            .field("timing", &self.timing)
            .field("shown", &self.shown())
            .finish_non_exhaustive()
    }
}

impl TooltipLayer {
    /// The tooltips of `window`, drawn in `style`.
    pub fn new(style: Style, window: &mut Window, cx: &mut Context<Self>) -> TooltipLayer {
        let id = window.window_handle().window_id();
        let this = cx.weak_entity();
        // Before the key reaches anything else, which may stop it; it is not stopped here.
        let escape = cx.intercept_keystrokes(move |event, window, cx| {
            if event.keystroke.key == "escape" && window.window_handle().window_id() == id {
                // Gone with its window: nothing to put away.
                this.update(cx, |layer, cx| layer.dismiss(cx)).ok();
            }
        });
        TooltipLayer {
            style,
            timing: Timing::default(),
            machine: Machine::default(),
            tip: None,
            seen: Rc::default(),
            drawn: Rc::default(),
            tip_hitbox: Rc::default(),
            over_tip: Rc::default(),
            timer: None,
            _escape: escape,
        }
    }

    /// Draws the tooltips in `style` from now on.
    pub fn set_style(&mut self, style: Style, cx: &mut Context<Self>) {
        self.style = style;
        cx.notify();
    }

    /// Waits as `timing` says from now on.
    pub fn set_timing(&mut self, timing: Timing) {
        self.timing = timing;
    }

    /// The text of the tooltip shown now, if any.
    pub fn shown(&self) -> Option<&SharedString> {
        self.machine.shown().and(self.tip.as_ref()).map(|tip| &tip.text)
    }

    /// Puts the tooltip away (as Escape does) until the pointer leaves its element.
    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        if self.machine.dismiss() {
            self.timer = None;
            cx.notify();
        }
    }

    /// A press on `key`: puts its tooltip away, not another element's.
    fn press(&mut self, key: &GlobalElementId, cx: &mut Context<Self>) {
        if self.machine.press(key) {
            self.timer = None;
            cx.notify();
        }
    }

    /// The pointer rests on the element `key` (at `hitbox`), or the keyboard focused it.
    fn enter(&mut self, key: GlobalElementId, tooltip: &Tooltip, hitbox: &Hitbox, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let timer = self.machine.enter(key.clone(), now, &self.timing);
        if self.machine.current() == Some(&key) {
            self.tip = Some(tooltip.clone());
            *self.drawn.borrow_mut() = Some(hitbox.clone());
        }
        self.apply(timer, cx);
    }

    /// The pointer left the element `key`, or focus did; not while it is on the element's
    /// hoverable tooltip.
    fn leave(&mut self, key: &GlobalElementId, window: &Window, cx: &mut Context<Self>) {
        if self.machine.current() == Some(key) && self.tip_hitbox.get().is_some_and(|tip| tip.is_hovered(window)) {
            return;
        }
        let timer = self.machine.leave(key, cx.background_executor().now(), &self.timing);
        self.apply(timer, cx);
    }

    /// The pointer came onto a hoverable tooltip (it stays) or left it (it goes as it would
    /// leaving the element, unless the pointer is back on the element).
    fn hover_tip(&mut self, over: bool, window: &Window, cx: &mut Context<Self>) {
        let Some(key) = self.machine.current().cloned() else { return };
        let now = cx.background_executor().now();
        let timer = if over {
            self.machine.enter(key, now, &self.timing)
        } else if self.drawn.borrow().as_ref().is_some_and(|hitbox| hitbox.is_hovered(window)) {
            Timer::Keep
        } else {
            self.machine.leave(&key, now, &self.timing)
        };
        self.apply(timer, cx);
    }

    /// Whether the current element, not drawn this frame, is still in the window: drawn from
    /// a view's cache, its hitbox is in the frame just drawn under the pointer (or it has the
    /// keyboard's focus, or the pointer is on its hoverable tooltip). A leaving tooltip is
    /// left to its hide delay.
    fn still_there(&self, window: &Window) -> bool {
        let tip = self.tip.as_ref();
        matches!(self.machine.current, Some((_, Phase::Leaving)))
            || self.drawn.borrow().as_ref().is_some_and(|hitbox| hitbox.id.should_handle_scroll(window))
            || self.tip_hitbox.get().is_some_and(|id| id.should_handle_scroll(window))
            || tip.and_then(|tip| tip.focus.as_ref()).is_some_and(|focus| focus.is_focused(window) && focus.is_rendered(window))
    }

    /// The current element was not drawn: its tooltip goes with it.
    fn forget(&mut self, cx: &mut Context<Self>) {
        self.machine.forget(cx.background_executor().now());
        self.drawn.take();
        self.timer = None;
        cx.notify();
    }

    fn apply(&mut self, timer: Timer, cx: &mut Context<Self>) {
        match timer {
            Timer::Keep => return,
            Timer::Stop => self.timer = None,
            // Replacing the task cancels the one before.
            Timer::After(delay) => {
                self.timer = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(delay).await;
                    // Gone with its window: nothing to show.
                    this.update(cx, |layer, cx| {
                        layer.machine.elapse(cx.background_executor().now());
                        layer.timer = None;
                        cx.notify();
                    })
                    .ok();
                }));
            }
        }
        cx.notify();
    }
}

impl Render for TooltipLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Each frame starts unseen: the bounds of a frame the current element was last drawn in
        // would place a tooltip that shows later at an element gone since.
        self.seen.take();
        self.tip_hitbox.take();
        let layer = div().absolute().top_0().left_0();
        let (Some(_), Some(tooltip)) = (self.machine.shown(), self.tip.clone()) else {
            self.over_tip.set(false);
            return layer;
        };
        let Tooltip { text, keys, hoverable, content, .. } = tooltip;
        let c = &self.style.colors;
        let rtl = bidi::first_strong_rtl(&text);
        let body = match content {
            Some(content) => content(window, cx),
            None => fonts::text(text.clone(), hsla(c.text), None, &self.style.body).into_any_element(),
        };
        let tip = div()
            .id("nevis-tooltip")
            .role(Role::Tooltip)
            .aria_label(text.clone())
            .max_w(MAX_WIDTH)
            .flex()
            .gap(px(10.))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(hsla(c.border))
            .bg(hsla(c.surface))
            .text_color(hsla(c.text))
            .text_size(px(12.))
            .when(rtl, |d| d.flex_row_reverse().text_right())
            // Shrinks to the box (a flex item's least width is its content's otherwise), so a long
            // text wraps at MAX_WIDTH instead of running past it; a content tooltip too.
            .child(div().flex_1().min_w_0().child(body))
            .children(keys.map(|keys| div().flex_none().text_color(muted(c)).child(fonts::text(keys, muted(c), None, &self.style.body))));
        let (seen, drawn, this) = (self.seen.clone(), self.drawn.clone(), cx.weak_entity());
        let (tip_hitbox, over_tip, this_for_paint) = (self.tip_hitbox.clone(), self.over_tip.clone(), this.clone());
        let overlay = canvas(
            move |_, window, cx| {
                // The overlay draws after every element, so the current one has been drawn by now.
                let (trigger, cached) = match (seen.take(), drawn.take()) {
                    (Some(hitbox), _) => (hitbox, false),
                    // Not drawn this frame, but maybe drawn from a view's cache: placed where it
                    // was, and painted only if it is still there (checked once the frame's
                    // hitboxes are all in).
                    (None, Some(hitbox)) => (hitbox, true),
                    (None, None) => {
                        window.defer(cx, move |_, cx| {
                            this.update(cx, |layer, cx| layer.forget(cx)).ok();
                        });
                        return None;
                    }
                };
                *drawn.borrow_mut() = Some(trigger.clone());
                let mut tip = tip.into_any_element();
                let measured = tip.layout_as_root(size(AvailableSpace::MaxContent, AvailableSpace::MaxContent), window, cx);
                let origin = place(trigger.bounds, measured, window.viewport_size(), rtl);
                // A hoverable tooltip takes the pointer: nothing under it is hovered.
                let hitbox = hoverable.then(|| window.insert_hitbox(Bounds::new(origin, measured), HitboxBehavior::BlockMouse));
                tip_hitbox.set(hitbox.as_ref().map(|hitbox| hitbox.id));
                tip.prepaint_at(origin, window, cx);
                Some((tip, hitbox, cached))
            },
            move |_, tip, window, cx| {
                let Some((mut tip, hitbox, cached)) = tip else { return };
                // By paint the window hit-tests the frame just laid out, so an element gone from
                // it never flashes its tooltip for one frame.
                // shortcut: the focus check still reads the frame before (GPUI keeps the next
                // frame's focus private), so a focused element whose cached view goes may show
                // for one frame; upgrade if GPUI exposes the next frame's dispatch tree.
                if cached && !this_for_paint.upgrade().is_some_and(|layer| layer.read(cx).still_there(window)) {
                    let layer = this_for_paint.clone();
                    window.defer(cx, move |_, cx| {
                        layer.update(cx, |layer, cx| layer.forget(cx)).ok();
                    });
                    return;
                }
                tip.paint(window, cx);
                let Some(hitbox) = hitbox else { return };
                let layer = this_for_paint.clone();
                let hover = move |over: bool, window: &mut Window, cx: &mut App| {
                    if over_tip.replace(over) != over {
                        layer.update(cx, |layer, cx| layer.hover_tip(over, window, cx)).ok();
                    }
                };
                let moved = hover.clone();
                window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble {
                        moved(hitbox.is_hovered(window), window, cx);
                    }
                });
                window.on_mouse_event(move |_: &MouseExitEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble {
                        hover(false, window, cx);
                    }
                });
            },
        );
        layer.child(deferred(overlay).with_priority(PRIORITY))
    }
}

/// Per element, across frames.
#[derive(Default)]
struct TriggerState {
    hovered: Rc<Cell<bool>>,
    focused: bool,
}

/// An element with a tooltip as drawn this frame, for its listeners.
struct Armed {
    layer: Entity<TooltipLayer>,
    key: GlobalElementId,
    tooltip: Rc<Tooltip>,
    hitbox: Hitbox,
    hovered: Rc<Cell<bool>>,
}

/// While the element is prepainted: tells the layer it is still drawn and where, and whether
/// the keyboard focused it or focus left.
fn arm(layer: Entity<TooltipLayer>, tooltip: Tooltip, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> Armed {
    // In a view drawn from its cache none of this runs; its hitbox and listeners are kept with
    // the cached frame, which is what `TooltipLayer::still_there` looks for.
    window.with_global_id("nevis-tooltip".into(), |key, window| {
        let key = key.clone();
        let (hovered, focus) = window.with_element_state(&key, |state: Option<TriggerState>, window| {
            let mut state = state.unwrap_or_default();
            let focused = tooltip.focus.as_ref().is_some_and(|handle| handle.is_focused(window));
            let changed = (focused != state.focused).then_some(focused);
            state.focused = focused;
            ((state.hovered.clone(), changed), state)
        });
        let tooltip = Rc::new(tooltip);
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let current = layer.read(cx);
        if current.machine.current() == Some(&key) {
            current.seen.set(Some(hitbox.clone()));
            // Also where a cached frame keeps it: `seen` is dropped unread while the tooltip
            // waits (no overlay is drawn), and the hitbox `enter` recorded is gone once the
            // view is redrawn (a hover style redraws it after the move that entered).
            *current.drawn.borrow_mut() = Some(hitbox.clone());
        }
        // A click focuses too; only the keyboard's focus is a request for the tooltip.
        let request = match focus {
            Some(true) if window.last_input_was_keyboard() => Some(true),
            Some(false) => Some(false),
            _ => None,
        };
        if let Some(focused) = request {
            let (layer, key, tooltip, hitbox) = (layer.clone(), key.clone(), tooltip.clone(), hitbox.clone());
            window.defer(cx, move |window, cx| {
                layer.update(cx, |layer, cx| match focused {
                    true => layer.enter(key, &tooltip, &hitbox, cx),
                    false => layer.leave(&key, window, cx),
                });
            });
        }
        Armed { layer, key, tooltip, hitbox, hovered }
    })
}

/// While the element is painted: the pointer coming and going, and a press on it.
fn listen(armed: Armed, window: &mut Window, _: &mut App) {
    let armed = Rc::new(armed);
    let hover = {
        let armed = armed.clone();
        move |hovered: bool, window: &mut Window, cx: &mut App| {
            if armed.hovered.replace(hovered) == hovered {
                return;
            }
            armed.layer.update(cx, |layer, cx| match hovered {
                true => layer.enter(armed.key.clone(), &armed.tooltip, &armed.hitbox, cx),
                false => layer.leave(&armed.key, window, cx),
            });
        }
    };
    window.on_mouse_event({
        let (armed, hover) = (armed.clone(), hover.clone());
        move |_: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                hover(armed.hitbox.is_hovered(window) && !cx.has_active_drag(), window, cx);
            }
        }
    });
    // The pointer can leave the window without a last move.
    window.on_mouse_event(move |_: &MouseExitEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble {
            hover(false, window, cx);
        }
    });
    window.on_mouse_event(move |_: &MouseDownEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture && armed.hitbox.is_hovered(window) {
            armed.layer.update(cx, |layer, cx| layer.press(&armed.key, cx));
        }
    });
}

/// Where a tooltip of `tip` size goes for an element at `trigger`, in a window of `viewport`
/// size: below it, else above it, at its start edge, inside the window.
fn place(trigger: Bounds<Pixels>, tip: Size<Pixels>, viewport: Size<Pixels>, rtl: bool) -> Point<Pixels> {
    let below = trigger.bottom() + GAP;
    let above = trigger.top() - GAP - tip.height;
    let fits_below = below + tip.height <= viewport.height - MARGIN;
    let y = if fits_below || above < MARGIN { below } else { above };
    let x = if rtl { trigger.right() - tip.width } else { trigger.left() };
    // Too big for the window: its start (top, left) stays in.
    let inside = |at: Pixels, length: Pixels, room: Pixels| at.min(room - MARGIN - length).max(MARGIN);
    point(inside(x, tip.width, viewport.width), inside(y, tip.height, viewport.height))
}

/// What the layer's one timer does after an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Timer {
    /// Goes on as it was.
    Keep,
    /// Stops.
    Stop,
    /// Starts over, to call [`Machine::elapse`] after this long.
    After(Duration),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// The show delay is running.
    Waiting,
    Shown,
    /// Shown, the hide delay running.
    Leaving,
}

/// When tooltips show and go: which element's is current, and since when none was shown.
/// `K` names an element.
#[derive(Debug)]
struct Machine<K> {
    current: Option<(K, Phase)>,
    /// When the last tooltip went, for the grace period.
    hidden_at: Option<Instant>,
    /// Put away (Escape, a press) until the pointer leaves it.
    dismissed: Option<K>,
}

impl<K> Default for Machine<K> {
    fn default() -> Self {
        Machine { current: None, hidden_at: None, dismissed: None }
    }
}

impl<K: PartialEq> Machine<K> {
    /// The element whose tooltip shows or waits to.
    fn current(&self) -> Option<&K> {
        self.current.as_ref().map(|(key, _)| key)
    }

    /// The element whose tooltip shows.
    fn shown(&self) -> Option<&K> {
        self.current.as_ref().filter(|(_, phase)| *phase != Phase::Waiting).map(|(key, _)| key)
    }

    /// The pointer rests on `key`, or the keyboard focused it.
    fn enter(&mut self, key: K, now: Instant, timing: &Timing) -> Timer {
        if self.dismissed.as_ref() == Some(&key) {
            return Timer::Keep;
        }
        self.dismissed = None;
        let recent = self.hidden_at.is_some_and(|at| now.saturating_duration_since(at) <= timing.grace);
        let showing = matches!(self.current, Some((_, Phase::Shown | Phase::Leaving)));
        if showing || recent || timing.show_delay.is_zero() {
            self.current = Some((key, Phase::Shown));
            Timer::Stop
        } else {
            self.current = Some((key, Phase::Waiting));
            Timer::After(timing.show_delay)
        }
    }

    /// The pointer left `key`, or focus did. Only the current element's leaving counts: the
    /// next one's entering may come first.
    fn leave(&mut self, key: &K, now: Instant, timing: &Timing) -> Timer {
        if self.dismissed.as_ref() == Some(key) {
            self.dismissed = None;
        }
        match &self.current {
            Some((current, phase)) if current == key => match phase {
                Phase::Waiting => {
                    self.current = None;
                    Timer::Stop
                }
                Phase::Shown if timing.hide_delay.is_zero() => {
                    self.hide(now);
                    Timer::Stop
                }
                Phase::Shown => {
                    self.current = self.current.take().map(|(key, _)| (key, Phase::Leaving));
                    Timer::After(timing.hide_delay)
                }
                Phase::Leaving => Timer::Keep,
            },
            _ => Timer::Keep,
        }
    }

    /// The timer ran out: a waiting tooltip shows, a leaving one goes.
    fn elapse(&mut self, now: Instant) {
        match self.current.as_mut() {
            Some((_, phase @ Phase::Waiting)) => *phase = Phase::Shown,
            Some((_, Phase::Leaving)) => self.hide(now),
            _ => {}
        }
    }

    /// Escape or a press: the tooltip goes, with no grace period, and stays away from its
    /// element until the pointer leaves it. False if there was none.
    fn dismiss(&mut self) -> bool {
        match self.current.take() {
            Some((key, _)) => {
                self.dismissed = Some(key);
                self.hidden_at = None;
                true
            }
            None => false,
        }
    }

    /// A press on `key`: dismisses its tooltip if it is the current one (a press elsewhere,
    /// say under a tooltip still leaving, leaves the current one alone). False if it was not.
    fn press(&mut self, key: &K) -> bool {
        self.current() == Some(key) && self.dismiss()
    }

    /// The current element is gone.
    fn forget(&mut self, now: Instant) {
        if self.shown().is_some() {
            self.hidden_at = Some(now);
        }
        self.current = None;
    }

    fn hide(&mut self, now: Instant) {
        self.current = None;
        self.hidden_at = Some(now);
    }
}

#[cfg(test)]
#[path = "tooltip_tests.rs"]
mod tests;

//! A vertical scrollbar over a scrolling area, for any GPUI scroll handle and for the editor.
//!
//! Shown while the content moves or the pointer is on it, faded out after a moment of rest
//! (always shown when the desktop does not hide scrollbars, GTK's overlay-scrolling setting
//! as GPUI reports it). Its thumb drags the content; a click on the track moves one page
//! toward the click. It sits on the right in every text direction, as gpui-kit's default
//! placement and GTK nevis's (its window is left-to-right; a note mixes directions per
//! paragraph, so the bar does not follow them).
//!
//! Put it as the last child of a `.relative()` element around the area; it lays itself out
//! over that element's right edge, [`WIDTH`] wide:
//!
//! ```no_run
//! use gpui::{div, prelude::*, ScrollHandle};
//! use libnevis::scrollbar;
//!
//! fn area(handle: &ScrollHandle) -> impl IntoElement {
//!     div()
//!         .relative()
//!         .size_full()
//!         .child(div().id("rows").size_full().overflow_y_scroll().track_scroll(handle))
//!         .child(scrollbar::vertical("rows-bar", handle).color(gpui::white()))
//! }
//! ```
//!
//! GPUI's [`ScrollHandle`], [`UniformListScrollHandle`] and [`ListState`] drive it as they
//! are; anything else implements [`ScrollbarHandle`].
//!
//! Modelled on gpui-base's `Scrollbar` (Longbridge gpui-kit, Apache-2.0, commit 1c59d66,
//! `crates/base/src/scrollbar.rs`): the same handle trait and implementations over GPUI's three
//! handles, the same thumb geometry (`ThumbGeometry`), its "Scrolling" show mode, a Normal
//! hitbox only while there is something to scroll, and a press on the bar kept from what is
//! under it. By way of loom's `ui/src/scrollbar.rs`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, CursorStyle, DispatchPhase, Element, ElementId, GlobalElementId, Hitbox,
    HitboxBehavior, Hsla, InspectorElementId, LayoutId, ListState, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollHandle, Size, Style,
    UniformListScrollHandle, Window, accesskit, fill, point, px, size,
};

/// The bar's width; the thumb sits at its right edge, a few pixels in.
pub const WIDTH: Pixels = px(12.);
/// The thumb's width at rest, and while hovered or dragged.
const THUMB: Pixels = px(4.);
const THUMB_ACTIVE: Pixels = px(8.);
/// Space between the thumb and the bar's edges.
const INSET: Pixels = px(2.);
/// The shortest thumb, however long the content.
pub(crate) const MIN_THUMB: Pixels = px(32.);
/// Shown this long after the content last moved, then faded out over `FADE`.
const IDLE: Duration = Duration::from_millis(1000);
const FADE: Duration = Duration::from_millis(300);

/// A scroll handle the bar reads and moves (gpui-base's `ScrollbarHandle`). Offsets are as
/// GPUI's: 0 at the top, negative as the content scrolls down.
pub trait ScrollbarHandle: 'static {
    /// Bounds of the viewport the scrollbar overlays.
    fn viewport_bounds(&self) -> Bounds<Pixels>;
    /// The current offset.
    fn offset(&self) -> Point<Pixels>;
    /// Moves the content to `offset`.
    fn set_offset(&self, offset: Point<Pixels>);
    /// The full size of the content (the viewport's size plus how far it can scroll).
    fn content_size(&self) -> Size<Pixels>;
    /// A drag of the thumb starts.
    fn start_drag(&self) {}
    /// A drag of the thumb ends.
    fn end_drag(&self) {}
}

impl ScrollbarHandle for ScrollHandle {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.bounds()
    }
    fn offset(&self) -> Point<Pixels> {
        ScrollHandle::offset(self)
    }
    fn set_offset(&self, offset: Point<Pixels>) {
        ScrollHandle::set_offset(self, offset);
    }
    fn content_size(&self) -> Size<Pixels> {
        (self.max_offset() + self.bounds().size.into()).into()
    }
}

impl ScrollbarHandle for UniformListScrollHandle {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.0.borrow().base_handle.bounds()
    }
    fn offset(&self) -> Point<Pixels> {
        self.0.borrow().base_handle.offset()
    }
    fn set_offset(&self, offset: Point<Pixels>) {
        self.0.borrow_mut().base_handle.set_offset(offset)
    }
    fn content_size(&self) -> Size<Pixels> {
        let base = &self.0.borrow().base_handle;
        (base.max_offset() + base.bounds().size.into()).into()
    }
}

impl ScrollbarHandle for ListState {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        ListState::viewport_bounds(self)
    }
    fn offset(&self) -> Point<Pixels> {
        self.scroll_px_offset_for_scrollbar()
    }
    fn set_offset(&self, offset: Point<Pixels>) {
        self.set_offset_from_scrollbar(offset);
    }
    fn content_size(&self) -> Size<Pixels> {
        self.viewport_bounds().size + self.max_offset_for_scrollbar().into()
    }
    fn start_drag(&self) {
        self.scrollbar_drag_started();
    }
    fn end_drag(&self) {
        self.scrollbar_drag_ended();
    }
}

/// A vertical scrollbar for the area `handle` scrolls, its thumb in white until [`Scrollbar::color`]
/// sets the host's text colour.
pub fn vertical<H: ScrollbarHandle + Clone>(id: impl Into<ElementId>, handle: &H) -> Scrollbar {
    Scrollbar { id: id.into(), handle: Rc::new(handle.clone()), color: gpui::white() }
}

/// The bar element (made by [`vertical`]). Screen readers see it as a vertical scroll bar
/// whose value is how far the content is scrolled, in pixels.
pub struct Scrollbar {
    id: ElementId,
    handle: Rc<dyn ScrollbarHandle>,
    color: Hsla,
}

impl std::fmt::Debug for Scrollbar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Scrollbar").field("id", &self.id).field("color", &self.color).finish_non_exhaustive()
    }
}

impl Scrollbar {
    /// The thumb's colour, drawn faded (the text colour fits: it shows on the background).
    #[must_use]
    pub fn color(mut self, color: Hsla) -> Self {
        self.color = color;
        self
    }

    /// How far the content can scroll, as of the handle's last layout.
    fn extent(&self) -> Pixels {
        self.handle.content_size().height - self.handle.viewport_bounds().size.height
    }
}

#[derive(Default)]
struct State {
    last_offset: Pixels,
    moved_at: Option<Instant>,
    /// Dragging the thumb: where on the thumb it was grabbed.
    grab: Option<Pixels>,
    hovered: bool,
    /// A redraw is due when the rest is over (one timer, not a frame each frame).
    waking: bool,
}

/// Where the thumb is on a track: its top and length, how far it can travel, and how far the
/// content can scroll (gpui-kit's `ThumbGeometry`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Thumb {
    /// The thumb's top, in the track's coordinates.
    pub(crate) top: Pixels,
    /// Its length.
    pub(crate) length: Pixels,
    /// How far its top can move along the track.
    pub(crate) travel: Pixels,
    /// How far the content can scroll.
    pub(crate) extent: Pixels,
}

impl Thumb {
    /// The thumb on `track` for a `viewport` tall view of `content` scrolled to `offset`
    /// (`<= 0`); `None` when everything shows.
    pub(crate) fn new(track: Bounds<Pixels>, viewport: Pixels, content: Pixels, offset: Pixels) -> Option<Thumb> {
        let extent = content - viewport;
        if extent <= px(1.) || viewport <= px(0.) {
            return None;
        }
        let track_len = (track.size.height - INSET * 2.).max(px(0.));
        let length = (track_len * (viewport / content)).max(MIN_THUMB).min(track_len);
        let travel = track_len - length;
        let top = track.top() + INSET + travel * (-offset / extent).clamp(0., 1.);
        Some(Thumb { top, length, travel, extent })
    }

    /// The offset that puts the thumb's point `grab` below its top at `y` on `track`.
    pub(crate) fn offset_for(self, track: Bounds<Pixels>, y: Pixels, grab: Pixels) -> Pixels {
        if self.travel <= px(0.) {
            return px(0.);
        }
        -self.extent * ((y - track.top() - INSET - grab) / self.travel).clamp(0., 1.)
    }

    /// The offset a click on the track at `y` moves `offset` to: a page of `page` toward the
    /// click, within the content.
    pub(crate) fn paged(self, y: Pixels, offset: Pixels, page: Pixels) -> Pixels {
        if y < self.top {
            (offset + page).min(px(0.))
        } else {
            (offset - page).max(-self.extent)
        }
    }

    /// `y` is on the thumb.
    pub(crate) fn contains(self, y: Pixels) -> bool {
        y >= self.top && y <= self.top + self.length
    }
}

/// How opaque the bar is, `moved` after the content last moved (`None`: it has not moved
/// since it was drawn first): whole for `IDLE`, then fading over `FADE`.
fn fade(moved: Option<Duration>) -> f32 {
    match moved {
        Some(d) if d < IDLE => 1.,
        Some(d) if d < IDLE + FADE => 1. - (d - IDLE).as_secs_f32() / FADE.as_secs_f32(),
        _ => 0.,
    }
}

impl Element for Scrollbar {
    type RequestLayoutState = ();
    /// Its hitbox, only while there is something to scroll.
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn a11y_role(&self) -> Option<accesskit::Role> {
        // As its hitbox: only while there is something to scroll.
        (self.extent() > px(1.)).then_some(accesskit::Role::ScrollBar)
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        let extent = self.extent();
        node.set_orientation(accesskit::Orientation::Vertical);
        node.set_min_numeric_value(0.);
        node.set_max_numeric_value(extent.to_f64());
        node.set_numeric_value((-self.handle.offset().y).clamp(px(0.), extent).to_f64());
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            position: gpui::Position::Absolute,
            inset: gpui::Edges {
                top: px(0.).into(),
                bottom: px(0.).into(),
                right: px(0.).into(),
                left: gpui::Length::Auto,
            },
            size: Size { width: WIDTH.into(), height: gpui::Length::Auto },
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) -> Option<Hitbox> {
        // As gpui-base's: no hitbox when everything shows, so the strip stays the content's.
        let h = &self.handle;
        Thumb::new(bounds, h.viewport_bounds().size.height, h.content_size().height, h.offset().y)?;
        Some(window.insert_hitbox(bounds, HitboxBehavior::Normal))
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        track: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Option<Hitbox>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (Some(hitbox), Some(id)) = (hitbox.as_ref(), id) else { return };
        let handle = self.handle.clone();
        let offset = handle.offset();
        let Some(t) =
            Thumb::new(track, handle.viewport_bounds().size.height, handle.content_size().height, offset.y)
        else {
            return;
        };
        let state = window.with_element_state(id, |state: Option<Rc<RefCell<State>>>, _| {
            let state = state.unwrap_or_default();
            (state.clone(), state)
        });
        let now = Instant::now();
        let (alpha, active) = {
            let mut s = state.borrow_mut();
            if s.last_offset != offset.y {
                s.last_offset = offset.y;
                s.moved_at = Some(now);
            }
            s.hovered = hitbox.is_hovered(window);
            let active = s.hovered || s.grab.is_some();
            let moved = s.moved_at.map(|at| now.duration_since(at));
            let fades = !active && cx.should_auto_hide_scrollbars();
            let alpha = if fades { fade(moved) } else { 1. };
            match moved {
                // Drawn again once when the rest is over, to start fading.
                Some(d) if fades && d < IDLE && !s.waking => {
                    s.waking = true;
                    let state = state.clone();
                    window
                        .spawn(cx, async move |cx| {
                            cx.background_executor().timer(IDLE - d).await;
                            state.borrow_mut().waking = false;
                            cx.update(|window, _| window.refresh()).ok();
                        })
                        .detach();
                }
                Some(d) if fades && d >= IDLE && alpha > 0. => window.request_animation_frame(),
                _ => {}
            }
            (alpha, active)
        };
        if alpha > 0. {
            let width = if active { THUMB_ACTIVE } else { THUMB };
            let quad = Bounds::new(point(track.right() - INSET - width, t.top), size(width, t.length));
            let opacity = if active { 0.45 } else { 0.28 } * alpha;
            window.paint_quad(fill(quad, self.color.opacity(opacity)).corner_radii(width / 2.));
            window.set_cursor_style(CursorStyle::Arrow, hitbox);
        }

        let (down_handle, down_state, down_hitbox) = (handle.clone(), state.clone(), hitbox.clone());
        let shown = alpha > 0.;
        window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
            // A faded bar takes no press: the content's under it.
            if phase != DispatchPhase::Bubble
                || e.button != MouseButton::Left
                || !shown
                || !down_hitbox.is_hovered(window)
            {
                return;
            }
            // The bar's press: nothing under it (a text selection) starts too.
            cx.stop_propagation();
            let y = e.position.y;
            if t.contains(y) {
                down_state.borrow_mut().grab = Some(y - t.top);
                down_handle.start_drag();
            } else {
                let mut at = down_handle.offset();
                at.y = t.paged(y, at.y, down_handle.viewport_bounds().size.height);
                down_handle.set_offset(at);
            }
            window.refresh();
        });
        let (move_handle, move_state, move_hitbox) = (handle.clone(), state.clone(), hitbox.clone());
        let hovered_then = state.borrow().hovered;
        window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let grab = move_state.borrow().grab;
            match grab {
                Some(grab) if e.pressed_button == Some(MouseButton::Left) => {
                    // The thumb's drag, not a selection under it.
                    cx.stop_propagation();
                    let mut at = move_handle.offset();
                    at.y = t.offset_for(track, e.position.y, grab);
                    move_handle.set_offset(at);
                    window.refresh();
                }
                _ if move_hitbox.is_hovered(window) != hovered_then => window.refresh(),
                _ => {}
            }
        });
        let (up_handle, up_state) = (handle, state);
        window.on_mouse_event(move |e: &MouseUpEvent, phase, window, _| {
            if phase == DispatchPhase::Bubble
                && e.button == MouseButton::Left
                && up_state.borrow_mut().grab.take().is_some()
            {
                up_handle.end_drag();
                window.refresh();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> Bounds<Pixels> {
        Bounds::new(point(px(0.), px(100.)), size(WIDTH, px(404.)))
    }

    #[test]
    fn the_thumb_follows_the_offset_and_back() {
        let track = track();
        assert_eq!(Thumb::new(track, px(400.), px(400.), px(0.)), None, "everything shows: no thumb");
        let t = Thumb::new(track, px(400.), px(1600.), px(0.)).unwrap();
        assert_eq!((t.top, t.length, t.extent), (px(102.), px(100.), px(1200.)), "a quarter shown: a quarter long");
        let end = Thumb::new(track, px(400.), px(1600.), px(-1200.)).unwrap();
        assert_eq!(end.top + end.length, px(502.), "at the end: at the bottom");
        assert_eq!(t.offset_for(track, px(102.) + px(150.), px(0.)), px(-600.), "dragged half way: half way");
        assert_eq!(t.offset_for(track, px(9999.), px(0.)), px(-1200.), "dragged past the end: the end");
        assert_eq!(t.offset_for(track, px(0.), px(0.)), px(0.), "dragged past the top: the top");
    }

    #[test]
    fn a_long_content_keeps_a_thumb_to_grab() {
        let t = Thumb::new(track(), px(400.), px(400_000.), px(0.)).unwrap();
        assert_eq!(t.length, MIN_THUMB);
        assert_eq!(t.travel, px(400.) - MIN_THUMB);
    }

    #[test]
    fn a_track_click_pages_toward_it_within_the_content() {
        let t = Thumb::new(track(), px(400.), px(1600.), px(-600.)).unwrap();
        assert!(t.contains(t.top + px(1.)));
        assert_eq!(t.paged(t.top + t.length + px(5.), px(-600.), px(400.)), px(-1000.), "below: a page down");
        assert_eq!(t.paged(t.top - px(5.), px(-600.), px(400.)), px(-200.), "above: a page up");
        assert_eq!(t.paged(t.top - px(5.), px(-200.), px(400.)), px(0.), "not past the top");
        assert_eq!(t.paged(t.top + t.length + px(5.), px(-1000.), px(400.)), px(-1200.), "not past the end");
    }

    /// A handle that shows 400 of 1600 pixels, scrolled 600 down.
    #[derive(Clone)]
    struct Fixed;

    impl ScrollbarHandle for Fixed {
        fn viewport_bounds(&self) -> Bounds<Pixels> {
            Bounds::new(point(px(0.), px(0.)), size(px(600.), px(400.)))
        }
        fn offset(&self) -> Point<Pixels> {
            point(px(0.), px(-600.))
        }
        fn set_offset(&self, _: Point<Pixels>) {}
        fn content_size(&self) -> Size<Pixels> {
            size(px(600.), px(1600.))
        }
    }

    #[test]
    fn screen_readers_see_a_vertical_scroll_bar_and_its_position() {
        let bar = vertical("bar", &Fixed);
        assert_eq!(bar.a11y_role(), Some(accesskit::Role::ScrollBar));
        let mut node = accesskit::Node::new(accesskit::Role::ScrollBar);
        bar.write_a11y_info(&mut node);
        assert_eq!(node.orientation(), Some(accesskit::Orientation::Vertical));
        assert_eq!((node.min_numeric_value(), node.max_numeric_value()), (Some(0.), Some(1200.)));
        assert_eq!(node.numeric_value(), Some(600.));
    }

    #[test]
    fn it_fades_after_a_rest() {
        assert_eq!(fade(None), 0.);
        assert_eq!(fade(Some(Duration::ZERO)), 1.);
        let half = fade(Some(IDLE + FADE / 2));
        assert!((half - 0.5).abs() < 0.01, "{half}");
        assert_eq!(fade(Some(IDLE + FADE)), 0.);
    }
}

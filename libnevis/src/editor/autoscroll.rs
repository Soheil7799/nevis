// Adapted from gpui-kit (Longbridge, https://github.com/longbridge/gpui-component), commit
// 1c59d66, crates/base/src/auto_scroll.rs. Licensed under the Apache License, Version 2.0.

//! How fast a drag selection scrolls the text when the pointer is near or past its edge.

use gpui::{Bounds, Pixels, px};

/// How often a drag held past the edge scrolls again.
pub(super) const TICK: std::time::Duration = std::time::Duration::from_millis(16);

/// The scroll per tick for a drag at `y`: positive toward the bottom, `None` away from the
/// edges. It starts 16 px inside `bounds` (a full-screen window leaves the pointer no room
/// outside) and ramps from 12 to 64 px over the 96 px around each edge.
pub(super) fn delta(y: Pixels, bounds: Bounds<Pixels>) -> Option<Pixels> {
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

#[cfg(test)]
mod tests {
    use gpui::{point, size};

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
}

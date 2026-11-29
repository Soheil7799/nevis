//! Tooltips (`libnevis::tooltip`) on a few buttons: English and Persian, one with a shortcut,
//! one at the window's edge, one focusable (Tab shows its tooltip), and one whose tooltip is
//! hoverable, with content of its own and a button in it.
//!
//! ```sh
//! cargo run -p libnevis --example tooltips
//! ```
//!
//! For screenshots, `LIBNEVIS_TOOLTIPS_HOVER=<button id>` (`close`, `fa-close`, `edge`, `rich`) puts
//! the pointer on that button after the first frame. `LIBNEVIS_TOOLTIPS_APP_ID` sets the
//! Wayland app id (`dev.shirvani.NevisTooltips` by default).

use std::time::Duration;

use gpui::{
    App, Bounds, Context, Entity, FocusHandle, Modifiers, MouseMoveEvent, PlatformInput, Window, WindowBounds,
    WindowOptions, div, point, prelude::*, px, size,
};
use libnevis::Style;
use libnevis::tooltip::{Tooltip, TooltipLayer, WithTooltip};

const BACKGROUND: u32 = 0x1e1e2e;

/// A button: id, label, where (x, y), tooltip, keys.
type Button = (&'static str, &'static str, (f32, f32), &'static str, Option<&'static str>);

const BUTTONS: &[Button] = &[
    ("close", "×", (40., 40.), "Close tab", Some("Ctrl+W")),
    ("fa-close", "بستن", (380., 40.), "بستن زبانه", Some("Ctrl+W")),
    ("edge", "Edge", (430., 200.), "A tooltip at the window's corner stays inside it", None),
    ("rich", "Rich", (200., 140.), "A tooltip to move onto, with a button in it", None),
];

/// The hoverable tooltip's content: a line, and a button that can be clicked.
fn rich(_: &mut Window, _: &mut App) -> gpui::AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child("Move onto me: I stay.")
        .child(
            div()
                .id("rich-button")
                .px(px(8.))
                .py(px(2.))
                .rounded(px(4.))
                .bg(gpui::rgb(0x89b4fa))
                .text_color(gpui::rgb(BACKGROUND))
                .cursor_pointer()
                .child("Click me")
                .on_click(|_, _, _| println!("tooltips: clicked inside the tooltip")),
        )
        .into_any_element()
}

struct Demo {
    tooltips: Entity<TooltipLayer>,
    focus: FocusHandle,
    style: Style,
}

impl Render for Demo {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let text = gpui::rgb(0xcdd6f4);
        let buttons = BUTTONS.iter().map(|&(id, label, (x, y), tip, keys)| {
            let tooltip = Tooltip::new(tip);
            let tooltip = match keys {
                Some(keys) => tooltip.keys(keys),
                None => tooltip,
            };
            let tooltip = if id == "rich" { tooltip.hoverable(true).content(rich) } else { tooltip };
            div()
                .id(id)
                .absolute()
                .left(px(x))
                .top(px(y))
                .px(px(12.))
                .py(px(6.))
                .rounded(px(8.))
                .bg(gpui::rgb(0x313244))
                .text_color(text)
                .font_family(if id == "fa-close" { libnevis::fonts::PERSIAN.into() } else { self.style.body_font().clone() })
                .child(label)
                .with_tooltip(&self.tooltips, tooltip)
        });
        let focusable = div()
            .id("focusable")
            .absolute()
            .left(px(40.))
            .top(px(140.))
            .px(px(12.))
            .py(px(6.))
            .rounded(px(8.))
            .bg(gpui::rgb(0x313244))
            .text_color(text)
            .track_focus(&self.focus)
            .tab_stop(true)
            .focus_visible(|s| s.border_1().border_color(gpui::rgb(0x89b4fa)))
            .child("Tab to me")
            .with_tooltip(&self.tooltips, Tooltip::new("Shown for keyboard focus too").focus(&self.focus));
        div().size_full().bg(gpui::rgb(BACKGROUND)).children(buttons).child(focusable).child(self.tooltips.clone())
    }
}

fn main() {
    let app_id = std::env::var("LIBNEVIS_TOOLTIPS_APP_ID").unwrap_or_else(|_| "dev.shirvani.NevisTooltips".into());
    let hover = std::env::var("LIBNEVIS_TOOLTIPS_HOVER").ok();
    gpui_platform::application().run(move |cx: &mut App| {
        libnevis::fonts::load(cx);
        let bounds = Bounds::centered(None, size(px(560.), px(260.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            app_id: Some(app_id),
            ..Default::default()
        };
        let opened = cx.open_window(options, |window, cx| {
            let style = Style::from_colors(gpui::rgb(BACKGROUND).into(), gpui::rgb(0xcdd6f4).into(), gpui::rgb(0x89b4fa).into());
            let tooltips = cx.new(|cx| TooltipLayer::new(style.clone(), window, cx));
            cx.new(|cx| Demo { tooltips, focus: cx.focus_handle(), style })
        });
        let window = match opened {
            Ok(window) => window,
            Err(err) => {
                eprintln!("tooltips: no window: {err}");
                cx.quit();
                return;
            }
        };
        let Some(&(_, _, (x, y), _, _)) = hover.and_then(|id| BUTTONS.iter().find(|b| b.0 == id)) else { return };
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let moved = MouseMoveEvent { position: point(px(x + 10.), px(y + 10.)), pressed_button: None, modifiers: Modifiers::none() };
            let sent = window.update(cx, |_, window, cx| {
                window.dispatch_event(PlatformInput::MouseMove(moved), cx);
            });
            if let Err(err) = sent {
                eprintln!("tooltips: {err}");
            }
        })
        .detach();
    });
}

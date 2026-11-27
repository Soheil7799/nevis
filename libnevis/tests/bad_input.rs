//! Offsets and lines from the host that don't fit the text (past its end, inside a character)
//! are clamped, never a panic. Hosted in a headless GPUI window, as `events.rs`.

use std::path::PathBuf;

use gpui::{AppContext, Bounds, WindowBounds, WindowOptions, point, px, size};
use libnevis::editor::Editor;
use libnevis::{Options, Style};

#[test]
#[allow(clippy::reversed_empty_ranges, reason = "backwards ranges are part of the bad input")]
fn offsets_past_the_text_or_inside_a_character_are_clamped() {
    gpui_platform::headless().run(move |cx| {
        let style = Style::from_colors(gpui::white(), gpui::black(), gpui::blue());
        // "سلام" is two bytes a letter: odd offsets fall inside one.
        let text = "# سلام\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
        let bounds = Bounds { origin: point(px(0.), px(0.)), size: size(px(800.), px(600.)) };
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        let window = cx
            .open_window(options, |window, cx| cx.new(|cx| Editor::new(PathBuf::new(), text, None, style, Options::default(), window, cx)))
            .unwrap();
        cx.spawn(async move |cx| {
            window
                .update(cx, |editor, _, cx| {
                    editor.select(3, 5, cx);
                    editor.move_to(10_000, cx);
                    editor.apply(3..10_000, "x", false);
                    editor.apply(7..3, "y", false);
                    editor.select_on_line(10_000, 9..1, cx);
                    editor.go_to_heading_line(10_000, cx);
                    editor.edit_at(10_001, cx);
                    assert_eq!(editor.line_text(10_000), "");
                    editor.scroll_to((10_000, px(5.)), cx);
                })
                .unwrap();
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx)).unwrap();
            let text = window.update(cx, |editor, _, _| editor.text_now().0.to_string()).unwrap();
            assert!(text.starts_with("# ") && text.contains('x'), "{text:?}");
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

//! A chat box on `libnevis::input::Input`: messages above, the composer below.
//!
//! ```sh
//! cargo run -p libnevis --example chat
//! ```
//!
//! Enter sends, Shift+Enter starts a new line; the box grows to eight rows, then scrolls. ↑ on
//! its first row recalls the messages sent, ↓ on its last goes back towards the draft. A pasted
//! picture is counted, not shown. Type Persian (سلام) to see a line turn right to left.
//! `LIBNEVIS_CHAT_APP_ID` sets the Wayland app id (`dev.shirvani.LibnevisChat` by default).

use gpui::{App, Bounds, Context, Entity, Window, WindowBounds, WindowOptions, div, prelude::*, px, size};
use libnevis::Style;
use libnevis::input::{Input, InputEvent};

const BACKGROUND: u32 = 0x1e1e2e;
const TEXT: u32 = 0xcdd6f4;
const ACCENT: u32 = 0x89b4fa;

/// The window's root: what was sent, the composer, and where ↑ ↓ are in the history.
struct Chat {
    sent: Vec<String>,
    pictures: usize,
    composer: Entity<Input>,
    /// The message ↑ ↓ recalled (`None`: the draft), and the draft kept meanwhile.
    recalled: Option<usize>,
    draft: String,
}

impl Chat {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let style = Style::from_colors(gpui::rgb(BACKGROUND).into(), gpui::rgb(TEXT).into(), gpui::rgb(ACCENT).into());
        let composer = cx.new(|cx| {
            Input::new(cx)
                .label("Message")
                .placeholder("Write a message… پیامی بنویسید")
                .style(style)
                .auto_grow(1, 8)
                .submit_on_enter(true)
                .keep_on_submit(false)
                .bare(true)
        });
        cx.subscribe(&composer, Self::on_input).detach();
        composer.update(cx, |c, cx| c.focus(window, cx));
        Chat { sent: Vec::new(), pictures: 0, composer, recalled: None, draft: String::new() }
    }

    fn on_input(&mut self, composer: Entity<Input>, event: &InputEvent, cx: &mut Context<Self>) {
        match event {
            InputEvent::Submit(text) => {
                self.sent.push(text.clone());
                self.recalled = None;
            }
            InputEvent::UpAtTop => self.recall(&composer, true, cx),
            InputEvent::DownAtBottom => self.recall(&composer, false, cx),
            InputEvent::PastePictures(pictures) => self.pictures += pictures.len(),
            _ => return,
        }
        cx.notify();
    }

    /// An older (`older`) or newer message sent into the composer; past the newest, the draft.
    fn recall(&mut self, composer: &Entity<Input>, older: bool, cx: &mut Context<Self>) {
        let next = match (self.recalled, older) {
            (None, true) if !self.sent.is_empty() => {
                self.draft = composer.read(cx).text().to_owned();
                Some(self.sent.len() - 1)
            }
            (Some(i), true) => Some(i.saturating_sub(1)),
            (Some(i), false) if i + 1 < self.sent.len() => Some(i + 1),
            (Some(_), false) => None,
            (None, _) => return,
        };
        self.recalled = next;
        let text = next.map_or_else(|| self.draft.clone(), |i| self.sent[i].clone());
        composer.update(cx, |c, cx| {
            c.set_text(&text, cx);
            // Going back up, the caret at the start: one more ↑ goes on up.
            if older {
                c.select(0..0, cx);
            }
        });
    }
}

impl Render for Chat {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let note = (self.pictures > 0).then(|| format!("{} picture(s) pasted", self.pictures));
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(gpui::rgb(BACKGROUND))
            .text_color(gpui::rgb(TEXT))
            .p_4()
            .gap_2()
            .child(
                div()
                    .id("messages")
                    .flex_1()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(self.sent.iter().map(|m| div().whitespace_normal().child(m.clone()))),
            )
            .children(note)
            // The composer draws bare inside the host's own box.
            .child(div().p_2().rounded_lg().border_1().border_color(gpui::rgb(ACCENT)).child(self.composer.clone()))
    }
}

fn main() {
    let app_id = std::env::var("LIBNEVIS_CHAT_APP_ID").unwrap_or_else(|_| "dev.shirvani.LibnevisChat".into());
    gpui_platform::application().run(move |cx: &mut App| {
        libnevis::init(cx);
        libnevis::fonts::load(cx);
        if let Err(err) = libnevis::bind_default_keys(cx, libnevis::keys::DEFAULT_CONTEXT) {
            eprintln!("chat: {err}");
        }
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let bounds = Bounds::centered(None, size(px(560.), px(640.)), cx);
        let options =
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), app_id: Some(app_id), ..Default::default() };
        if let Err(err) = cx.open_window(options, |window, cx| cx.new(|cx| Chat::new(window, cx))) {
            eprintln!("chat: no window: {err}");
            cx.quit();
        }
    });
}

//! The Settings window's view: a side menu of pages (Appearance, Writing, Windows and tabs,
//! About), each a column of grouped cards, in loom's look as GTK nevis's `chrome_css` draws
//! it. The text colour and the fonts are picked in a card over the page (`finder::card`), as
//! GPUI has no colour or font dialog.

use std::ops::Range;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext, ClickEvent, Context, Entity, FocusHandle, Focusable, FontWeight,
    Hsla, Image, ImageFormat, Role, ScrollStrategy, SharedString, Stateful, Subscription, Task,
    Toggled, UniformListScrollHandle, Window, div, img, prelude::*, px, uniform_list,
};
use nevis_core::color::Rgb;
use nevis_core::palettes::Palette;
use nevis_core::settings::{DEFAULT_TEXT_SIZE, Settings};

use super::look;
use crate::input::{Input, InputEvent};
use crate::finder;
use crate::fonts;
use crate::theme::{self, DEFAULT_BODY, DEFAULT_MONO, Theme, hsla};

/// The pages, in the order the side menu lists them.
const PAGES: [&str; 4] = ["Appearance", "Writing", "Windows and tabs", "About"];

const MARK: &[u8] = include_bytes!("../../../data/dev.shirvani.Nevis.svg");
const SITE: &str = "https://shirvani.dev";
const SOURCE: &str = "https://github.com/Soheil7799/nevis";
const ICON_LICENSE: &str = "https://fontawesome.com/license/free";

/// What the card over the page picks.
#[derive(Clone, Copy, PartialEq)]
enum Picking {
    Color,
    /// The text font, or with `true` the code font.
    Font(bool),
}

pub struct SettingsWindow {
    focus: FocusHandle,
    page: usize,
    /// The side menu's rows.
    nav: [FocusHandle; 4],
    /// Every palette (System, the user's, the built-in ones) and the one chosen.
    palettes: Vec<Palette>,
    choice: String,
    appearance: look::Appearance,
    picking: Option<Picking>,
    hex: Entity<Input>,
    filter: Entity<Input>,
    /// The font families, all and monospaced (worked out once, when first asked for).
    families: Option<Arc<[SharedString]>>,
    monospaced: Option<Arc<[SharedString]>>,
    measuring: Option<Task<()>>,
    shown_fonts: Vec<SharedString>,
    selected_font: usize,
    font_scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl SettingsWindow {
    pub fn new(page: usize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hex = cx.new(|cx| Input::new(cx).label("Text colour, as #rrggbb").placeholder("#rrggbb").style(theme::style(cx)));
        let filter = cx.new(|cx| Input::new(cx).label("Font").placeholder("Find a font").style(theme::style(cx)));
        let subscriptions = vec![
            cx.observe_global::<Theme>(|this, cx| this.reread(cx)),
            cx.subscribe(&filter, |this, _, event: &InputEvent, cx| {
                if *event == InputEvent::Changed {
                    this.filter_fonts(cx);
                }
            }),
        ];
        // The window closed by the window manager: Settings opens anew next time.
        window.on_window_should_close(cx, |_, cx| {
            cx.default_global::<super::Open>().window = None;
            true
        });
        let mut this = SettingsWindow {
            focus: cx.focus_handle(),
            page: page.min(PAGES.len() - 1),
            nav: std::array::from_fn(|_| cx.focus_handle().tab_index(0).tab_stop(true)),
            palettes: Vec::new(),
            choice: String::new(),
            appearance: look::Appearance::default(),
            picking: None,
            hex,
            filter,
            families: None,
            monospaced: None,
            measuring: None,
            shown_fonts: Vec::new(),
            selected_font: 0,
            font_scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        };
        this.reread(cx);
        this.nav[this.page].focus(window, cx);
        this
    }

    /// Reads the themes, the choice and the appearance again (they changed, here or on disk).
    pub fn reread(&mut self, cx: &mut Context<Self>) {
        let config = theme::config_home();
        self.palettes = look::choices(&config, theme::system_dark(cx));
        self.choice = look::choice(&config);
        self.appearance = look::appearance(&config);
        let style = theme::style(cx);
        for field in [&self.hex, &self.filter] {
            field.update(cx, |f, cx| f.set_style(style.clone(), cx));
        }
        cx.notify();
    }

    /// Shows page `page`, its side menu row focused.
    pub fn show_page(&mut self, page: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.page = page.min(PAGES.len() - 1);
        cx.default_global::<super::Open>().page = self.page;
        self.picking = None;
        self.nav[self.page].focus(window, cx);
        cx.notify();
    }

    fn step_page(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.page.saturating_add_signed(by).min(PAGES.len() - 1);
        self.show_page(page, window, cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picking.take().is_some() {
            window.focus(&self.focus, cx);
            return cx.notify();
        }
        cx.default_global::<super::Open>().window = None;
        window.remove_window();
    }

    fn pick(&mut self, what: Picking, window: &mut Window, cx: &mut Context<Self>) {
        self.picking = Some(what);
        match what {
            Picking::Color => {
                let now = self.appearance.text_color.unwrap_or(cx.global::<Theme>().palette.foreground);
                self.hex.update(cx, |f, cx| {
                    f.set_text(&now.to_hex(), cx);
                    f.select_all(cx);
                });
                window.focus(&self.hex.focus_handle(cx), cx);
            }
            Picking::Font(code) => {
                if self.families.is_none() {
                    self.families = Some(cx.text_system().all_font_names().into_iter().map(SharedString::from).collect());
                }
                if code && self.monospaced.is_none() {
                    self.measure_monospaced(cx);
                }
                self.filter.update(cx, |f, cx| f.set_text("", cx));
                window.focus(&self.filter.focus_handle(cx), cx);
            }
        }
        self.filter_fonts(cx);
    }

    /// The monospaced families, by measuring: GPUI tells no font's spacing.
    fn measure_monospaced(&mut self, cx: &mut Context<Self>) {
        let (Some(all), text_system) = (self.families.clone(), cx.text_system().clone()) else { return };
        self.measuring = Some(cx.spawn(async move |this, cx| {
            let monospaced: Arc<[SharedString]> = cx
                .background_spawn(async move {
                    all.iter()
                        .filter(|family| {
                            let font = fonts::font((*family).clone(), FontWeight::NORMAL);
                            let id = text_system.resolve_font(&font);
                            let width = |c| text_system.advance(id, px(16.), c).map(|s| s.width).ok();
                            let narrow = width('i');
                            narrow.is_some() && narrow == width('M') && narrow == width('.')
                        })
                        .cloned()
                        .collect()
                })
                .await;
            this.update(cx, |this, cx| {
                this.monospaced = Some(monospaced);
                this.measuring = None;
                this.filter_fonts(cx);
            })
            .ok();
        }));
    }

    fn filter_fonts(&mut self, cx: &mut Context<Self>) {
        let list = match self.picking {
            Some(Picking::Font(true)) => self.monospaced.clone(),
            Some(Picking::Font(false)) => self.families.clone(),
            _ => None,
        };
        let query = self.filter.read(cx).text().to_lowercase();
        self.shown_fonts = list.map_or_else(Vec::new, |all| fonts_matching(&all, &query));
        self.selected_font = 0;
        self.font_scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn step_font(&mut self, by: isize, cx: &mut Context<Self>) {
        self.selected_font = finder::step(self.selected_font, self.shown_fonts.len(), by);
        self.font_scroll.scroll_to_item(self.selected_font, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Enter in the card: the font chosen, or the colour typed.
    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.picking {
            Some(Picking::Color) => {
                let typed = self.hex.read(cx).text().trim().to_owned();
                let typed = if typed.starts_with('#') { typed } else { format!("#{typed}") };
                match Rgb::hex(&typed) {
                    Some(color) => self.use_color(Some(color), window, cx),
                    None => eprintln!("nevis-gpui: not a colour: {typed}"),
                }
            }
            Some(Picking::Font(code)) => {
                if let Some(family) = self.shown_fonts.get(self.selected_font).cloned() {
                    self.use_font(code, Some(family.to_string()), window, cx);
                }
            }
            None => {}
        }
    }

    fn use_color(&mut self, color: Option<Rgb>, window: &mut Window, cx: &mut Context<Self>) {
        look::change(|a| a.text_color = color, cx);
        self.done_picking(window, cx);
    }

    fn use_font(&mut self, code: bool, family: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        look::change(|a| if code { a.code_font = family } else { a.text_font = family }, cx);
        self.done_picking(window, cx);
    }

    fn done_picking(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picking = None;
        window.focus(&self.focus, cx);
        self.reread(cx);
    }

    fn side(&self, ui: &Ui, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = PAGES.iter().enumerate().map(|(ix, name)| {
            let selected = ix == self.page;
            ring(
                div()
                    .id(("page", ix))
                    .role(Role::Tab)
                    .aria_label(*name)
                    .aria_selected(selected)
                    .track_focus(&self.nav[ix])
                    .mx(px(8.))
                    .my(px(1.))
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(selected, |d| d.bg(ui.accent.opacity(0.12)).font_weight(FontWeight::SEMIBOLD))
                    .when(!selected, |d| d.hover(|d| d.bg(ui.text.opacity(0.05))))
                    .on_click(cx.listener(move |this, _, window, cx| this.show_page(ix, window, cx)))
                    .child(*name),
                ui,
            )
        });
        let version = format!("nevis {}", env!("CARGO_PKG_VERSION"));
        div()
            .w(px(200.))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(ui.surface)
            .border_r_1()
            .border_color(ui.text.opacity(0.07))
            .child(
                div()
                    .id("settings-title")
                    .role(Role::Heading)
                    .aria_level(1)
                    .pt(px(18.))
                    .pb(px(10.))
                    .pl(px(20.))
                    .text_size(px(15.))
                    .font_weight(FontWeight::BOLD)
                    .child("Settings"),
            )
            .child(div().id("settings-pages").role(Role::TabList).aria_label("Pages").flex().flex_col().children(rows))
            .child(div().flex_1())
            .child(ring(
                div()
                    .id("settings-version")
                    .role(Role::Button)
                    .aria_label("About nevis")
                    .tab_index(0)
                    .px(px(20.))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(ui.text.opacity(0.07))
                    .text_color(ui.muted)
                    .font(fonts::font(ui.mono.clone(), FontWeight::NORMAL))
                    .text_size(px(11.5))
                    .cursor_pointer()
                    .hover(|d| d.bg(ui.text.opacity(0.05)).text_color(ui.text))
                    .on_click(cx.listener(|this, _, window, cx| this.show_page(3, window, cx)))
                    .child(version),
                ui,
            ))
    }

    fn appearance_page(&self, ui: &Ui, now: &Settings, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.global::<Theme>();
        let dark = theme.colors.dark;
        let mode = segments(
            "mode",
            "Mode",
            &[("Light", !dark), ("Dark", dark)],
            ui,
            |ix, _, cx| look::set_dark(ix == 1, cx),
        );
        let folder = button("themes-folder", "Open folder", "Open the themes folder", ui, |_, cx| {
            match look::themes_folder(&theme::config_home()) {
                Ok(dir) => cx.open_with_system(&dir),
                Err(err) => eprintln!("nevis-gpui: themes folder: {err}"),
            }
        });
        let tiles = look::of_mode(&self.palettes, dark)
            .into_iter()
            .enumerate()
            .map(|(ix, palette)| self.tile(ix, palette, ui))
            .collect::<Vec<_>>();
        let grid = div()
            .id("themes")
            .role(Role::RadioGroup)
            .aria_label("Theme")
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .px(px(10.))
            .pb(px(10.))
            .children(tiles);
        let color_now = theme.colors.text;
        let color = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .when(self.appearance.text_color.is_some(), |d| {
                d.child(button("color-reset", "Theme's", "Back to the theme's text colour", ui, |_, cx| {
                    look::change(|a| a.text_color = None, cx)
                }))
            })
            .child(div().size(px(14.)).rounded_full().bg(hsla(color_now)))
            .child(self.listen_button("color-change", "Change…", "Change the text colour", Picking::Color, ui, cx));
        let size = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .when(now.text_size != DEFAULT_TEXT_SIZE, |d| {
                d.child(button("size-reset", "Reset", "Back to the default size", ui, |_, cx| {
                    super::change(|s| s.text_size = DEFAULT_TEXT_SIZE, cx)
                }))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .p(px(2.))
                    .rounded(px(10.))
                    .bg(ui.text.opacity(0.06))
                    .child(button("size-down", "−", "Smaller", ui, |_, cx| super::change(|s| s.text_size -= 1.0, cx)))
                    .child(
                        div()
                            .id("size")
                            .role(Role::Status)
                            .aria_label(format!("Text size {} points", now.text_size))
                            .w(px(56.))
                            .flex()
                            .justify_center()
                            .child(format!("{} pt", now.text_size)),
                    )
                    .child(button("size-up", "+", "Larger", ui, |_, cx| super::change(|s| s.text_size += 1.0, cx))),
            );
        let width = segments(
            "width",
            "Width",
            &[("Full width", !now.centered), ("Centered", now.centered)],
            ui,
            |ix, _, cx| super::change(|s| s.centered = ix == 1, cx),
        );
        vec![
            section("Theme", ui),
            card(
                vec![
                    row("Mode", Some("Dark or light, in the version of the theme you chose last"), mode, ui),
                    row("Theme", Some("Click one to use it. Add your own in ~/.config/nevis/themes"), folder, ui).joined(),
                    Row::bare(grid.into_any_element()),
                ],
                ui,
            ),
            section("Text", ui),
            card(
                vec![
                    row("Color", Some("Kept readable on the theme's background"), color, ui),
                    row("Font", Some("For notes, rendered and in Live Preview"), self.font_control(false, ui, cx), ui),
                    row("Code font", Some("For code, tables and the source view"), self.font_control(true, ui, cx), ui),
                    row("Size", None, size, ui),
                    row("Width", Some("Centered keeps lines to a readable length, in both views"), width, ui),
                ],
                ui,
            ),
        ]
    }

    /// A palette as a tile: a little page in its colours ("Aa" in its text colour, a line in its
    /// quiet colour, its accents as dots), its name under it.
    fn tile(&self, ix: usize, palette: Palette, ui: &Ui) -> AnyElement {
        let on = palette.id == self.choice;
        let p = &palette;
        let page = div()
            .relative()
            .h(px(58.))
            .w_full()
            .rounded(px(9.))
            .bg(hsla(p.background))
            .border_1()
            .border_color(hsla(p.background.mix(p.foreground, 0.2)))
            .child(
                div()
                    .absolute()
                    .left(px(11.))
                    .top(px(4.))
                    .text_size(px(18.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(p.foreground))
                    .child("Aa"),
            )
            .child(div().absolute().left(px(52.)).right(px(12.)).top(px(18.)).h(px(5.)).rounded(px(2.5)).bg(hsla(p.comment)))
            .child(
                div().absolute().left(px(12.)).bottom(px(9.)).flex().gap(px(5.)).children(
                    [p.accent, p.red, p.green, p.blue, p.purple].map(|c| div().size(px(9.)).rounded_full().bg(hsla(c))),
                ),
            );
        let id = palette.id.clone();
        ring(
            div()
                .id(("theme", ix))
                .role(Role::RadioButton)
                .aria_label(SharedString::from(palette.name.clone()))
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .tab_index(0)
                .w(px(130.))
                .p(px(4.))
                .pb(px(6.))
                .rounded(px(10.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .cursor_pointer()
                .when(on, |d| d.bg(ui.accent.opacity(0.14)))
                .when(!on, |d| d.hover(|d| d.bg(ui.text.opacity(0.06))))
                .on_click(move |_, _, cx| look::choose(&id, cx))
                .child(page)
                .child(
                    div()
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(if on { ui.text } else { ui.muted })
                        .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(palette.name.clone()),
                ),
            ui,
        )
        .when(on, |d| d.border_color(ui.accent))
        .into_any_element()
    }

    /// The text font, or with `code` the code font: its name in itself, a way to pick another,
    /// and back to the default.
    fn font_control(&self, code: bool, ui: &Ui, cx: &mut Context<Self>) -> AnyElement {
        let chosen = if code { &self.appearance.code_font } else { &self.appearance.text_font };
        let family: SharedString = chosen.clone().unwrap_or_else(|| (if code { DEFAULT_MONO } else { DEFAULT_BODY }).to_owned()).into();
        let which = if code { "code font" } else { "text font" };
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .when(chosen.is_some(), |d| {
                d.child(button(if code { "code-font-reset" } else { "font-reset" }, "Default", format!("Back to the default {which}"), ui, move |_, cx| {
                    look::change(|a| if code { a.code_font = None } else { a.text_font = None }, cx)
                }))
            })
            .child(div().max_w(px(150.)).truncate().font(fonts::font(family.clone(), FontWeight::NORMAL)).child(family))
            .child(self.listen_button(
                if code { "code-font-change" } else { "font-change" },
                "Change…",
                format!("Change the {which}"),
                Picking::Font(code),
                ui,
                cx,
            ))
            .into_any_element()
    }

    /// "Change…": opens the card picking `what`.
    fn listen_button(&self, id: &'static str, label: &'static str, spoken: impl Into<SharedString>, what: Picking, ui: &Ui, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let this = cx.entity().downgrade();
        button(id, label, spoken, ui, move |window, cx| {
            this.update(cx, |this, cx| this.pick(what, window, cx)).ok();
        })
    }

    fn writing_page(&self, ui: &Ui, now: &Settings) -> Vec<AnyElement> {
        let opens = segments("opens", "Files open", &[("Rendered", now.open_rendered), ("As source", !now.open_rendered)], ui, |ix, _, cx| {
            super::change(|s| s.open_rendered = ix == 0, cx)
        });
        let edit_as = segments("edit-as", "Edit as", &[("Live preview", now.live_preview), ("Source", !now.live_preview)], ui, |ix, _, cx| {
            super::change(|s| s.live_preview = ix == 0, cx)
        });
        let breaks = segments(
            "breaks",
            "Single line breaks",
            &[("Shown", !now.strict_line_breaks), ("Joined", now.strict_line_breaks)],
            ui,
            |ix, _, cx| super::change(|s| s.strict_line_breaks = ix == 1, cx),
        );
        vec![
            section("Editing", ui),
            card(
                vec![
                    row("Wrap long lines", None, switch("wrap", "Wrap long lines", now.wrap, ui, |on, cx| super::change(|s| s.wrap = on, cx)), ui),
                    row(
                        "Line numbers",
                        Some("In the source view"),
                        switch("line-numbers", "Line numbers", now.line_numbers, ui, |on, cx| super::change(|s| s.line_numbers = on, cx)),
                        ui,
                    ),
                    row(
                        "Continue lists on Enter",
                        Some("Lists, checklists and quotes carry on to the next line"),
                        switch("lists", "Continue lists on Enter", now.continue_lists, ui, |on, cx| super::change(|s| s.continue_lists = on, cx)),
                        ui,
                    ),
                    row(
                        "Check spelling",
                        Some("Right-click a word for corrections and the language. Code and Persian are skipped."),
                        switch("spelling", "Check spelling", now.spell_check, ui, |on, cx| super::change(|s| s.spell_check = on, cx)),
                        ui,
                    ),
                    row(
                        "Save automatically",
                        Some("A second after you stop typing. New notes still ask for a name first."),
                        switch("autosave", "Save automatically", now.autosave, ui, |on, cx| super::change(|s| s.autosave = on, cx)),
                        ui,
                    ),
                ],
                ui,
            ),
            section("Markdown", ui),
            card(
                vec![
                    row("Files open", None, opens, ui),
                    row("Edit as", Some("Live preview hides the markup except on the line you're editing"), edit_as, ui),
                    row("Single line breaks", Some("Shown, as in Obsidian, or joined into the paragraph, as on GitHub"), breaks, ui),
                ],
                ui,
            ),
        ]
    }

    fn windows_page(&self, ui: &Ui, now: &Settings) -> Vec<AnyElement> {
        let outside = segments(
            "outside",
            "Files opened from outside go in",
            &[("A new window", now.outside_in_window), ("A tab", !now.outside_in_window)],
            ui,
            |ix, _, cx| super::change(|s| s.outside_in_window = ix == 0, cx),
        );
        let bar = segments(
            "tab-bar",
            "Show the tab bar with",
            &[("Two tabs or more", !now.tab_bar_always), ("Always", now.tab_bar_always)],
            ui,
            |ix, _, cx| super::change(|s| s.tab_bar_always = ix == 1, cx),
        );
        vec![
            section("Opening files", ui),
            card(vec![row("Files opened from outside go in", Some("From a file manager or a terminal"), outside, ui)], ui),
            section("Tabs", ui),
            card(vec![row("Show the tab bar with", None, bar, ui)], ui),
        ]
    }

    /// About nevis: its mark, its name, who made it, what it is, and the versions.
    fn about_page(&self, ui: &Ui) -> Vec<AnyElement> {
        let mark = Arc::new(Image::from_bytes(ImageFormat::Svg, MARK.to_vec()));
        let line = |text: &'static str| div().text_color(ui.muted).child(text);
        vec![
            div()
                .flex()
                .flex_col()
                .items_center()
                .pt(px(36.))
                .child(img(mark).id("about-mark").role(Role::Image).aria_label("nevis's mark: a pen nib").size(px(88.)).mb(px(16.)))
                .child(div().id("about-name").role(Role::Heading).aria_level(2).text_size(px(32.)).font_weight(FontWeight::EXTRA_BOLD).child("nevis"))
                .child(div().flex().items_center().gap(px(4.)).text_color(ui.muted).child("by").child(link("about-site", "shirvani.dev", SITE, ui)))
                .child(div().mt(px(14.)).child("A fast, minimal text and Markdown editor."))
                .child(div().mt(px(14.)).flex().items_center().gap(px(8.)).text_color(ui.muted).child(link("about-source", "Source code", SOURCE, ui)).child("·").child("MIT license"))
                .child(
                    div()
                        .id("about-version")
                        .mt(px(22.))
                        .text_color(ui.muted)
                        .font(fonts::font(ui.mono.clone(), FontWeight::NORMAL))
                        .text_size(px(11.5))
                        .child(format!("nevis {} · GPUI", env!("CARGO_PKG_VERSION"))),
                )
                .child(
                    div()
                        .mt(px(6.))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_size(px(11.5))
                        .child(line("The pen nib is Font Awesome Free's,"))
                        .child(link("about-credit", "CC BY 4.0", ICON_LICENSE, ui)),
                )
                .into_any_element(),
        ]
    }

    /// The card over the page: a colour typed or one of the theme's, or a font from the list.
    fn picker(&self, what: Picking, ui: &Ui, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        let dismiss = move |window: &mut Window, cx: &mut App| {
            this.update(cx, |this, cx| this.close(window, cx)).ok();
        };
        match what {
            Picking::Color => {
                let p = &cx.global::<Theme>().palette;
                let swatches = [
                    ("Theme's text", p.foreground),
                    ("Accent", p.accent),
                    ("Red", p.red),
                    ("Orange", p.orange),
                    ("Yellow", p.yellow),
                    ("Green", p.green),
                    ("Cyan", p.cyan),
                    ("Blue", p.blue),
                    ("Purple", p.purple),
                    ("Quiet", p.comment),
                    ("White", Rgb::WHITE),
                    ("Black", Rgb::BLACK),
                ];
                let grid = div().id("swatches").role(Role::Group).aria_label("The theme's colours").flex().flex_wrap().gap(px(8.)).p(px(6.)).children(
                    swatches.into_iter().enumerate().map(|(ix, (name, color))| {
                        let this = cx.entity().downgrade();
                        ring(
                            div()
                                .id(("swatch", ix))
                                .role(Role::Button)
                                .aria_label(format!("{name}, {}", color.to_hex()))
                                .tab_index(0)
                                .size(px(32.))
                                .rounded(px(8.))
                                .cursor_pointer()
                                .child(div().size_full().rounded(px(6.)).bg(hsla(color)).border_1().border_color(ui.text.opacity(0.15)))
                                .on_click(move |_, window, cx| {
                                    this.update(cx, |this, cx| this.use_color(Some(color), window, cx)).ok();
                                }),
                            ui,
                        )
                    }),
                );
                let note = div().px(px(6.)).text_size(px(12.)).text_color(ui.muted).child("Type a colour as #rrggbb and press Enter, or click one. It is kept readable on the background.");
                finder::card("Text colour", 440., self.hex.clone().into_any_element(), vec![grid.into_any_element(), note.into_any_element()], dismiss, cx)
                    .into_any_element()
            }
            Picking::Font(code) => {
                let count = self.shown_fonts.len();
                let list = uniform_list(
                    "fonts",
                    count,
                    cx.processor(|this, range: Range<usize>, _, cx| {
                        range
                            .filter_map(|ix| {
                                let family = this.shown_fonts.get(ix)?.clone();
                                let entity = cx.entity().downgrade();
                                Some(
                                    finder::row(("font", ix), ix == this.selected_font, family.clone(), move |_, window, cx| {
                                        entity
                                            .update(cx, |this, cx| {
                                                this.selected_font = ix;
                                                this.choose(window, cx);
                                            })
                                            .ok();
                                    }, cx)
                                    .h(px(32.))
                                    .truncate()
                                    .font(fonts::font(family.clone(), FontWeight::NORMAL))
                                    .child(family),
                                )
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.font_scroll)
                .h(px(360.))
                .into_any_element();
                let waiting = code && self.monospaced.is_none();
                let body = if waiting {
                    vec![div().p(px(10.)).text_color(ui.muted).child("Finding the monospaced fonts…").into_any_element()]
                } else {
                    vec![div().id("font-list").role(Role::ListBox).aria_label("Fonts").child(list).into_any_element()]
                };
                finder::card(if code { "Code font" } else { "Text font" }, 440., self.filter.clone().into_any_element(), body, dismiss, cx).into_any_element()
            }
        }
    }
}

/// The families whose names hold `query` (lower case), in their order.
fn fonts_matching(all: &[SharedString], query: &str) -> Vec<SharedString> {
    all.iter().filter(|f| f.to_lowercase().contains(query)).cloned().collect()
}

impl Focusable for SettingsWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The colours and fonts the controls are drawn in.
struct Ui {
    text: Hsla,
    muted: Hsla,
    accent: Hsla,
    on_accent: Hsla,
    surface: Hsla,
    background: Hsla,
    body: SharedString,
    mono: SharedString,
}

impl Ui {
    fn new(cx: &App) -> Ui {
        let theme = cx.global::<Theme>();
        let c = &theme.colors;
        let on_accent = if c.accent.contrast(Rgb::BLACK) > c.accent.contrast(Rgb::WHITE) { Rgb::BLACK } else { Rgb::WHITE };
        Ui {
            text: hsla(c.text),
            muted: finder::muted(cx),
            accent: hsla(c.accent),
            on_accent: hsla(on_accent),
            surface: hsla(c.surface),
            background: hsla(c.background),
            body: theme.body.clone(),
            mono: theme.mono.clone(),
        }
    }
}

/// A keyboard-focus ring: a 2 px border, transparent until focus comes by keys (loom's).
fn ring<E: InteractiveElement + Styled>(el: E, ui: &Ui) -> E {
    let ring = ui.accent.opacity(0.7);
    el.border_2().border_color(gpui::transparent_black()).focus_visible(move |d| d.border_color(ring))
}

/// A section's title, over its card.
fn section(title: &'static str, ui: &Ui) -> AnyElement {
    div()
        .id(title)
        .role(Role::Heading)
        .aria_level(3)
        .aria_label(title)
        .mt(px(22.))
        .mb(px(8.))
        .ml(px(4.))
        .text_size(px(11.5))
        .font_weight(FontWeight::BOLD)
        .text_color(ui.muted)
        .child(title.to_uppercase())
        .into_any_element()
}

/// A row of a card: the setting's name (and a line about it) on the left, its control on the
/// right; or anything across the card.
struct Row {
    element: AnyElement,
    /// No line under it (the theme grid follows its row).
    joined: bool,
}

impl Row {
    fn bare(element: AnyElement) -> Row {
        Row { element, joined: true }
    }

    fn joined(mut self) -> Row {
        self.joined = true;
        self
    }
}

fn row(name: &'static str, about: Option<&'static str>, control: impl IntoElement, ui: &Ui) -> Row {
    let words = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(name)
        .children(about.map(|about| div().text_size(px(12.)).text_color(ui.muted).child(about)));
    Row {
        element: div().flex().items_center().gap(px(24.)).px(px(16.)).py(px(10.)).min_h(px(52.)).child(words).child(control).into_any_element(),
        joined: false,
    }
}

/// Rows grouped in a card, a faint line between them.
fn card(rows: Vec<Row>, ui: &Ui) -> AnyElement {
    let last = rows.len().saturating_sub(1);
    div()
        .flex()
        .flex_col()
        .rounded(px(10.))
        .bg(ui.text.opacity(0.035))
        .border_1()
        .border_color(ui.text.opacity(0.06))
        .children(rows.into_iter().enumerate().map(|(ix, row)| {
            div().when(ix != last && !row.joined, |d| d.border_b_1().border_color(ui.text.opacity(0.05))).child(row.element)
        }))
        .into_any_element()
}

/// An on/off switch.
fn switch(id: &'static str, label: &'static str, on: bool, ui: &Ui, set: impl Fn(bool, &mut App) + 'static) -> Stateful<gpui::Div> {
    ring(
        div()
            .id(id)
            .role(Role::Switch)
            .aria_label(label)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .tab_index(0)
            .flex_none()
            .w(px(40.))
            .h(px(24.))
            .rounded_full()
            .cursor_pointer()
            .child(
                div()
                    .size_full()
                    .rounded_full()
                    .px(px(2.))
                    .flex()
                    .items_center()
                    .when(on, |d| d.justify_end())
                    .bg(if on { ui.accent } else { ui.text.opacity(0.16) })
                    .when(!on, |d| d.hover(|d| d.bg(ui.text.opacity(0.24))))
                    .child(div().size(px(if on { 16. } else { 14. })).mx(px(1.)).rounded_full().bg(if on { ui.on_accent } else { ui.text })),
            )
            .on_click(move |_, _, cx| set(!on, cx)),
        ui,
    )
}

/// One of a few choices, as one segmented control: (label, chosen) each; `set` gets the index.
fn segments(id: &'static str, label: &'static str, options: &[(&'static str, bool)], ui: &Ui, set: impl Fn(usize, &mut Window, &mut App) + 'static) -> AnyElement {
    let set = std::rc::Rc::new(set);
    div()
        .id(id)
        .role(Role::RadioGroup)
        .aria_label(label)
        .flex_none()
        .flex()
        .p(px(2.))
        .rounded(px(10.))
        .bg(ui.text.opacity(0.06))
        .children(options.iter().enumerate().map(|(ix, &(name, chosen))| {
            let set = set.clone();
            ring(
                div()
                    .id((id, ix))
                    .role(Role::RadioButton)
                    .aria_label(name)
                    .aria_toggled(if chosen { Toggled::True } else { Toggled::False })
                    .tab_index(0)
                    .px(px(12.))
                    .py(px(2.))
                    .rounded(px(8.))
                    .text_size(px(13.))
                    .cursor_pointer()
                    .when(chosen, |d| d.bg(ui.text.opacity(0.14)).text_color(ui.text).font_weight(FontWeight::SEMIBOLD).shadow_sm())
                    .when(!chosen, |d| d.text_color(ui.muted).hover(|d| d.text_color(ui.text)))
                    .on_click(move |_: &ClickEvent, window, cx| set(ix, window, cx))
                    .child(name),
                ui,
            )
        }))
        .into_any_element()
}

/// A small button (`spoken`: what a screen reader calls it).
fn button(id: &'static str, label: &'static str, spoken: impl Into<SharedString>, ui: &Ui, click: impl Fn(&mut Window, &mut App) + 'static) -> Stateful<gpui::Div> {
    ring(
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(spoken)
            .tab_index(0)
            .flex_none()
            .h(px(28.))
            .px(px(10.))
            .flex()
            .items_center()
            .rounded(px(8.))
            .bg(ui.text.opacity(0.06))
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .hover(|d| d.bg(ui.text.opacity(0.12)))
            .on_click(move |_, window, cx| click(window, cx))
            .child(label),
        ui,
    )
}

/// A web link, in the muted colour, the accent on hover; opens in the browser.
fn link(id: &'static str, label: &'static str, url: &'static str, ui: &Ui) -> Stateful<gpui::Div> {
    let accent = ui.accent;
    ring(
        div()
            .id(id)
            .role(Role::Link)
            .aria_label(label)
            .tab_index(0)
            .underline()
            .cursor_pointer()
            .hover(move |d| d.text_color(accent))
            .on_click(move |_, _, cx| cx.open_url(url))
            .child(label),
        ui,
    )
}

/// Where a page starts in the window's own scroll: its title.
fn page_title(title: &'static str) -> AnyElement {
    div()
        .id("page-title")
        .role(Role::Heading)
        .aria_level(2)
        .aria_label(title)
        .text_size(px(22.))
        .font_weight(FontWeight::BOLD)
        .mb(px(4.))
        .child(title)
        .into_any_element()
}

impl Render for SettingsWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Ui::new(cx);
        let now = cx.global::<super::Current>().0;
        let body = match self.page {
            0 => self.appearance_page(&ui, &now, cx),
            1 => self.writing_page(&ui, &now),
            2 => self.windows_page(&ui, &now),
            _ => self.about_page(&ui),
        };
        let title = (self.page < 3).then(|| page_title(PAGES[self.page]));
        let close = ring(
            div()
                .id("settings-close")
                .role(Role::Button)
                .aria_label("Close Settings (Esc)")
                .tab_index(0)
                .absolute()
                .top(px(10.))
                .right(px(12.))
                .size(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(8.))
                .text_size(px(19.))
                .text_color(ui.muted)
                .cursor_pointer()
                .hover(|d| d.bg(ui.text.opacity(0.08)).text_color(ui.text))
                .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))
                .child("×"),
            &ui,
        );
        let picker = self.picking.map(|what| self.picker(what, &ui, cx));
        div()
            .id("settings")
            .key_context("Settings")
            .track_focus(&self.focus)
            .role(Role::Dialog)
            .aria_label("Settings")
            .size_full()
            .relative()
            .flex()
            .bg(ui.background)
            .text_color(ui.text)
            .font(fonts::font(ui.body.clone(), FontWeight::NORMAL))
            .text_size(px(14.))
            .on_action(cx.listener(|this, _: &super::Close, window, cx| this.close(window, cx)))
            .on_action(cx.listener(|this, _: &super::PrevPage, window, cx| this.step_page(-1, window, cx)))
            .on_action(cx.listener(|this, _: &super::NextPage, window, cx| this.step_page(1, window, cx)))
            .on_action(cx.listener(|this, _: &super::Page1, window, cx| this.show_page(0, window, cx)))
            .on_action(cx.listener(|this, _: &super::Page2, window, cx| this.show_page(1, window, cx)))
            .on_action(cx.listener(|this, _: &super::Page3, window, cx| this.show_page(2, window, cx)))
            .on_action(cx.listener(|this, _: &super::Page4, window, cx| this.show_page(3, window, cx)))
            .on_action(|_: &super::FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &super::FocusPrev, window, cx| window.focus_prev(cx))
            .on_action(cx.listener(|this, _: &finder::Up, _, cx| this.step_font(-1, cx)))
            .on_action(cx.listener(|this, _: &finder::Down, _, cx| this.step_font(1, cx)))
            .on_action(cx.listener(|this, _: &finder::Choose, window, cx| this.choose(window, cx)))
            .on_action(cx.listener(|this, _: &finder::Dismiss, window, cx| this.close(window, cx)))
            .child(self.side(&ui, cx))
            .child(
                div().id("page").role(Role::TabPanel).aria_label(PAGES[self.page]).flex_1().min_w_0().h_full().relative().child(
                    // Its own scroll place per page: another page starts at its top.
                    div().id(("page-scroll", self.page)).size_full().overflow_y_scroll().child(
                        div().w(px(600.)).mx_auto().pt(px(28.)).px(px(4.)).pb(px(36.)).flex().flex_col().children(title).children(body),
                    ),
                ),
            )
            .child(close)
            .children(picker)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fonts_are_found_by_any_part_of_their_name() {
        let all: Vec<SharedString> = ["Inter", "JetBrains Mono", "Fira Mono", "Vazirmatn"].map(SharedString::from).to_vec();
        assert_eq!(fonts_matching(&all, "mono"), ["JetBrains Mono", "Fira Mono"]);
        assert_eq!(fonts_matching(&all, "").len(), 4);
    }
}

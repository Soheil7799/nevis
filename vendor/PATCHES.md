# GPUI, vendored, with the patches loom carries until Zed merges them

**In nevis:** this whole `vendor/` folder was copied unchanged from loom (its
branch `gpui`) at loom commit `5e2c47be5c13cd7f30cfb8479109ed84fe43f4e7`, the last one that
touched `vendor/` (2026-11-26, nevis ticket 01). One patch set serves both apps: re-vendor in
loom first, then copy the folder here again. Below, "loom" reads as "nevis" too: nevis's root
`Cargo.toml` repeats the same three `[patch.crates-io]` entries, and `nevis-gpui` (`app/`) is
the crate that depends on these.

`zed/` holds GPUI's crates from Zed `f98c2c100d217ace3ca99564cfc4573612d43d47` (2026-11-24),
patched. Only these 21 crates, all Apache-2.0 (each `Cargo.toml`'s `license` checked; the text is
`zed/LICENSE-APACHE`; Zed ships no NOTICE file): bench_metrics, collections, gpui, gpui_apple,
gpui_ios, gpui_linux, gpui_macos, gpui_macros, gpui_platform, gpui_shared_string, gpui_util,
gpui_web, gpui_wgpu, gpui_windows, http_client, refineable (with derive_refineable), scheduler,
sum_tree, zlog, ztracing, ztracing_macro. Every other Zed crate is GPL-3.0 and never comes in.

`zed/Cargo.toml` is Zed's root manifest with `members` trimmed to those crates, so their
`workspace = true` entries resolve. `vendor/` is excluded from loom's workspace: the crates build
only as `loom-gpui`'s path dependencies, and loom's root `Cargo.toml` repeats Zed's three
`[patch.crates-io]` entries (cargo ignores a path dependency's own).

`all-patches-f98c2c1.diff` is the whole change on that commit, PRs and local edits together.

## Applied, in this order (diffs in `prs/`)

1. #67098 "gpui: Wrap right-to-left paragraphs in reading order" (`line_layout.rs`, `elements/text.rs`)
2. #64542 "gpui: Keep text decorations aligned across wrapped lines" (`line.rs`)
3. #66696 "gpui: Keep right-to-left text inside its terminal cells" (`line_layout.rs`)
4. #67137 "gpui_wgpu: Keep fallback fonts without a Latin glyph in the fallback chain": only
   `crates/gpui_wgpu/src/cosmic_text_system.rs` (its test-font binaries are for Zed's tests)

Local edits, each marked `// loom:` in the code:
- `trim_prefix` became `strip_prefix` in `gpui_linux/src/linux/platform.rs` and
  `gpui_macros/src/derive_inspector_reflection.rs`. Zed wants Rust 1.100
  (`zed/rust-toolchain.toml`); loom builds with stable, and these two calls are all that needs
  more than 1.99. Drop them once stable is 1.100 everywhere loom is built; no
  `rust-toolchain.toml` for loom until then.
- `gpui/examples/image/black-cat-typing.gif` (4.5 MB) left out: only that example uses it.

nevis-only local edits, marked `// nevis:` (or `# nevis:`), not in loom's copy yet:
- cosmic-text's per-word shaping cache, trimmed (nevis ticket 04). `gpui_wgpu/Cargo.toml` turns
  on cosmic-text's `shape-run-cache` feature (an edit reshapes one word, not the whole
  paragraph: the GPUI typing gate fails without it), and `gpui_wgpu/src/cosmic_text_system.rs`
  `layout_line` calls `shape_run_cache.trim(1)` every 256 lines laid out, so words not shaped in
  the last 256 to 512 layouts are forgotten and the cache stays bounded. Carry it to loom when
  loom re-vendors (loom's typing gains the cache too); drop it if GPUI gets its own trimming.
- Text colours in mixed-direction lines (nevis ticket 08). `gpui/src/text_system/line.rs`
  `paint_line` walked the colour runs once, assuming glyphs come in byte order; in a Persian
  line with an English run (a link's address) the glyphs after it went back in byte order and
  kept the last run's colour. It now starts the walk over when a glyph goes back. GPUI's own
  run backgrounds have the same order problem (and negative widths in right-to-left text):
  nevis draws its backgrounds itself instead. Carry it to loom; upstream it as a PR.
- Files dropped after typing (nevis ticket 20). `gpui/src/window.rs` `dispatch_event` left the
  input modality at keyboard for a file drag (Wayland sends no pointer motion during one), so
  `Hitbox::is_hovered` said no to every hitbox and `on_drop` never ran once a key had been
  pressed. A `FileDrop` event now counts as the pointer's. Checked in a test flow: a drop right
  after typing. Carry it to loom; upstream it as a PR.
- Variable fonts draw the weight asked for (asked for by loom while embedding libnevis).
  `gpui_wgpu/src/cosmic_text_system.rs` loaded every face once at weight 400 and drew its glyphs
  without variation coordinates. fontdb sees a variable file (Onest, wght 100–900) as one face
  of weight 400, so bold, semibold and 650 all drew at 400. Static families (a separate Bold
  file) were fine. Now:
  - a variable face gets one `FontId` per weight asked for (`LoadedFontKey` holds the weight);
  - each loaded font keeps its weight and its normalized wght coordinates (empty for a static
    face);
  - the coordinates are used for metrics, advances and rasterizing; the weight is what shaping
    asks cosmic-text for and what `font_weight_and_style` reports;
  - a glyph shaped in a variable face at another weight (a bold run falling back to a variable
    family) resolves to that weight's `FontId`.

  Italic is unchanged: a face with no italic is still drawn upright. Tested by `libnevis`
  `bidi::leading_digits::a_variable_font_draws_bold`, which fails without the change. Carry it
  to loom; worth an upstream PR, only with the maintainer's OK.
- Wrapping in linear time (approved 2026-11-28). `gpui/src/text_system/line_layout.rs`
  `LineLayout::wrap` (from #67098) filtered every glyph of the line once per row, so wrapping
  was quadratic in a paragraph's length: a 1 MB one-paragraph note took 9 to 11 s to open,
  almost all of it in `shape_text` with a wrap width. Each glyph now gets its row once (a
  binary search over the row starts), and a stable sort by row keeps the drawn order within
  each row (right-to-left reading order depends on it). The output is the same, glyph for glyph.
  `row_starts`, `row_extents` and the paint loops walk the glyphs or rows once already.
  Numbers (release, `NEVIS_BENCH=open`, headless gamescope, 2 runs each): `para-1mb.md` first
  frame 10.7 s / 9.1 s before, 0.75 s / 0.75 s after (shaping 8.7 s / 8.9 s, then 0.52 s);
  `para-300k.md` 0.79 s / 0.78 s, then 0.34 s / 0.38 s. Tested by `libnevis` `bidi::wrapping`:
  English, Persian and mixed-direction paragraphs at four widths and clamped to two rows give
  the digests recorded with the unpatched code; a wrapped Persian paragraph reads from its first
  row; and 160 KB wraps in under 8 times the time of 40 KB (14 times before, 4 after). Carry it
  to loom; fold it into #67098 or upstream it only with the maintainer's OK.
- Painting the rows in view (wave 4 of the gpui-kit pass, 2026-11-29: "fix everything").
  `gpui/src/text_system/line.rs` `paint_line` walked every glyph of a wrapped paragraph each
  frame, culling each one against the content mask only when it came to paint it: scrolling a
  one-paragraph 1 MB note walked the whole megabyte every frame. It now starts at the wrap
  boundary before the first row inside the content mask (less one row, for glyphs reaching
  past their own) and stops at the one after the last; the boundary code it starts on puts the
  origin on its row, and a decoration that comes from rows above starts at the first glyph
  walked (where the old walk resumed it too). With no row height it walks everything, as
  before. What shows is the same, glyph for glyph: `libnevis` `bidi::clipped_paint` digests the
  glyph sprites and underlines meeting their mask (English, Persian and mixed rows, colours,
  underlines, strikes, left and right aligned, five masks), recorded with the unpatched code.
  To read the scene, `gpui/Cargo.toml` gains a `rendered-scene` feature (no dependencies) that
  turns on `Window::rendered_scene` as `bench-support` does; only `libnevis`'s tests use it.
  Numbers: painting three rows of a 14 KB paragraph took 3.6 ms and of a 56 KB one 8.2 ms
  (debug build, fastest of five), and now 0.49 ms and 0.30 ms. Carry it to loom; upstream it
  only with the maintainer's OK.
- Glyphs left to right (kit-gaps-gui, 2026-11-29). `gpui_wgpu/src/cosmic_text_system.rs`
  `layout_line` kept cosmic-text's glyph order, which lists a right-to-left line from its right
  end; a wrapped line's rows were already left to right (`LineLayout::wrap` sorts them), and
  `paint_line`'s decorations, `index_for_x` and `closest_index_for_x` read glyphs left to
  right. So in a Persian line that fits on one row, a link's underline was measured backwards:
  a 1 px stub, or under the wrong words. `layout_line` now sorts the glyphs by x (a stable
  sort, so glyphs on one x keep their order). Tested by `libnevis`
  `bidi::clipped_paint::a_link_in_a_persian_line_is_underlined_alone` (English and Persian
  links in Persian lines, one row and wrapped: every underline lies under the link's glyphs
  only, and each of them has one) and `bidi::wrapping::glyphs_come_left_to_right`; both fail
  without it. Of `bidi::wrapping`'s digests only the two lines that fit (Persian and mixed at
  900 px) changed. Carry it to loom; upstream it only with the maintainer's OK.

- Glyphs left to right, the rest (code review of kit-wave4, 2026-11-29).
  - `gpui_wgpu/src/cosmic_text_system.rs` `layout_line` sorts by where each glyph is drawn
    (`x + x_offset * font_size`, the value of `ShapedGlyph::position.x`), not by its pen
    position: marks (harakat, "مُحَمَّد") offset from their letter came out of order. Tested by
    `bidi::wrapping::glyphs_come_left_to_right` (a harakat line, fails without it) and a
    harakat link in `bidi::clipped_paint::a_link_in_a_persian_line_is_underlined_alone`.
  - `gpui/src/text_system/line.rs` `paint_line_background` walked the background runs once
    forward, so in a one-row right-to-left line (glyphs now going back in byte order) a
    background on one word (folder search's mark) was lost or misplaced. It starts the walk
    over when a glyph goes back, as `paint_line` does. It also takes #64542's alignment fix
    `paint_line` has: a background resumes on the next row where its alignment starts it, and
    the last row ends where its alignment puts it (a right-aligned wrapped Persian line's last
    background was a 3 px stub). Tested by
    `bidi::clipped_paint::a_marked_word_in_a_persian_line_has_the_background_alone` (one row
    and wrapped: the background covers the marked word's glyphs only); fails without it.
  - `gpui/src/text_system/line_layout.rs` `LineLayout::x_for_index` and `font_id_for_index`
    took the first glyph with an index at or after the one asked for, the line's left end in
    right-to-left text; they now take the glyph of the lowest such index among all glyphs
    (the same glyph in byte order). `WrappedLineLayout::position_for_index` gets it through
    `x_for_index`. `LineLayout::split_at` splits each run's glyphs by index instead of
    `partition_point` (which assumes byte order and underflowed a rebased index). Its
    `x_offset` and widths, and so `ShapedLine::split_at`'s, still assume the bytes before the
    split are drawn to the left of the rest: true for left-to-right text only (documented on
    both). Tested by `bidi::wrapping::helpers_find_the_glyph_at_an_index_out_of_byte_order` and
    `split_at_splits_by_index_out_of_byte_order`; both fail without it.

  Carry it to loom; upstream it only with the maintainer's OK.

- Truncating right-to-left text (asked for by loom, 2026-11-29: a Persian sidebar title in a
  `div().min_w_0().truncate()` showed "بررسی مستندات و … رف"). Two causes:
  - The ellipsis between words: cosmic-text's run order inside a right-to-left word (see the
    cosmic-text section below, "Runs inside a right-to-left word"). GPUI's `compute_run_spans`
    gives the "…" its own span in the primary font (Onest has it, Vazirmatn draws the letters),
    so the last word and the ellipsis were two runs of one word, drawn in the wrong order.
  - Cut too early: `gpui/src/text_system/line_wrapper.rs` `should_truncate_line` (End) summed
    each character's width as an isolated glyph in the element's primary font. Persian letters
    join and come from a fallback font, so the sum was far too wide: a 200 px box kept 158 px.
    `truncate_line` now measures End and Start truncation of a line with a right-to-left letter
    (`is_right_to_left`: letters only, so digits or a lone "،" take the old path) shaped, in
    `truncate_line_shaped`:
    - it lays out the kept part plus the affix with the line's font runs and binary-searches
      the grapheme boundaries, the whole line being the last candidate (no separate check);
    - width is assumed to grow with the part kept; a joining form or a lam-alef ligature can
      break that, so it steps back from the cut found until one fits;
    - if not even the affix fits, the line becomes empty (the old path, kept for
      left-to-right text, still gives a lone "…" that overflows);
    - at the end, spaces, ASCII punctuation and "،", "؛", "؟" before the affix are dropped;
    - each cut is remembered in the wrapper's cache (`CharWidthCache::shaped_cuts`, keyed by
      line, width, affix, side and font runs, cleared at 256 entries), so a steady frame
      shapes nothing, and the probes reuse one text and run buffer.

    Every other line (all left-to-right text) is truncated as before. Not done, marked
    `shortcut:` in the code: Middle truncation and `truncate_wrapped_line` with more than one
    line still sum isolated character widths for right-to-left text (they cut too early).

  Tested by `libnevis` `bidi::truncation`, in a headless window of truncating boxes with the
  bundled fonts. Each truncated box must show a grapheme-cut part of the title plus "…" on the
  cut side, drawn inside the box, with one more grapheme not fitting. The cases:
  - Persian titles at several widths, one with Persian and Latin digits inside: the ellipsis
    left of every kept glyph;
  - every width from 30 to 200 px of a title with "،", "؛" and "؟": nothing dropped is kept
    before the ellipsis;
  - a Persian title truncated from the start: the ellipsis at its right;
  - "Fix: بررسی …", a left-to-right paragraph (UAX #9: its first strong letter is Latin), so
    the ellipsis takes the paragraph's direction: at its right;
  - a 5 px box: empty.

  All but the English one fail on the unpatched code. Without the cosmic-text change
  the Persian ones fail, and without "،؛؟" the every-width one does.
  `an_english_title_ends_in_an_ellipsis_at_its_right` pins the left-to-right results (and the
  5 px "…") recorded with the unpatched code. Carry it to loom; upstream only with the
  maintainer's OK.

## cosmic-text 0.19.0, vendored with four local fixes (nevis only)

`cosmic-text/` is cosmic-text 0.19.0 (MIT OR Apache-2.0, both license files kept) as published on
crates.io, copied from the cargo registry with only `src/`, the licenses, README and CHANGELOG;
the `[[test]]`, `[[bench]]` and dev-dependency entries are cut from its `Cargo.toml` because their
files are left out. The root `Cargo.toml` swaps it in with `[patch.crates-io]`.

The fix, marked `// nevis:` in `src/shape.rs` `ShapeLine::layout_spans`: a line laid out without a
start position (GPUI always uses `Wrap::None`, so every line) still treated span 0 as "the span
the line resumes in", at word 0. When span 0 runs against the paragraph direction (the digits of
"286. سلام" or "۲۸۶ سلام", an LTR span opening an RTL line), its range became the empty
`ZERO..ZERO`, so those glyphs were never drawn. Both places now require `start_opt.is_some()`.
Tested by `app/src/bidi.rs` `leading_digits`. A third place, same cause (kit-gaps-gui,
2026-11-29), marked `// nevis:` in `layout_spans`: the walk measured the word at `start` (word
0 of span 0 without a start) as the part of it after the start glyph, which for an incongruent
span is none, so the opening digits counted 0 wide. The line came out that much too narrow,
its glyphs from a negative x: "۴۵؛۳" typed in the go-to-line bar showed as half a digit. It
now measures that word whole when there is no start. Tested by `libnevis`
`bidi::leading_digits::digits_opening_a_right_to_left_line_are_measured` (glyphs from 0 and
inside the width), which fails without it. Not reported upstream (local patch by decision);
drop this folder and the `[patch.crates-io]` line once a cosmic-text release lays out "286 سلام"
with all its glyphs (run those tests against it first). If loom re-vendors GPUI, carry it there too.

Long paragraphs with many spans (asked for 2026-11-28), marked `// nevis:` in
`src/shape.rs`: `ShapeWord::build` (is a plain ASCII word's attrs compatible?) and
`ShapeSpan::build` (any decoration? which decoration spans?) walked every attribute span of the
paragraph, once per word and once per shape span. GPUI gives each font run its own span, so a
one-paragraph note was quadratic: 1 MB took 20 s to open, 300 KB took 2.2 s. All three now ask
the `RangeMap` for `overlapping(range)` only, as `shape_run` already did. The old code skipped
every span that did not overlap, so the results are the same. Tested by `libnevis`
`bidi::many_spans`: a multi-span paragraph (bold across a word, colour, underline, strike, a
Persian run) shapes to the same glyphs and decoration spans as unpatched 0.19.0 (a recorded
digest), and four times the words takes 4.5 times as long (unpatched: 17 times, 24 s in a debug
build). Opening a one-paragraph note in nevis-gpui (`NEVIS_BENCH=open`, headless gamescope, two
runs each): 1 MB from 15.0 to 17.1 s down to 7.7 to 7.8 s, 300 KB from 1.2 s down to 0.66 to
0.70 s. The rest of the 1 MB time is GPUI's wrapping (`gpui/src/text_system/line_layout.rs`
`LineLayout::wrap` walks every glyph once per row), not cosmic-text: laying the same 1 MB out
unwrapped takes 0.34 s. Drop it once a cosmic-text release does the same; worth an upstream PR, only with
the maintainer's OK.

Runs inside a right-to-left word (asked for by loom, 2026-11-29), marked `// nevis:` in
`src/shape.rs` `ShapeWord::build`: a word with spans of different attrs is shaped one run at a
time, and each run's glyphs come in visual order (left to right). The runs were appended in
logical order, so in a right-to-left word a later run landed right of the earlier ones: "مس…"
with the "…" in another font drew the ellipsis between the word and the one before it. In a
right-to-left word each run now goes before the glyphs already shaped (`rotate_right`), with
`Shaping::Advanced` only: `Shaping::Basic` (`shape_skip`) gives glyphs in logical order, which
the line's reversal already handles. Left-to-right words are unchanged. Tested by `libnevis`
`bidi::truncation::a_persian_title_ends_in_an_ellipsis_at_its_left` (see "Truncating
right-to-left text" above), which fails without it. Carry it to loom; upstream only with the
maintainer's OK.

## Not applied (kept in `prs/` for reference)

- #67197: another fix of the same function as #67098; conflicts with it.
- #60115: forces every line to LTR, undoing RTL paragraphs.
- #57239 (closed, unmerged, about 1,000 lines): bidi-aware caret and range mapping; doesn't
  apply. loom does carets itself.
- #57237, #67281: Windows only.

## Re-vendoring

1. Sparse, blob-less clone of the new Zed commit, outside the repo:
   `git clone --filter=blob:none --sparse https://github.com/zed-industries/zed`, then
   `git sparse-checkout set` with `/Cargo.toml /rust-toolchain.toml /LICENSE-APACHE` and
   `crates/<name>` for each crate above (add any new crate GPUI now depends on, after checking
   it is Apache-2.0).
2. For each PR in the order above: drop it if merged upstream; otherwise fetch its current diff
   (`https://github.com/zed-industries/zed/pull/<n>.diff`, into `prs/`) and `git apply --3way`.
   Fix small conflicts by hand; if a PR no longer applies, check its newer revision first.
3. Re-apply the local edits only if still needed. Trim the root `Cargo.toml`'s `members`.
4. Save `git diff HEAD` as `all-patches-<commit>.diff` (delete the old one); update this file.
5. Replace `zed/` with the clone's root files and crates (no `.git`), and check every crate's
   `license` field again.
6. Test: `cargo test -p loom-gpui`, the Persian checks (wrapped Persian paragraphs read from the
   first row, underline and strike follow right-aligned text, a font without Latin glyphs still
   falls back), and the perf gates.
7. One commit: "GPUI: Zed <short commit> (patches #…)".

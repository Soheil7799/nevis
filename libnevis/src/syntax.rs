//! Syntax colours for code files: syntect's grammars (Sublime Text's), coloured from the nevis
//! palette as the GTK app's GtkSourceView scheme does (`src/theme.rs` `scheme_xml`), so every
//! theme, a user's own and System colour code the same way they colour the rest.
//!
//! Highlighting runs off the UI thread, in chunks of a few milliseconds, and only as far as the
//! view needs (`want`): a 1 MB file is parsed down to the lines on screen, not to its end. Each
//! line keeps the parser state it started and ended in; after an edit the parse starts again at
//! the first changed line and stops as soon as a line ends in the state the next line started
//! from. A chunk parsed from text that has changed since is cut at the first changed line.
//! The approach is loom's (`ui/src/code_editor.rs`, background highlighting) made incremental.
//!
//! Markdown keeps nevis's own styling (`markdown.rs`); `.txt` files are plain, as in GTK nevis.

use std::ops::Range;
use std::path::Path;
#[cfg(feature = "syntax")]
use std::sync::{Arc, OnceLock};
#[cfg(feature = "syntax")]
use std::time::{Duration, Instant};

use gpui::{Context, FontStyle, FontWeight, TextRun, UnderlineStyle, px};
#[cfg(feature = "syntax")]
use gpui::{AppContext, Task};
use nevis_core::color::Rgb;
use nevis_core::palettes::Colors;
#[cfg(feature = "syntax")]
use ropey::Rope;
#[cfg(feature = "syntax")]
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

use crate::editor::Editor;
use crate::fonts;
use crate::theme::{Style, hsla};

/// What a piece of code is, as far as its colour goes (GtkSourceView's `def:` styles).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    /// Text with no colour of its own.
    Plain,
    /// A comment.
    Comment,
    /// A string.
    String,
    /// Escapes inside strings, operators, built-ins (`def:special-char`, `def:operator`,
    /// `def:builtin`).
    Special,
    /// A number.
    Number,
    /// A keyword.
    Keyword,
    /// A type.
    Type,
    /// A function's name.
    Function,
    /// A heading.
    Heading,
    /// A link.
    Link,
    /// An added line.
    Added,
    /// A removed line.
    Removed,
    /// A changed line.
    Changed,
}

/// A token's colour, and whether it is bold and italic, in `c`.
pub fn style(token: Token, c: &Colors) -> (Rgb, bool, bool) {
    match token {
        Token::Plain => (c.text, false, false),
        Token::Comment => (c.dim, false, true),
        Token::String => (c.string, false, false),
        Token::Special => (c.special, false, false),
        Token::Number => (c.number, false, false),
        Token::Keyword => (c.keyword, false, false),
        Token::Type => (c.kind, false, false),
        Token::Function => (c.function, false, false),
        Token::Heading => (c.heading, true, false),
        Token::Link => (c.link, false, false),
        Token::Added => (c.added, false, false),
        Token::Removed => (c.removed, false, false),
        Token::Changed => (c.changed, false, false),
    }
}

#[cfg(feature = "syntax")]
/// TextMate scope prefixes and their tokens, the more specific first.
const SCOPES: &[(&str, Token)] = &[
    ("comment", Token::Comment),
    ("constant.character.escape", Token::Special),
    ("constant.character", Token::String),
    ("constant", Token::Number),
    ("string", Token::String),
    ("keyword.operator", Token::Special),
    ("keyword", Token::Keyword),
    // Sublime's grammars put `fn`, `let` and `int`, `u32` all in `storage.type`: keywords.
    ("storage", Token::Keyword),
    ("entity.name.function", Token::Function),
    ("variable.function", Token::Function),
    ("support.function", Token::Function),
    ("entity.name.tag", Token::Keyword),
    ("entity.other.attribute-name", Token::Type),
    ("entity.name", Token::Type),
    ("entity.other.inherited-class", Token::Type),
    ("support.type", Token::Type),
    ("support.class", Token::Type),
    ("support", Token::Special),
    ("variable.language", Token::Special),
    ("markup.heading", Token::Heading),
    ("markup.inserted", Token::Added),
    ("markup.deleted", Token::Removed),
    ("markup.changed", Token::Changed),
    ("markup.underline.link", Token::Link),
    ("meta.diff.range", Token::Number),
    ("meta.diff.header", Token::Number),
];

#[cfg(feature = "syntax")]
/// The token of the innermost scope that has one.
fn token(stack: &[Scope]) -> Token {
    static TABLE: OnceLock<Vec<(Scope, Token)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        SCOPES
            .iter()
            .filter_map(|&(name, token)| Some((Scope::new(name).ok()?, token)))
            .collect()
    });
    stack
        .iter()
        .rev()
        .find_map(|&scope| {
            table
                .iter()
                .find(|(prefix, _)| prefix.is_prefix_of(scope))
                .map(|&(_, token)| token)
        })
        .unwrap_or(Token::Plain)
}

#[cfg(feature = "syntax")]
fn syntaxes() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(two_face::syntax::extra_newlines)
}

#[cfg(feature = "syntax")]
/// Extensions of languages syntect has no grammar for, read as a close one.
const ALIASES: &[(&str, &str)] = &[
    ("mts", "ts"),
    ("cts", "ts"),
    ("jsonc", "json"),
    ("kts", "kt"),
];

#[cfg(feature = "syntax")]
/// The language of a file called `name` that starts with `first_line`: by its whole name
/// (`Makefile`), its extension, or how it starts (`#!/bin/sh`, `<?xml`). None for plain text.
pub fn language(name: &str, first_line: &str) -> Option<&'static SyntaxReference> {
    let set = syntaxes();
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    let ext = ext.as_deref().map(|e| {
        ALIASES
            .iter()
            .find(|(from, _)| *from == e)
            .map_or(e, |(_, to)| to)
    });
    set.find_syntax_by_extension(name)
        .or_else(|| ext.and_then(|e| set.find_syntax_by_extension(e)))
        .or_else(|| set.find_syntax_by_first_line(first_line))
        .filter(|s| s.name != "Plain Text")
}

#[cfg(feature = "syntax")]
/// Whether a file is never coloured: Markdown (styled by nevis itself) and `.txt`.
fn plain_by_name(path: &Path, markdown: bool) -> bool {
    markdown
        || path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("txt") || e.eq_ignore_ascii_case("text"))
}

#[cfg(feature = "syntax")]
/// Where the parser is between two lines.
#[derive(Clone, Debug, PartialEq, Eq)]
struct State {
    parse: ParseState,
    scopes: ScopeStack,
}

#[cfg(feature = "syntax")]
fn same(a: &Arc<State>, b: &Arc<State>) -> bool {
    Arc::ptr_eq(a, b) || a == b
}

#[cfg(feature = "syntax")]
#[derive(Debug)]
struct Line {
    /// The state it was parsed from; `None` once its text changed (its old colours still show).
    start: Option<Arc<State>>,
    end: Arc<State>,
    /// (byte length, token), covering the line as it was parsed.
    tokens: Vec<(usize, Token)>,
}

#[cfg(feature = "syntax")]
enum Language {
    /// Looked up on the first pass, off the UI thread (loading the grammars takes a while).
    Unknown(String),
    None,
    Some(&'static SyntaxReference),
}

#[cfg(feature = "syntax")]
/// One file's colours, line by line.
pub struct Highlights {
    language: Language,
    lines: Vec<Option<Line>>,
    /// Lines before this one are parsed and current.
    valid: usize,
    /// The view needs lines up to this one.
    want: usize,
    /// The first line changed while a chunk was being parsed.
    stale_from: usize,
    /// How many lines the next chunk may parse: few after an edit, which usually changes
    /// only its own line, more on each chunk after.
    chunk_lines: usize,
    task: Option<Task<()>>,
}

#[cfg(feature = "syntax")]
/// Lines longer than this are left plain, the parse state passing over them unchanged.
/// shortcut: a minified file stays mostly plain; parse long lines in pieces if that matters.
const LONGEST: usize = 20_000;
/// How long one chunk of parsing may take before its lines go to the UI (the parse is off the UI
/// thread: this only sets how soon colours show, and how often the UI thread takes them).
#[cfg(feature = "syntax")]
const CHUNK: Duration = Duration::from_millis(25);
#[cfg(feature = "syntax")]
const FIRST_CHUNK: usize = 32;
#[cfg(feature = "syntax")]
/// Lines parsed past the bottom of the view, so a short scroll finds them coloured.
const AHEAD: usize = 200;

#[cfg(feature = "syntax")]
impl Highlights {
    /// Highlighting for the file at `path` (its language from its name), with `line_count` lines.
    pub fn new(path: &Path, line_count: usize, markdown: bool) -> Self {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Highlights {
            language: if plain_by_name(path, markdown) {
                Language::None
            } else {
                Language::Unknown(name)
            },
            lines: std::iter::repeat_with(|| None).take(line_count).collect(),
            valid: 0,
            want: 0,
            stale_from: usize::MAX,
            chunk_lines: FIRST_CHUNK,
            task: None,
        }
    }

    /// Lines `first..=last` became `added + 1` lines.
    pub fn edited(&mut self, first: usize, last: usize, added: usize) {
        if matches!(self.language, Language::None) {
            return;
        }
        let kept = self
            .lines
            .get_mut(first)
            .and_then(Option::take)
            .map(|l| Line { start: None, ..l });
        let last = last.min(self.lines.len().saturating_sub(1));
        self.lines.splice(
            first.min(self.lines.len())..=last,
            std::iter::once(kept).chain(std::iter::repeat_with(|| None).take(added)),
        );
        // Small chunks only for an edit in the parsed part; one past it changes nothing yet.
        if first < self.valid {
            self.chunk_lines = FIRST_CHUNK;
        }
        self.valid = self.valid.min(first);
        self.stale_from = self.stale_from.min(first);
    }

    /// A code file (its lines get tokens), not plain text; also while its language is being
    /// looked up, so spell checking waits for the tokens.
    pub fn is_code(&self) -> bool {
        !matches!(self.language, Language::None)
    }

    /// A code file whose language is known: an untitled file or one with no extension is not
    /// code for smart Enter until the lookup says so.
    pub fn is_known_code(&self) -> bool {
        matches!(self.language, Language::Some(_))
    }

    /// Line `ix`'s tokens, from its last parse (none if it was never parsed, or has no language).
    pub fn tokens(&self, ix: usize) -> Option<&[(usize, Token)]> {
        self.lines.get(ix)?.as_ref().map(|l| l.tokens.as_slice())
    }

    /// The next chunk to parse: its first line, the line it stops before and the state before
    /// it.
    fn next(&mut self) -> Option<(usize, usize, Option<Arc<State>>)> {
        let want = self.want.min(self.lines.len());
        if self.valid >= want {
            return None;
        }
        let start = match self.valid {
            0 => None,
            v => Some(self.lines.get(v - 1)?.as_ref()?.end.clone()),
        };
        self.stale_from = usize::MAX;
        let until = want.min(self.valid.saturating_add(self.chunk_lines));
        self.chunk_lines = self.chunk_lines.saturating_mul(2);
        Some((self.valid, until, start))
    }

    /// Takes a parsed chunk starting at `from`; returns the lines whose colours it changed.
    fn take(&mut self, from: usize, mut parsed: Vec<Line>) -> Range<usize> {
        if from != self.valid {
            return from..from;
        }
        parsed.truncate(self.stale_from.saturating_sub(from));
        let end = (from + parsed.len()).min(self.lines.len());
        for (slot, line) in self.lines[from..end].iter_mut().zip(parsed) {
            *slot = Some(line);
        }
        self.valid = end;
        // Lines after it that start where it ended are current already (an edit that didn't
        // change what follows, or a chunk that caught up with the last parse).
        while let Some(Some(line)) = self.lines.get(self.valid)
            && let Some(start) = &line.start
            && let Some(Some(before)) = self.valid.checked_sub(1).map(|b| &self.lines[b])
            && same(start, &before.end)
        {
            self.valid += 1;
        }
        from..end
    }
}

#[cfg(feature = "syntax")]
/// Parses lines `from..` of `rope` from `start` (the syntax's own start if none) until `until`,
/// or `budget` has passed.
fn parse(
    syntax: &SyntaxReference,
    rope: &Rope,
    from: usize,
    until: usize,
    start: Option<Arc<State>>,
    budget: Duration,
) -> Vec<Line> {
    let set = syntaxes();
    let began = Instant::now();
    let mut state = start.unwrap_or_else(|| {
        Arc::new(State {
            parse: ParseState::new(syntax),
            scopes: ScopeStack::new(),
        })
    });
    let mut out = Vec::new();
    let until = until.min(rope.len_lines());
    let mut text = String::new();
    for ix in from..until {
        text.clear();
        text.extend(rope.line(ix).chunks());
        if !text.ends_with('\n') {
            text.push('\n');
        }
        let len = text.len() - 1;
        let mut next = State::clone(&state);
        let mut tokens = Vec::new();
        let ops = if len > LONGEST {
            Err(())
        } else {
            next.parse.parse_line(&text, set).map_err(drop)
        };
        match ops {
            Ok(ops) => {
                let mut at = 0;
                for (pos, op) in ops {
                    let pos = pos.min(len);
                    if pos > at {
                        tokens.push((pos - at, token(next.scopes.as_slice())));
                        at = pos;
                    }
                    if next.scopes.apply(&op).is_err() {
                        break;
                    }
                }
                if len > at {
                    tokens.push((len - at, token(next.scopes.as_slice())));
                }
            }
            // Unparsed: plain, and the state goes on as it was.
            Err(()) => next = State::clone(&state),
        }
        // Neighbouring lines in the same state share it.
        let end = if next == *state {
            state.clone()
        } else {
            Arc::new(next)
        };
        out.push(Line {
            start: Some(state),
            end: end.clone(),
            tokens: merge(tokens),
        });
        state = end;
        if began.elapsed() >= budget {
            break;
        }
    }
    out
}

#[cfg(feature = "syntax")]
/// Neighbouring tokens of one kind as one.
fn merge(tokens: Vec<(usize, Token)>) -> Vec<(usize, Token)> {
    let mut out: Vec<(usize, Token)> = Vec::with_capacity(tokens.len());
    for (len, token) in tokens {
        match out.last_mut() {
            Some((l, t)) if *t == token => *l += len,
            _ => out.push((len, token)),
        }
    }
    out
}

#[cfg(feature = "syntax")]
impl Editor {
    /// Colours the lines up to `last_shown` (and a little past), in the background; a no-op
    /// while that is done or under way.
    pub fn highlight_to(&mut self, last_shown: usize, cx: &mut Context<Self>) {
        let h = &mut self.syntax;
        h.want = last_shown + AHEAD;
        if matches!(h.language, Language::None) || h.task.is_some() || h.valid >= h.want {
            return;
        }
        h.task = Some(cx.spawn(async move |this, cx| {
            let looked_up = this.update(cx, |editor, _| match &editor.syntax.language {
                Language::Unknown(name) => Some((name.clone(), editor.line_text(0))),
                _ => None,
            });
            if let Ok(Some((name, first))) = looked_up {
                let found = cx
                    .background_spawn(async move { language(&name, &first) })
                    .await;
                let set = this.update(cx, |editor, _| {
                    editor.syntax.language = found.map_or(Language::None, Language::Some);
                });
                if set.is_err() {
                    return;
                }
            }
            loop {
                let job = this.update(cx, |editor, _| {
                    let h = &mut editor.syntax;
                    let Language::Some(syntax) = h.language else {
                        return None;
                    };
                    h.next().map(|(from, until, start)| {
                        (syntax, editor.rope.clone(), from, until, start)
                    })
                });
                let Ok(Some((syntax, rope, from, until, start))) = job else {
                    break;
                };
                let parsed = cx
                    .background_spawn(
                        async move { parse(syntax, &rope, from, until, start, CHUNK) },
                    )
                    .await;
                let applied = this.update(cx, |editor, cx| {
                    let changed = editor.syntax.take(from, parsed);
                    editor.highlighted(changed, cx);
                });
                if applied.is_err() {
                    return;
                }
            }
            this.update(cx, |editor, _| editor.syntax.task = None).ok();
        }));
    }
}

/// Built without the `syntax` feature: every file is plain text, no grammar is loaded.
#[cfg(not(feature = "syntax"))]
pub struct Highlights;

#[cfg(not(feature = "syntax"))]
impl Highlights {
    /// No highlighting, whatever the file.
    pub fn new(_path: &Path, _line_count: usize, _markdown: bool) -> Self {
        Highlights
    }

    /// Nothing to follow.
    pub fn edited(&mut self, _first: usize, _last: usize, _added: usize) {}

    /// Never code: every file is plain text.
    pub fn is_code(&self) -> bool {
        false
    }

    /// Never code.
    pub fn is_known_code(&self) -> bool {
        false
    }

    /// No tokens.
    pub fn tokens(&self, _ix: usize) -> Option<&[(usize, Token)]> {
        None
    }
}

#[cfg(not(feature = "syntax"))]
impl Editor {
    /// Nothing to colour without the `syntax` feature.
    pub fn highlight_to(&mut self, _last_shown: usize, _cx: &mut Context<Self>) {}
}

/// A line's text runs from its tokens, in the code font (Persian in Vazirmatn), the IME's
/// `marked` text underlined. Tokens from before an edit may not fit the text: they are cut at
/// its end and at character boundaries, and the last one runs on to the end.
pub fn runs(
    text: &str,
    tokens: &[(usize, Token)],
    marked: Option<Range<usize>>,
    theme: &Style,
) -> Vec<TextRun> {
    let boundary = |mut at: usize| {
        at = at.min(text.len());
        while !text.is_char_boundary(at) {
            at += 1;
        }
        at
    };
    let mut pieces = Vec::new();
    let mut at = 0;
    for (i, &(len, token)) in tokens.iter().enumerate() {
        let end = if i + 1 == tokens.len() {
            text.len()
        } else {
            boundary(at + len)
        };
        if end > at {
            pieces.push((at..end, token));
            at = end;
        }
    }
    if at < text.len() {
        pieces.push((at..text.len(), Token::Plain));
    }
    let mut out = Vec::new();
    for (range, token) in pieces {
        let (color, bold, italic) = style(token, &theme.colors);
        let color = hsla(color);
        let mut piece_at = range.start;
        for (len, persian) in fonts::by_script(&text[range]) {
            let mut font = fonts::font(
                if persian {
                    fonts::PERSIAN.into()
                } else {
                    theme.mono.clone()
                },
                if bold {
                    FontWeight::BOLD
                } else {
                    FontWeight::NORMAL
                },
            );
            if italic {
                font.style = FontStyle::Italic;
            }
            let end = piece_at + len;
            let mut cuts = vec![piece_at, end];
            if let Some(m) = &marked {
                cuts.extend(
                    [m.start, m.end]
                        .into_iter()
                        .filter(|&c| c > piece_at && c < end),
                );
            }
            cuts.sort_unstable();
            for w in cuts.windows(2) {
                let underlined = marked
                    .as_ref()
                    .is_some_and(|m| w[0] >= m.start && w[1] <= m.end);
                out.push(TextRun {
                    len: w[1] - w[0],
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: underlined.then_some(UnderlineStyle {
                        color: Some(color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    strikethrough: None,
                });
            }
            piece_at = end;
        }
    }
    out.retain(|r| r.len > 0);
    out
}

#[cfg(feature = "syntax")]
#[cfg(test)]
mod tests {
    use super::*;
    use nevis_core::palettes;

    fn highlight(name: &str, code: &str) -> Vec<Vec<(String, Token)>> {
        let syntax = language(name, code.lines().next().unwrap_or("")).expect("a language");
        let rope = Rope::from_str(code);
        let lines = parse(syntax, &rope, 0, usize::MAX, None, Duration::MAX);
        lines
            .iter()
            .enumerate()
            .map(|(ix, line)| {
                let text = rope.line(ix).to_string();
                let mut at = 0;
                line.tokens
                    .iter()
                    .map(|&(len, t)| {
                        at += len;
                        (text[at - len..at].to_owned(), t)
                    })
                    .collect()
            })
            .collect()
    }

    fn token_of(lines: &[Vec<(String, Token)>], word: &str) -> Token {
        lines
            .iter()
            .flatten()
            .find(|(text, _)| text.contains(word))
            .map(|&(_, t)| t)
            .unwrap_or_else(|| panic!("{word} not found in {lines:?}"))
    }

    #[test]
    fn languages_by_name_extension_and_first_line() {
        let name = |n: &str, first: &str| language(n, first).map(|s| s.name.as_str());
        assert_eq!(name("main.rs", ""), Some("Rust"));
        assert_eq!(name("App.PY", ""), Some("Python"));
        assert_eq!(name("Makefile", ""), Some("Makefile"));
        assert_eq!(name("app.ts", ""), Some("TypeScript"));
        assert_eq!(name("view.tsx", ""), Some("TypeScriptReact"));
        assert_eq!(name("Cargo.toml", ""), Some("TOML"));
        assert_eq!(
            name("run", "#!/bin/bash"),
            Some("Bourne Again Shell (bash)")
        );
        assert_eq!(name("notes", "just words"), None);
        assert_eq!(name("list.txt", ""), None);
        assert!(plain_by_name(Path::new("a.md"), true));
        assert!(plain_by_name(Path::new("a.TXT"), false));
        assert!(!plain_by_name(Path::new("a.rs"), false));
    }

    #[test]
    fn rust_and_python_tokens() {
        let rust = highlight(
            "a.rs",
            "// note\nstruct Point;\nfn main() {\n    let s = \"hi\\n\";\n    let n: u32 = 42;\n}\n",
        );
        assert_eq!(token_of(&rust, "// note"), Token::Comment);
        assert_eq!(token_of(&rust, "fn"), Token::Keyword);
        assert_eq!(token_of(&rust, "main"), Token::Function);
        assert_eq!(token_of(&rust, "let"), Token::Keyword);
        assert_eq!(token_of(&rust, "hi"), Token::String);
        assert_eq!(token_of(&rust, "\\n"), Token::Special);
        assert_eq!(token_of(&rust, "42"), Token::Number);
        assert_eq!(token_of(&rust, "Point"), Token::Type);

        let py = highlight(
            "a.py",
            "def f(x):\n    s = \"\"\"doc\n    more\"\"\"\n    return None\n",
        );
        assert_eq!(token_of(&py, "def"), Token::Keyword);
        assert_eq!(token_of(&py, "more"), Token::String, "a string over lines");
        assert_eq!(token_of(&py, "return"), Token::Keyword);
        assert_eq!(token_of(&py, "None"), Token::Number);
    }

    /// Every palette's code colours are its own, as in the GTK app's style scheme.
    #[test]
    fn colours_come_from_the_palette() {
        for palette in palettes::built_in() {
            let c = Colors::from(&palette);
            assert_eq!(style(Token::Comment, &c), (c.dim, false, true));
            assert_eq!(style(Token::Keyword, &c).0, c.keyword);
            assert_eq!(style(Token::String, &c).0, c.string);
            assert_eq!(style(Token::Type, &c).0, c.kind);
            assert_eq!(style(Token::Plain, &c).0, c.text);
        }
    }

    fn highlights(code: &str) -> (Highlights, Rope) {
        let rope = Rope::from_str(code);
        let mut h = Highlights::new(Path::new("a.rs"), rope.len_lines(), false);
        h.language = Language::Some(language("a.rs", "").unwrap());
        h.want = usize::MAX;
        (h, rope)
    }

    fn run(h: &mut Highlights, rope: &Rope) -> usize {
        let Language::Some(syntax) = h.language else {
            unreachable!()
        };
        let mut parsed = 0;
        while let Some((from, until, start)) = h.next() {
            let lines = parse(syntax, rope, from, until, start, Duration::MAX);
            parsed += lines.len();
            h.take(from, lines);
        }
        parsed
    }

    /// The tokens of every line, as a parse from scratch gives them.
    fn fresh(rope: &Rope) -> Vec<Vec<(usize, Token)>> {
        let (mut h, _) = highlights(&rope.to_string());
        run(&mut h, rope);
        (0..rope.len_lines())
            .map(|ix| h.tokens(ix).unwrap().to_vec())
            .collect()
    }

    fn current(h: &Highlights) -> Vec<Vec<(usize, Token)>> {
        (0..h.lines.len())
            .map(|ix| h.tokens(ix).unwrap().to_vec())
            .collect()
    }

    #[test]
    fn an_edit_reparses_only_until_the_state_matches() {
        let code = "fn a() {}\n".repeat(200);
        let (mut h, mut rope) = highlights(&code);
        assert_eq!(run(&mut h, &rope), 201);

        // A word typed on line 10: one short chunk, not the rest of the file.
        rope.insert(rope.line_to_char(10), "x");
        h.edited(10, 10, 0);
        assert!(run(&mut h, &rope) <= FIRST_CHUNK);
        assert_eq!(current(&h), fresh(&rope));

        // A comment opened on line 20 colours everything after it, closed on line 30 again
        // it stops there.
        rope.insert(rope.line_to_char(20), "/*");
        h.edited(20, 20, 0);
        assert_eq!(run(&mut h, &rope), 181);
        assert_eq!(h.tokens(150).unwrap(), [(9, Token::Comment)]);
        rope.insert(rope.line_to_char(30), "*/");
        h.edited(30, 30, 0);
        run(&mut h, &rope);
        assert_ne!(h.tokens(150).unwrap(), [(9, Token::Comment)]);
        assert_eq!(current(&h), fresh(&rope));
        rope.remove(rope.line_to_char(20)..rope.line_to_char(20) + 2);
        h.edited(20, 20, 0);
        assert!(run(&mut h, &rope) <= FIRST_CHUNK);
        assert_eq!(current(&h), fresh(&rope));

        // Two new lines: the lines after them keep their colours.
        rope.insert(rope.line_to_char(5), "let\nlet\n");
        h.edited(5, 5, 2);
        assert_eq!(h.lines.len(), rope.len_lines());
        assert!(run(&mut h, &rope) <= FIRST_CHUNK);
        assert_eq!(current(&h), fresh(&rope));
    }

    #[test]
    fn a_chunk_from_older_text_is_cut_at_the_change() {
        let (mut h, rope) = highlights(&"let x = 1;\n".repeat(20));
        let Language::Some(syntax) = h.language else {
            unreachable!()
        };
        let (from, until, start) = h.next().unwrap();
        let lines = parse(syntax, &rope, from, until, start, Duration::MAX);
        // Typed on line 5 while the chunk was parsed.
        h.edited(5, 5, 0);
        assert_eq!(h.take(from, lines), 0..5);
        assert_eq!(h.valid, 5);
    }

    #[test]
    fn stale_tokens_fit_the_new_text() {
        // Adwaita's dark palette: what nevis's theme is with no settings and no GTK colours.
        let theme = Style::default();
        // Tokens of "ab": a two-byte Persian letter now sits where the cut was.
        let runs = runs(
            "aسb",
            &[(1, Token::Keyword), (1, Token::Plain)],
            None,
            &theme,
        );
        assert_eq!(runs.iter().map(|r| r.len).sum::<usize>(), "aسb".len());
        assert!(runs.iter().all(|r| r.len > 0));
        assert!(runs.len() >= 2);
    }
}

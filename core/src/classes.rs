//! Mermaid class diagrams (```` ```mermaid ```` blocks starting with `classDiagram`): read
//! (classes with their attributes and methods, the relations between them, notes, namespaces),
//! laid out as a flowchart is, and drawn as UML draws them.

use crate::flowchart::{Direction, End, Line};

/// A class: its name, what is shown for it, and its members.
#[derive(Debug, PartialEq)]
pub struct Class {
    /// Its name as relations and members name it (`Box~T~` is `Box`).
    pub name: String,
    /// What is shown for its name (`Box~T~` is `Box<T>`).
    pub label: String,
    /// `<<interface>>` and the like, shown over its name.
    pub annotation: Option<String>,
    /// Its attributes, as written (`+String name`).
    pub attributes: Vec<String>,
    /// Its methods, as written (`+makeSound() void`): the members with brackets.
    pub methods: Vec<String>,
}

/// A relation between two classes: its line, what each end has, its label and counts.
#[derive(Debug, PartialEq)]
pub struct Relation {
    /// The class (index) at the left end, as written.
    pub from: usize,
    /// The class (index) at the right end.
    pub to: usize,
    /// Solid (`--`), or dotted (`..`).
    pub line: Line,
    /// What the left end has: an arrow, a triangle (inheritance), a diamond (composition), a
    /// hollow one (aggregation) or nothing.
    pub tail: End,
    /// What the right end has.
    pub head: End,
    /// Its text, after the `:`; empty when it has none.
    pub label: String,
    /// How many at the left end (`"1"`, `"many"`); empty when not given.
    pub tail_count: String,
    /// How many at the right end; empty when not given.
    pub head_count: String,
}

/// A class diagram: its classes, and the relations, notes and namespaces round them.
#[derive(Debug, PartialEq)]
pub struct Diagram {
    /// Which way the relations run (`direction`).
    pub direction: Direction,
    /// The classes, in the order they are first named.
    pub classes: Vec<Class>,
    /// The relations, in the order written.
    pub relations: Vec<Relation>,
    /// Notes: about a class (index), or about the diagram.
    pub notes: Vec<(Option<usize>, String)>,
    /// Namespaces: a box round their classes (indices), outer ones first.
    pub namespaces: Vec<(String, Vec<usize>)>,
}

/// The class diagram in a Mermaid block, or nothing when it is another kind of diagram.
pub fn parse(source: &str) -> Option<Diagram> {
    let lines: Vec<&str> = source.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with("%%")).collect();
    if !matches!(lines.first()?.split_whitespace().next()?, "classDiagram" | "classDiagram-v2") {
        return None;
    }
    let mut diagram = Diagram { direction: Direction::Down, classes: Vec::new(), relations: Vec::new(), notes: Vec::new(), namespaces: Vec::new() };
    // The class whose `{ … }` is being read, and the namespaces open.
    let mut body: Option<usize> = None;
    let mut open: Vec<usize> = Vec::new();
    for &line in &lines[1..] {
        if let Some(class) = body {
            if line == "}" {
                body = None;
            } else {
                diagram.member(class, line);
            }
            continue;
        }
        let (word, rest) = line.split_once(char::is_whitespace).map_or((line, ""), |(word, rest)| (word, rest.trim()));
        match word {
            "direction" => {
                diagram.direction = match rest {
                    "LR" => Direction::Right,
                    "RL" => Direction::Left,
                    "BT" => Direction::Up,
                    _ => Direction::Down,
                };
            }
            "class" => {
                let class = diagram.class(rest.trim_end_matches('{').trim(), &open);
                // Declared in a namespace, it is in it, even if a relation named it before.
                if !diagram.namespaces.iter().any(|(_, members)| members.contains(&class)) {
                    for &space in &open {
                        diagram.namespaces[space].1.push(class);
                    }
                }
                if rest.ends_with('{') {
                    body = Some(class);
                }
            }
            "namespace" => {
                diagram.namespaces.push((rest.trim_end_matches('{').trim().to_owned(), Vec::new()));
                open.push(diagram.namespaces.len() - 1);
            }
            "}" => {
                open.pop();
            }
            "note" => match rest.strip_prefix("for ") {
                Some(about) => {
                    let (name, text) = about.split_once(char::is_whitespace).unwrap_or((about, ""));
                    let class = diagram.class(name, &open);
                    diagram.notes.push((Some(class), unquote(text)));
                }
                None => diagram.notes.push((None, unquote(rest))),
            },
            "style" | "classDef" | "cssClass" | "link" | "click" | "callback" | "title" | "accTitle" | "accDescr" => {}
            // `<<interface>> Name`.
            _ if line.starts_with("<<") => {
                if let Some((annotation, name)) = line[2..].split_once(">>") {
                    let class = diagram.class(name.trim(), &open);
                    diagram.classes[class].annotation = Some(annotation.trim().to_owned());
                }
            }
            _ => {
                if !diagram.relation(line, &open)
                    && let Some((name, member)) = line.split_once(':')
                {
                    let class = diagram.class(name.trim(), &open);
                    diagram.member(class, member.trim());
                }
            }
        }
    }
    Some(diagram)
}

/// Text without the quotes round it, `<br>` breaking a line.
fn unquote(text: &str) -> String {
    crate::flowchart::label(text)
}

impl Diagram {
    /// The class `text` names (`Name`, `Name~T~`, `Name["Label"]`, `Name:::style`): one named
    /// already, or a new one, in the namespaces `open`.
    fn class(&mut self, text: &str, open: &[usize]) -> usize {
        let text = text.split(":::").next().unwrap_or(text).trim();
        let (name, label) = match text.split_once('[') {
            Some((name, label)) => (name.trim(), Some(unquote(label.trim_end_matches(']')))),
            None => (text, None),
        };
        let (name, label) = match name.split_once('~') {
            Some((base, generic)) => (base.trim(), label.unwrap_or_else(|| format!("{}<{}>", base.trim(), generic.trim_end_matches('~')))),
            None => (name, label.unwrap_or_else(|| name.to_owned())),
        };
        if let Some(index) = self.classes.iter().position(|class| class.name == name) {
            return index;
        }
        self.classes.push(Class { name: name.to_owned(), label, annotation: None, attributes: Vec::new(), methods: Vec::new() });
        let index = self.classes.len() - 1;
        for &space in open {
            self.namespaces[space].1.push(index);
        }
        index
    }

    /// A line of a class's body: `<<annotation>>`, a method (it has brackets) or an attribute.
    fn member(&mut self, class: usize, text: &str) {
        let class = &mut self.classes[class];
        if let Some(annotation) = text.strip_prefix("<<").and_then(|text| text.strip_suffix(">>")) {
            class.annotation = Some(annotation.trim().to_owned());
        } else if text.contains('(') {
            class.methods.push(text.to_owned());
        } else if !text.is_empty() {
            class.attributes.push(text.to_owned());
        }
    }

    /// `A "1" *-- "many" B : label`, with any of UML's ends: whether `line` is one.
    fn relation(&mut self, line: &str, open: &[usize]) -> bool {
        let (link, label) = match line.split_once(':') {
            Some((link, label)) => (link, unquote(label)),
            None => (line, String::new()),
        };
        let words = tokens(link);
        let Some(at) = words.iter().position(|word| word.contains("--") || word.contains("..")) else { return false };
        let named = |words: &[String]| words.iter().find(|word| !word.starts_with('"')).cloned();
        let counted = |words: &[String]| words.iter().find(|word| word.starts_with('"')).map(|word| unquote(word)).unwrap_or_default();
        let (Some(left), Some(right)) = (named(&words[..at]), named(&words[at + 1..])) else { return false };
        let arrow = &words[at];
        let (line, middle) = if arrow.contains("..") { (Line::Dotted, "..") } else { (Line::Solid, "--") };
        let Some((tail, head)) = arrow.split_once(middle) else { return false };
        let end = |mark: &str| match mark.trim_matches(['-', '.']) {
            "<|" | "|>" => End::Triangle,
            "*" => End::Diamond,
            "o" => End::HollowDiamond,
            "<" | ">" => End::Arrow,
            _ => End::Plain,
        };
        let (from, to) = (self.class(&left, open), self.class(&right, open));
        let (tail_count, head_count) = (counted(&words[..at]), counted(&words[at + 1..]));
        self.relations.push(Relation { from, to, line, tail: end(tail), head: end(head), label, tail_count, head_count });
        true
    }
}

/// `text`'s words, a quoted one whole.
fn tokens(text: &str) -> Vec<String> {
    let (mut words, mut word, mut quoted) = (Vec::new(), String::new(), false);
    for c in text.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                word.push(c);
            }
            c if c.is_whitespace() && !quoted => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            c => word.push(c),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}
#[cfg(test)]
mod tests {
    use super::*;

    fn class(name: &str, label: &str, annotation: Option<&str>, attributes: &[&str], methods: &[&str]) -> Class {
        let owned = |list: &[&str]| list.iter().map(|item| item.to_string()).collect();
        Class { name: name.to_owned(), label: label.to_owned(), annotation: annotation.map(str::to_owned), attributes: owned(attributes), methods: owned(methods) }
    }

    #[test]
    fn the_first_line_says_class_diagram() {
        assert!(parse("graph TD\nA-->B").is_none());
        assert!(parse("classDiagram").is_some());
    }

    #[test]
    fn classes_with_members_annotations_and_generics() {
        let source = "classDiagram\nclass Animal {\n  <<interface>>\n  +String name\n  +makeSound() void\n}\nclass Box~T~\nDuck : +swim()\nDuck : +String beak\n<<abstract>> Duck";
        let diagram = parse(source).unwrap();
        assert_eq!(
            diagram.classes,
            vec![
                class("Animal", "Animal", Some("interface"), &["+String name"], &["+makeSound() void"]),
                class("Box", "Box<T>", None, &[], &[]),
                class("Duck", "Duck", Some("abstract"), &["+String beak"], &["+swim()"]),
            ]
        );
    }

    #[test]
    fn relations_carry_their_ends_line_counts_and_label() {
        let source = "classDiagram\nAnimal <|-- Duck\nAnimal \"1\" *-- \"many\" Leg : has\nFoo ..> Bar : uses\nFoo --o Baz\nFoo ..|> Iface\nA -- B";
        let diagram = parse(source).unwrap();
        let names: Vec<&str> = diagram.classes.iter().map(|class| class.name.as_str()).collect();
        assert_eq!(names, ["Animal", "Duck", "Leg", "Foo", "Bar", "Baz", "Iface", "A", "B"]);
        let ends: Vec<(usize, usize, Line, End, End, &str)> =
            diagram.relations.iter().map(|r| (r.from, r.to, r.line, r.tail, r.head, r.label.as_str())).collect();
        assert_eq!(
            ends,
            vec![
                (0, 1, Line::Solid, End::Triangle, End::Plain, ""),
                (0, 2, Line::Solid, End::Diamond, End::Plain, "has"),
                (3, 4, Line::Dotted, End::Plain, End::Arrow, "uses"),
                (3, 5, Line::Solid, End::Plain, End::HollowDiamond, ""),
                (3, 6, Line::Dotted, End::Plain, End::Triangle, ""),
                (7, 8, Line::Solid, End::Plain, End::Plain, ""),
            ]
        );
        assert_eq!((diagram.relations[1].tail_count.as_str(), diagram.relations[1].head_count.as_str()), ("1", "many"));
    }

    #[test]
    fn notes_namespaces_and_direction() {
        let source = "classDiagram\ndirection LR\nTriangle --> Square\nnamespace Shapes {\n  class Square\n  class Circle\n}\nnote for Square \"has corners\"\nnote \"a general note\"";
        let diagram = parse(source).unwrap();
        assert_eq!(diagram.direction, Direction::Right);
        // Square was named by a relation before; declared in the namespace, it is in it.
        assert_eq!(diagram.namespaces, vec![("Shapes".to_owned(), vec![1, 2])]);
        assert_eq!(diagram.notes, vec![(Some(1), "has corners".to_owned()), (None, "a general note".to_owned())]);
    }
}

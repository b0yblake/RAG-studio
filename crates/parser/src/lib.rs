//! Symbols of TypeScript, TSX and JavaScript source (L11-T03, K02).
//!
//! [`outline`] names the declarations a person would look for (functions,
//! classes and their members, interfaces, types, enums, namespaces, and
//! variables that hold any of those) and the lines each one covers, with
//! the comments and decorators written right above it. It says where a
//! symbol is; it never rewrites or judges the code, and what is declared
//! inside a function stays part of that function.
//!
//! The text comes from other people's files, and the C parser underneath
//! can be made to recurse as deep as the text is nested, or to use minutes
//! and gigabytes over a few kilobytes. It therefore runs on a thread of its
//! own, with a stack for the deepest nesting a document can hold, and stops
//! once it asked for many times the memory real code needs. That depends on
//! the text alone, so the same text always has the same outline. Text that
//! does not make it has none; the caller handles it as plain lines.

mod spent;

use std::ops::ControlFlow;

use tree_sitter::{Node, ParseOptions, Parser};

/// Members of members, namespaces in namespaces: deeper ones belong to the
/// symbol around them.
const MAX_DEPTH: usize = 6;

/// Longest name kept; a computed or quoted key may be any text.
const MAX_NAME_CHARS: usize = 120;

/// Wrappers around a value (`((x) as T)`, `memo(wrap(…))`) looked through.
const MAX_WRAPS: usize = 8;

/// Longer texts have no outline: the stack below is measured for this.
const MAX_BYTES: usize = 512 * 1024;

/// `{a:` over and over takes between 16 and 64 MB at [`MAX_BYTES`]. This is
/// address space; memory is only used as deep as a text really goes.
const STACK_BYTES: usize = 128 << 20;

/// Real files of up to half a megabyte make the parser ask for 16 MB at most,
/// and one made of nothing but comparisons for less than this; text made to
/// confuse it asks for as much as it is allowed.
const MAX_ASKED: usize = 128 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    TypeScript,
    Tsx,
    JavaScript,
}

impl Language {
    /// By the extension of `path`; `None` for anything but these three.
    pub fn of(path: &str) -> Option<Self> {
        let name = path.rsplit('/').next().unwrap_or_default();
        let (_, extension) = name.rsplit_once('.')?;
        match extension.to_ascii_lowercase().as_str() {
            "ts" | "mts" | "cts" => Some(Self::TypeScript),
            "tsx" => Some(Self::Tsx),
            "js" | "jsx" | "mjs" | "cjs" => Some(Self::JavaScript),
            _ => None,
        }
    }

    fn grammar(self) -> tree_sitter::Language {
        match self {
            Self::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Self::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Self::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    /// The symbol this one is a member of, as an index into the outline.
    pub parent: Option<usize>,
    /// First and last line, from 0, both included, with the comments and
    /// decorators right above.
    pub first: usize,
    pub last: usize,
}

/// The symbols of `text` in the order they start, each after its parent.
/// Lines are those of `\n`; `None` when the text cannot be parsed.
pub fn outline(language: Language, text: &str) -> Option<Vec<Symbol>> {
    outline_within(language, text, MAX_ASKED)
}

fn outline_within(language: Language, text: &str, max_asked: usize) -> Option<Vec<Symbol>> {
    if text.len() > MAX_BYTES {
        return None;
    }
    spent::install();
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("outline".into())
            .stack_size(STACK_BYTES)
            .spawn_scoped(scope, || parse(language, text, max_asked))
            .ok()?
            .join()
            .ok()?
    })
}

fn parse(language: Language, text: &str, max_asked: usize) -> Option<Vec<Symbol>> {
    // A thread of its own: what it asked for is what this parse did.
    let mut parser = Parser::new();
    parser.set_language(&language.grammar()).ok()?;
    let bytes = text.as_bytes();
    let mut watch = |_: &tree_sitter::ParseState| {
        if spent::bytes() > max_asked {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let options = ParseOptions::new().progress_callback(&mut watch);
    let tree = parser.parse_with_options(
        &mut |at, _| bytes.get(at..).unwrap_or_default(),
        None,
        Some(options),
    )?;
    let mut found = Outline {
        text,
        symbols: Vec::new(),
    };
    found.members(tree.root_node(), None, 0);
    Some(found.symbols)
}

struct Outline<'t> {
    text: &'t str,
    symbols: Vec<Symbol>,
}

/// What a declaration contributes: its name and the node whose children are
/// its members, if it can have any.
struct Declared<'t> {
    name: String,
    body: Option<Node<'t>>,
}

impl Outline<'_> {
    /// Adds what `node`, a list of statements or members, declares.
    fn members(&mut self, node: Node<'_>, parent: Option<usize>, depth: usize) {
        if depth >= MAX_DEPTH {
            return;
        }
        let mut cursor = node.walk();
        // Comments and decorators waiting for the declaration below them.
        let mut above: Option<(usize, usize)> = None;
        let mut before = node.start_position().row;
        for (at, child) in node.children(&mut cursor).enumerate() {
            let (first, last) = rows(child);
            if matches!(child.kind(), "comment" | "decorator") {
                // One at the end of a line of code belongs to that line.
                if above.is_none() && first == before && at > 0 {
                    before = last;
                    continue;
                }
                above = match above {
                    Some((start, end)) if first <= end + 1 => Some((start, last)),
                    _ => Some((first, last)),
                };
                before = last;
                continue;
            }
            before = last;
            if !child.is_named() {
                // `;` and `,` between members.
                above = None;
                continue;
            }
            let start = match above.take() {
                Some((start, end)) if first <= end + 1 => start,
                _ => first,
            };
            let declared = self.declared(child, parent.is_none());
            // Several declarations in one statement (`const a = 1, b = 2`)
            // share its lines: the first names it.
            let Some(Declared { name, body }) = declared else {
                continue;
            };
            let index = self.add(name, parent, start, last);
            if let Some(body) = body {
                self.members(body, Some(index), depth + 1);
            }
        }
    }

    /// Adds a symbol, or widens the one just before when it is the same
    /// name again: overloads, or a getter and its setter.
    fn add(&mut self, name: String, parent: Option<usize>, first: usize, last: usize) -> usize {
        let same = self
            .symbols
            .iter()
            .rposition(|symbol| symbol.parent == parent)
            .filter(|&at| {
                let known = &self.symbols[at];
                known.name == name && !self.symbols.iter().any(|s| s.parent == Some(at))
            });
        if let Some(at) = same {
            self.symbols[at].last = last;
            return at;
        }
        self.symbols.push(Symbol {
            name,
            parent,
            first,
            last,
        });
        self.symbols.len() - 1
    }

    fn declared<'n>(&self, node: Node<'n>, top: bool) -> Option<Declared<'n>> {
        let named = |body: Option<Node<'n>>| {
            Some(Declared {
                name: self.name(node.child_by_field_name("name")?)?,
                body,
            })
        };
        match node.kind() {
            "function_declaration"
            | "generator_function_declaration"
            | "function_signature"
            | "interface_declaration"
            | "type_alias_declaration"
            | "enum_declaration"
            | "method_definition"
            | "method_signature"
            | "abstract_method_signature" => named(None),
            "class_declaration"
            | "abstract_class_declaration"
            | "class"
            | "internal_module"
            | "module" => named(node.child_by_field_name("body")),
            // `namespace A {}` alone on a line, `declare …`.
            "expression_statement" | "ambient_declaration" => {
                let mut cursor = node.walk();
                node.named_children(&mut cursor)
                    .filter(|inner| {
                        node.kind() == "ambient_declaration" || inner.kind() == "internal_module"
                    })
                    .find_map(|inner| self.declared(inner, top))
            }
            "export_statement" => {
                let inner = node
                    .child_by_field_name("declaration")
                    .or_else(|| node.child_by_field_name("value"))?;
                // `export default function () {}` has no name of its own.
                self.declared(inner, top).or_else(|| {
                    let body = value_body(inner, 0)?;
                    Some(Declared {
                        name: "default".to_owned(),
                        body: body.members(),
                    })
                })
            }
            // A field that holds a function is a method by another spelling.
            "public_field_definition" | "field_definition" => {
                let value = value_body(node.child_by_field_name("value")?, 0)?;
                let name = node
                    .child_by_field_name("name")
                    .or_else(|| node.child_by_field_name("property"))?;
                Some(Declared {
                    name: self.name(name)?,
                    body: value.members(),
                })
            }
            "pair" => {
                let value = value_body(node.child_by_field_name("value")?, 0)?;
                Some(Declared {
                    name: self.name(node.child_by_field_name("key")?)?,
                    body: value.members(),
                })
            }
            "lexical_declaration" | "variable_declaration" => {
                let mut cursor = node.walk();
                let first = node
                    .named_children(&mut cursor)
                    .find(|inner| inner.kind() == "variable_declarator")?;
                let name = first.child_by_field_name("name")?;
                if name.kind() != "identifier" {
                    return None;
                }
                let value = first
                    .child_by_field_name("value")
                    .and_then(|value| value_body(value, 0));
                // A plain constant is worth its own name only when it is
                // longer than its line.
                let (start, end) = rows(node);
                if value.is_none() && (!top || start == end) {
                    return None;
                }
                Some(Declared {
                    name: self.name(name)?,
                    body: value.and_then(Value::members),
                })
            }
            _ => None,
        }
    }

    /// The text of a name on one line: quotes and brackets of a key are
    /// part of how it is written, not of the name.
    fn name(&self, node: Node<'_>) -> Option<String> {
        let raw = self.text.get(node.byte_range())?;
        let bare = match node.kind() {
            "string" => raw.trim_matches(['"', '\'']),
            _ => raw,
        };
        let name: String = bare.split_whitespace().collect::<Vec<_>>().join(" ");
        (!name.is_empty() && name.chars().count() <= MAX_NAME_CHARS).then_some(name)
    }
}

/// A value that makes its name worth finding.
enum Value<'t> {
    Function,
    /// A class or an object: its members are symbols too.
    Members(Node<'t>),
}

impl<'t> Value<'t> {
    fn members(self) -> Option<Node<'t>> {
        match self {
            Self::Function => None,
            Self::Members(node) => Some(node),
        }
    }
}

fn value_body(value: Node<'_>, wraps: usize) -> Option<Value<'_>> {
    if wraps > MAX_WRAPS {
        return None;
    }
    match value.kind() {
        "arrow_function" | "function_expression" | "generator_function" => Some(Value::Function),
        "class" => value.child_by_field_name("body").map(Value::Members),
        "object" => Some(Value::Members(value)),
        // `{…} as const`, `(…)`, `{…} satisfies T`.
        "as_expression" | "satisfies_expression" | "parenthesized_expression" => {
            value_body(value.named_child(0)?, wraps + 1)
        }
        // `memo(() => …)`, `forwardRef(function …)`.
        "call_expression" => {
            let arguments = value.child_by_field_name("arguments")?;
            let first = arguments.named_child(0)?;
            matches!(value_body(first, wraps + 1)?, Value::Function).then_some(Value::Function)
        }
        _ => None,
    }
}

/// First and last row; a node that ends at the start of a row does not
/// cover that row.
fn rows(node: Node<'_>) -> (usize, usize) {
    let (start, end) = (node.start_position(), node.end_position());
    let last = if end.column == 0 && end.row > start.row {
        end.row - 1
    } else {
        end.row
    };
    (start.row, last)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Class > method first-last`, lines from 1.
    fn listed(language: Language, text: &str) -> Vec<String> {
        let symbols = outline(language, text).expect("outline");
        symbols
            .iter()
            .map(|symbol| {
                let mut path = symbol.name.clone();
                let mut parent = symbol.parent;
                while let Some(at) = parent {
                    path = format!("{} > {path}", symbols[at].name);
                    parent = symbols[at].parent;
                }
                format!("{path} {}-{}", symbol.first + 1, symbol.last + 1)
            })
            .collect()
    }

    #[test]
    fn every_kind_of_code_the_hub_takes_has_a_language() {
        for extension in rag_core::paths::CODE_EXTENSIONS {
            assert!(Language::of(&format!("a.{extension}")).is_some());
        }
    }

    #[test]
    fn languages_come_from_the_extension_only() {
        for (path, language) in [
            ("src/a.ts", Some(Language::TypeScript)),
            ("a.d.ts", Some(Language::TypeScript)),
            ("A.MTS", Some(Language::TypeScript)),
            ("src/V.tsx", Some(Language::Tsx)),
            ("a.cjs", Some(Language::JavaScript)),
            ("a.jsx", Some(Language::JavaScript)),
            ("a.md", None),
            ("ts", None),
            ("a.ts/readme", None),
        ] {
            assert_eq!(Language::of(path), language, "{path}");
        }
    }

    #[test]
    fn declarations_have_their_members_comments_and_decorators() {
        let text = "\
import { x } from './x';
const LIMIT = 3;

/** Pays. */
// Twice.
@Injectable()
export class PaymentService {
  private n = 1; // counter

  constructor(private readonly db: Db) {}

  /** Closes the day. */
  @Log()
  async close(day: string): Promise<void> {
    const helper = () => day;
    function inner() {}
    helper();
  }

  open = async () => {
    return 1;
  };

  get total() { return 1; }
  set total(v) {}
}

export interface Rate {
  day: string;
}
export type Id = string;
export enum State { On, Off }
abstract class Base {
  abstract run(): void;
}
";
        assert_eq!(
            listed(Language::TypeScript, text),
            [
                "PaymentService 4-24",
                "PaymentService > constructor 10-10",
                "PaymentService > close 12-18",
                "PaymentService > open 20-22",
                "PaymentService > total 24-25",
                "Rate 28-30",
                "Id 31-31",
                "State 32-32",
                "Base 33-35",
                "Base > run 34-34",
            ]
            .map(|line| line.replace("PaymentService 4-24", "PaymentService 4-26"))
        );
    }

    #[test]
    fn variables_that_hold_code_are_symbols_and_plain_ones_are_not() {
        let text = "\
const a = 1, b = 2;
export const add = (x: number, y: number) => x + y;
const View = memo(function View() {
  return <div onClick={() => 1}>x</div>;
});
export const api = {
  retries: 3,
  get() { return 1; },
  'close-day': async () => 2,
  nested: { deep() {} },
} as const;
const table = [
  1,
];
const { p, q } = api;
let later;
export default function () {
  return 1;
}
";
        assert_eq!(
            listed(Language::Tsx, text),
            [
                "add 2-2",
                "View 3-5",
                "api 6-11",
                "api > get 8-8",
                "api > close-day 9-9",
                "api > nested 10-10",
                "api > nested > deep 10-10",
                "table 12-14",
                "default 17-19",
            ]
        );
    }

    #[test]
    fn overloads_are_one_symbol_and_namespaces_hold_theirs() {
        let text = "\
export function pick(a: string): string;
export function pick(a: number): number;
export function pick(a: unknown) {
  return a;
}
namespace Pay {
  export function close() {}
}
declare module 'pay' {
  export function close(): void;
}
declare function outside(): void;
";
        assert_eq!(
            listed(Language::TypeScript, text),
            [
                "pick 1-5",
                "Pay 6-8",
                "Pay > close 7-7",
                "pay 9-11",
                "pay > close 10-10",
                "outside 12-12",
            ]
        );
    }

    #[test]
    fn javascript_and_commonjs() {
        let text = "\
'use strict';
class Store {
  #secret = 1;
  static load() {}
  close = () => {};
}
function* walk() {}
module.exports = { Store };
var old = function () {};
";
        assert_eq!(
            listed(Language::JavaScript, text),
            [
                "Store 2-6",
                "Store > load 4-4",
                "Store > close 5-5",
                "walk 7-7",
                "old 9-9",
            ]
        );
    }

    #[test]
    fn a_comment_goes_with_what_is_right_below_it() {
        let text = "\
// About the file.

// About a.
function a() {} // still a
// About b.
function b() {}
";
        assert_eq!(
            listed(Language::TypeScript, text),
            ["a 3-4", "b 5-6"],
            "a blank line or a finished line ends a comment's reach"
        );
    }

    #[test]
    fn broken_code_keeps_what_can_be_read_and_never_panics() {
        let whole = "function good() {\n  return 1;\n}\nclass A {\n  m() {}\n}\n";
        assert!(
            listed(Language::TypeScript, &format!("{whole}function bad( {{\n"))
                .contains(&"good 1-3".to_owned())
        );
        for cut in 0..whole.len() {
            let _ = outline(Language::TypeScript, &whole[..cut]);
            let _ = outline(Language::Tsx, &whole[cut..]);
        }
        for odd in ["", "\n", "\u{0}", "đối soát €😀", "{{{{", "`${`${"] {
            for language in [Language::TypeScript, Language::Tsx, Language::JavaScript] {
                let _ = outline(language, odd);
            }
        }
    }

    #[test]
    fn hostile_text_is_given_up_without_ending_the_process() {
        // Half a megabyte each, the most a document may hold. Unbounded, the
        // first overflows an ordinary stack and the last takes gigabytes.
        let deep = |unit: &str| unit.repeat(MAX_BYTES / unit.len());
        for unit in ["{a:", "f(", "const a = ((", "<T>(", "{/*}*/a:", "a<b,"] {
            let text = deep(unit);
            for language in [Language::TypeScript, Language::Tsx, Language::JavaScript] {
                let found = outline(language, &text);
                assert!(found.is_none_or(|s| s.is_empty()), "{unit} {language:?}");
            }
        }
        assert_eq!(outline(Language::TypeScript, &deep("a<b,")), None);
        let text = format!(
            "const a = {}() => 1{};",
            "f(".repeat(5000),
            ")".repeat(5000)
        );
        assert_eq!(outline(Language::TypeScript, &text), Some(Vec::new()));
        assert_eq!(
            outline(Language::TypeScript, &deep("a;\n\n")).map(|s| s.len()),
            Some(0)
        );
        assert_eq!(
            outline(Language::TypeScript, &" ".repeat(MAX_BYTES + 1)),
            None
        );
    }

    #[test]
    fn dense_real_code_stays_far_below_the_bound() {
        let line = "function f(a,b){return a<b?[a,b].map((x)=>x+1):{a,b:{c:a}}}\n";
        let text = line.repeat(MAX_BYTES / line.len());
        assert_eq!(outline_within(Language::TypeScript, &text, 1), None);
        assert!(outline_within(Language::TypeScript, &text, MAX_ASKED).is_some());
    }
}

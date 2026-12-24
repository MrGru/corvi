//! The language of a code block that names none, guessed from its code, so
//! it can be colored. Only for showing: never written to the note.

/// The languages to choose from: what a fence names them, and their names.
pub const NAMES: &[(&str, &str)] = &[
    ("text", "Text"),
    ("bash", "Bash"),
    ("c", "C"),
    ("cpp", "C++"),
    ("csharp", "C#"),
    ("css", "CSS"),
    ("dart", "Dart"),
    ("diff", "Diff"),
    ("dockerfile", "Dockerfile"),
    ("go", "Go"),
    ("html", "HTML"),
    ("java", "Java"),
    ("js", "JavaScript"),
    ("json", "JSON"),
    ("kotlin", "Kotlin"),
    ("lua", "Lua"),
    ("markdown", "Markdown"),
    ("php", "PHP"),
    ("powershell", "PowerShell"),
    ("python", "Python"),
    ("ruby", "Ruby"),
    ("rust", "Rust"),
    ("sql", "SQL"),
    ("swift", "Swift"),
    ("toml", "TOML"),
    ("ts", "TypeScript"),
    ("xml", "XML"),
    ("yaml", "YAML"),
];

/// Whether a fence's `language` is the one [`NAMES`] calls `id`: also by
/// another common name, and with more after it (`rust,ignore`).
pub fn same(language: &str, id: &str) -> bool {
    let word = language
        .split(|c: char| c.is_whitespace() || c == ',')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let word = match word.as_str() {
        "txt" | "plain" | "plaintext" => "text",
        "sh" | "shell" | "zsh" | "console" => "bash",
        "c++" => "cpp",
        "cs" | "c#" => "csharp",
        "docker" => "dockerfile",
        "golang" => "go",
        "htm" => "html",
        "javascript" | "jsx" | "mjs" => "js",
        "kt" => "kotlin",
        "md" => "markdown",
        "ps1" => "powershell",
        "py" => "python",
        "rb" => "ruby",
        "rs" => "rust",
        "typescript" | "tsx" => "ts",
        "yml" => "yaml",
        word => word,
    };
    word == id
}

/// What lines of a language look like: how one starts, and what the rest of
/// it holds (either may be empty). Case counts. On a tie the first wins.
type Clues = &'static [(&'static str, &'static str)];

#[rustfmt::skip]
const LANGUAGES: &[(&str, Clues)] = &[
    ("diff", &[("diff --git ", ""), ("@@ -", "@@"), ("--- a/", ""), ("+++ b/", "")]),
    ("php", &[("<?php", "")]),
    ("dockerfile", &[("FROM ", ":"), ("RUN ", ""), ("COPY ", ""), ("WORKDIR ", ""), ("ENTRYPOINT ", ""), ("CMD ", "")]),
    ("sql", &[
        ("SELECT ", ""), ("INSERT INTO ", ""), ("CREATE TABLE ", ""), ("ALTER TABLE ", ""), ("DELETE FROM ", ""),
        ("UPDATE ", " SET "), ("WHERE ", ""), ("select ", " from "), ("insert into ", ""), ("create table ", ""),
    ]),
    // Both are colored by TSX's grammar.
    ("jsx", &[
        ("const ", "="), ("let ", "="), ("var ", "="), ("function ", "("), ("async function ", "("), ("import ", " from "),
        ("export const ", ""), ("export default ", ""), ("export function ", ""), ("export {", ""), ("", "=> "), ("", "==="), ("", "console."), ("", "require("), ("", "document."),
    ]),
    ("rust", &[
        ("fn ", "("), ("pub fn ", "("), ("pub struct ", ""), ("pub enum ", ""), ("use ", "::"), ("let ", "="), ("let mut ", "="),
        ("impl", "{"), ("#[", "]"), ("match ", "{"), ("struct ", "{"), ("enum ", "{"), ("", "println!("), ("", "&str"), ("", "::"),
    ]),
    ("python", &[
        ("def ", ":"), ("class ", "):"), ("from ", " import "), ("import ", " as "), ("elif ", ":"), ("except", ":"),
        ("if __name__", ""), ("", "self."), ("", "print("), ("@", ""),
    ]),
    ("go", &[
        ("package main", ""), ("func ", "{"), ("import (", ""), ("import \"", ""), ("type ", "struct {"), ("if err ", "!= nil"),
        ("", " := "), ("", "fmt."), ("defer ", "("),
    ]),
    ("swift", &[
        ("func ", "{"), ("import SwiftUI", ""), ("import Foundation", ""), ("import UIKit", ""), ("let ", "="), ("var ", "="),
        ("guard ", "else"), ("if let ", "{"), ("struct ", ": View"), ("@State ", ""), ("var ", ": some View"),
    ]),
    ("kotlin", &[("fun ", "("), ("val ", "="), ("data class ", "("), ("", "println("), ("import android", ""), ("import kotlin", "")]),
    ("java", &[
        ("public class ", "{"), ("public static void ", "("), ("private ", ";"), ("import java", ";"), ("@Override", ""),
        ("", "System.out."), ("", " = new "),
    ]),
    ("csharp", &[
        ("using ", ";"), ("namespace ", ""), ("public class ", ""), ("public ", "{ get;"), ("static void Main", ""),
        ("", "Console.Write"),
    ]),
    ("cpp", &[
        ("#include ", ""), ("#define ", ""), ("int main", "("), ("using namespace ", ";"), ("template", "<"), ("", "std::"),
        ("", "printf("), ("", "cout <<"),
    ]),
    ("ruby", &[("def ", ""), ("puts ", ""), ("require '", ""), ("attr_", " :"), ("", " do |")]),
    ("css", &[("@media ", "{"), ("@import ", ";"), (":root", "{"), (".", "{"), ("color:", ";"), ("display:", ";"), ("", "px;")]),
    ("bash", &[
        ("#!/bin/", ""), ("#!/usr/bin/env ", "sh"), ("$ ", ""), ("sudo ", ""), ("npm ", ""), ("npx ", ""), ("pnpm ", ""),
        ("yarn ", ""), ("cargo ", ""), ("git ", ""), ("cd ", ""), ("curl ", ""), ("brew ", ""), ("apt ", ""), ("apt-get ", ""),
        ("pip ", ""), ("docker ", ""), ("echo ", ""), ("export ", "="), ("mkdir ", ""), ("rm -", ""), ("chmod ", ""), ("if [", "]"),
    ]),
];

/// The language `code` seems to be in, by a name the highlighter knows;
/// `None` for prose, diagrams and what is too short to tell.
// ponytail: counts clues in the first 100 lines, so close relatives can be
// mixed up; a fence that names its language (```rust) is always right.
pub fn guess_language(code: &str) -> Option<&'static str> {
    let code = code.trim();
    let then = |open, next: &[char]| {
        code.strip_prefix(open)
            .is_some_and(|rest: &str| rest.trim_start().starts_with(next))
    };
    if then('{', &['"']) || then('[', &['{', '"']) {
        return Some("json");
    }
    if code.starts_with('<') && code.ends_with('>') {
        let tag =
            then('<', &['!', '/']) || code[1..].starts_with(|c: char| c.is_ascii_alphabetic());
        if code.starts_with("<?xml") {
            return Some("xml");
        } else if tag {
            return Some("html");
        }
    }
    let lines: Vec<&str> = code
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(100)
        .collect();
    let mut best = (0, None);
    for (name, clues) in LANGUAGES {
        let found = clues
            .iter()
            .filter(|(start, rest)| {
                lines
                    .iter()
                    .any(|l| l.strip_prefix(start).is_some_and(|l| l.contains(rest)))
            })
            .count();
        if found > best.0 {
            best = (found, Some(*name));
        }
    }
    let typed = [
        ": string",
        ": number",
        ": boolean",
        "interface ",
        "import type ",
    ];
    if best.1 == Some("jsx") && typed.iter().any(|t| code.contains(t)) {
        return Some("tsx");
    }
    best.1.or_else(|| yaml(&lines).then_some("yaml"))
}

/// Whether every line is a `key: value`, a list item or a comment, with two
/// keys at least.
fn yaml(lines: &[&str]) -> bool {
    let key = |l: &&str| {
        let l = l.strip_prefix("- ").unwrap_or(l);
        l.split_once(':').is_some_and(|(k, v)| {
            !k.is_empty()
                && k.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_-./".contains(c))
                && (v.is_empty() || v.starts_with(' '))
        })
    };
    lines.iter().filter(|l| key(l)).count() > 1
        && lines
            .iter()
            .all(|l| key(l) || l.starts_with("- ") || l.starts_with('#') || *l == "---")
}

#[cfg(test)]
mod tests {
    use super::{LANGUAGES, NAMES, guess_language, same};

    #[test]
    fn every_guess_has_one_name() {
        let named = |l: &str| NAMES.iter().filter(|(id, _)| same(l, id)).count();
        for (language, _) in LANGUAGES {
            assert_eq!(named(language), 1, "{language}");
        }
        for other in ["tsx", "json", "yaml", "Rust,ignore", "js title=\"a.js\""] {
            assert_eq!(named(other), 1, "{other}");
        }
        assert_eq!(named("brainfuck"), 0);
    }

    #[test]
    fn code_is_told_from_prose() {
        for (code, want) in [
            ("fn main() {\n    let x = 1;\n}", "rust"),
            ("use std::fs;\n\npub struct A;", "rust"),
            ("const a = 1;\nconsole.log(a);", "jsx"),
            ("const a: number = 1;", "tsx"),
            ("import { x } from 'y'", "jsx"),
            ("def f(x):\n    print(x)", "python"),
            ("package main\n\nfunc main() {\n\tx := 1\n}", "go"),
            (
                "import SwiftUI\n\nstruct A: View {\n  var body: some View {\n",
                "swift",
            ),
            ("fun main() {\n  val x = 1\n  println(x)\n}", "kotlin"),
            (
                "public class A {\n  public static void main(String[] a) {}\n}",
                "java",
            ),
            ("#include <iostream>\nint main() { std::cout << 1; }", "cpp"),
            ("SELECT * FROM notes\nWHERE id = 1", "sql"),
            ("npm install\nnpm run dev", "bash"),
            ("FROM rust:1\nRUN cargo build", "dockerfile"),
            (".a {\n  color: red;\n}", "css"),
            ("{\n  \"a\": 1\n}", "json"),
            ("<div class=\"a\">x</div>", "html"),
            ("name: corvi\non:\n  - push", "yaml"),
        ] {
            assert_eq!(guess_language(code), Some(want), "{code}");
        }
        for prose in [
            "",
            "Một đoạn văn thường, không phải code.",
            "let me know what you think",
            "use the other one\nimport the notes",
            "+---+\n| a | -> b\n+---+",
            "[[không phải link]]",
            "Ghi chú: mua sữa",
        ] {
            assert_eq!(guess_language(prose), None, "{prose}");
        }
    }
}

//! Light highlighting of source code, one line at a time: keywords bold, comments muted. A line
//! is styled from itself alone, so a line that has scrolled away never changes.

use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use super::theme;

/// What a line of a language is read by: what starts a comment to the end of the line, the
/// quotes that hold text, and the words that stand out.
struct Language {
    comment: &'static str,
    quotes: &'static str,
    keywords: &'static str,
}

const PYTHON: Language = Language {
    comment: "#",
    quotes: "\"'",
    keywords: "and as assert async await break case class continue def del elif else except \
               finally for from global if import in is lambda match nonlocal not or pass raise \
               return try while with yield None True False",
};
const SHELL: Language = Language {
    comment: "#",
    quotes: "\"'",
    keywords: "case do done elif else esac export fi for function if in local return then until \
               while",
};
const SCRIPT: Language = Language {
    comment: "//",
    quotes: "\"'`",
    keywords: "async await break case catch class const continue default delete do else enum \
               export extends false finally for from function if implements import in instanceof \
               interface let new null of private public return static super switch this throw \
               true try type typeof undefined var void while yield",
};
const RUST: Language = Language {
    comment: "//",
    // an apostrophe also starts a lifetime
    quotes: "\"",
    keywords: "as async await break const continue crate dyn else enum extern false fn for if \
               impl in let loop match mod move mut pub ref return self static struct super trait \
               true type unsafe use where while",
};
const C_LIKE: Language = Language {
    comment: "//",
    quotes: "\"'",
    keywords: "auto bool break case catch chan char class const continue default defer delete do \
               double else enum extern false final float for fun func go goto if import int \
               interface long map namespace new nil null nullptr package private protected public \
               range return select short signed sizeof static struct super switch template this \
               throw true try type typedef union unsigned using val var virtual void volatile \
               while",
};
const SQL: Language = Language {
    comment: "--",
    quotes: "'",
    keywords: "add all alter and as asc begin between by case commit create cross delete desc \
               distinct drop else end exists from full group having in index inner insert into is \
               join left like limit not null offset on or order outer primary right rollback \
               select set table then union unique update using values view when where with",
};
const DATA: Language = Language { comment: "#", quotes: "\"'", keywords: "true false null" };

fn language(name: &str) -> Option<&'static Language> {
    // the first word of a fence's info string
    let name = name.split([' ', ',', '{']).next().unwrap_or_default();
    Some(match name.to_ascii_lowercase().as_str() {
        "py" | "python" | "python3" | "pyi" => &PYTHON,
        "sh" | "bash" | "zsh" | "shell" | "fish" | "dockerfile" => &SHELL,
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "javascript" | "typescript" | "vue" => &SCRIPT,
        "rs" | "rust" => &RUST,
        "c" | "h" | "cpp" | "c++" | "cc" | "cs" | "csharp" | "java" | "kt" | "kotlin" | "go"
        | "swift" | "php" => &C_LIKE,
        "sql" => &SQL,
        "yaml" | "yml" | "toml" => &DATA,
        _ => return None,
    })
}

/// One line of code in spans; one span when the language is unknown.
pub fn code(line: &str, name: Option<&str>) -> Vec<Span<'static>> {
    let plain = theme::code();
    let Some(language) = name.and_then(language) else {
        return vec![Span::styled(line.to_owned(), plain)];
    };
    let word_char = |c: char| c.is_alphanumeric() || c == '_';
    let mut out: Vec<Span<'static>> = Vec::new();
    let mut push = |text: &str, style: Style| match out.last_mut() {
        Some(last) if last.style == style => last.content.to_mut().push_str(text),
        _ if text.is_empty() => {}
        _ => out.push(Span::styled(text.to_owned(), style)),
    };
    let mut at = 0;
    let mut before = ' ';
    while let Some(c) = line[at..].chars().next() {
        let rest = &line[at..];
        // a comment follows a blank or starts the line: `$#` and `http://` hold none
        if before.is_whitespace() && rest.starts_with(language.comment) {
            push(rest, theme::muted().add_modifier(Modifier::ITALIC));
            break;
        }
        let len = if language.quotes.contains(c) {
            quoted(rest, c)
        } else if word_char(c) {
            rest.find(|c| !word_char(c)).unwrap_or(rest.len())
        } else {
            c.len_utf8()
        };
        let part = &rest[..len];
        let keyword = language
            .keywords
            .split_whitespace()
            .any(|k| match language.comment {
                "--" => k.eq_ignore_ascii_case(part),
                _ => k == part,
            });
        // `.from`, `$for`: a name, not the word
        let keyword = keyword && !matches!(before, '.' | '$' | '-' | '/');
        push(
            part,
            if keyword {
                plain.add_modifier(Modifier::BOLD)
            } else {
                plain
            },
        );
        before = part.chars().next_back().unwrap_or(' ');
        at += len;
    }
    if out.is_empty() {
        out.push(Span::styled(String::new(), plain));
    }
    out
}

/// The length of the quoted text that `rest` starts with, up to the end of the line.
fn quoted(rest: &str, quote: char) -> usize {
    let mut escaped = false;
    for (i, c) in rest.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            c if c == quote => return i + c.len_utf8(),
            _ => {}
        }
    }
    // no end on this line: an apostrophe in a word, not a string
    quote.len_utf8()
}

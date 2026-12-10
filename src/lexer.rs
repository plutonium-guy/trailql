//! Source text to tokens.

use crate::diag::{Diagnostic, Span};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kw {
    Find,
    Hop,
    Optional,
    Where,
    Keep,
    Return,
    Sort,
    Skip,
    Limit,
    Out,
    In,
    Any,
    As,
    And,
    Or,
    Not,
    Contains,
    Starts,
    Ends,
    With,
    Matches,
    Is,
    Null,
    True,
    False,
    Distinct,
    Asc,
    Desc,
    Xor,
    Each,
    Union,
    Shortest,
    Call,
    Yield,
    Case,
    When,
    Then,
    Else,
    End,
    Exists,
    Create,
    Link,
    Merge,
    Set,
    Remove,
    Delete,
    Detach,
    From,
    Join,
    Select,
    Having,
    Offset,
    Like,
    Between,
}

/// Every reserved word. Keywords are lowercase only, so `CONTAINS` or `IN`
/// stay usable as relationship types.
pub const KEYWORDS: &[(&str, Kw)] = &[
    ("find", Kw::Find),
    ("hop", Kw::Hop),
    ("optional", Kw::Optional),
    ("where", Kw::Where),
    ("keep", Kw::Keep),
    ("return", Kw::Return),
    ("sort", Kw::Sort),
    ("skip", Kw::Skip),
    ("limit", Kw::Limit),
    ("out", Kw::Out),
    ("in", Kw::In),
    ("any", Kw::Any),
    ("as", Kw::As),
    ("and", Kw::And),
    ("or", Kw::Or),
    ("not", Kw::Not),
    ("contains", Kw::Contains),
    ("starts", Kw::Starts),
    ("ends", Kw::Ends),
    ("with", Kw::With),
    ("matches", Kw::Matches),
    ("is", Kw::Is),
    ("null", Kw::Null),
    ("true", Kw::True),
    ("false", Kw::False),
    ("distinct", Kw::Distinct),
    ("asc", Kw::Asc),
    ("desc", Kw::Desc),
    ("xor", Kw::Xor),
    ("each", Kw::Each),
    ("union", Kw::Union),
    ("shortest", Kw::Shortest),
    ("call", Kw::Call),
    ("yield", Kw::Yield),
    ("case", Kw::Case),
    ("when", Kw::When),
    ("then", Kw::Then),
    ("else", Kw::Else),
    ("end", Kw::End),
    ("exists", Kw::Exists),
    ("create", Kw::Create),
    ("link", Kw::Link),
    ("merge", Kw::Merge),
    ("set", Kw::Set),
    ("remove", Kw::Remove),
    ("delete", Kw::Delete),
    ("detach", Kw::Detach),
    ("from", Kw::From),
    ("join", Kw::Join),
    ("select", Kw::Select),
    ("having", Kw::Having),
    ("offset", Kw::Offset),
    ("like", Kw::Like),
    ("between", Kw::Between),
];

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    /// Plain or backtick-quoted identifier.
    Ident(String),
    Kw(Kw),
    Int(String),
    Float(String),
    Str(String),
    Param(String),
    Colon,
    Comma,
    Dot,
    DotDot,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Caret,
    Amp,
    PlusEq,
    Star,
    Plus,
    Minus,
    Slash,
    Percent,
    Pipe,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    /// `=~`, Cypher's spelling of `matches`.
    RegexEq,
    /// `!`, which only Cypher's label expressions use.
    Bang,
    Eof,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub tok: Tok,
    pub span: Span,
}

pub fn lex(src: &str) -> Result<Vec<Token>, Diagnostic> {
    lex_with(src, true)
}

/// Lexes with Trail's reserved words recognised, or (for Cypher input,
/// which has its own case-insensitive keywords) with every word left as a
/// plain identifier.
pub fn lex_with(src: &str, keywords: bool) -> Result<Vec<Token>, Diagnostic> {
    let bytes = src.as_bytes();
    let mut toks = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        let c = bytes[i];
        let start = i;

        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if c == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let Some(len) = src[i + 2..].find("*/") else {
                return Err(Diagnostic::new(
                    "E002",
                    Span::new(start, start + 2),
                    "comment is never closed",
                )
                .hint("add a closing `*/`"));
            };
            i += len + 4;
            continue;
        }
        if c == b'#' || (c == b'/' && bytes.get(i + 1) == Some(&b'/')) {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        let tok = if c.is_ascii_alphabetic() || c == b'_' {
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &src[start..i];
            match KEYWORDS.iter().find(|(k, _)| keywords && *k == word) {
                Some((_, kw)) => Tok::Kw(*kw),
                None => Tok::Ident(word.to_string()),
            }
        } else if c == b'0'
            && matches!(bytes.get(i + 1), Some(b'x' | b'X'))
            && bytes.get(i + 2).is_some_and(|b| b.is_ascii_hexdigit())
        {
            // Hexadecimal, written out in decimal so every dialect reads it.
            i += 2;
            while i < bytes.len() && bytes[i].is_ascii_hexdigit() {
                i += 1;
            }
            match u64::from_str_radix(&src[start + 2..i], 16) {
                Ok(n) => Tok::Int(n.to_string()),
                Err(_) => {
                    return Err(Diagnostic::new(
                        "E001",
                        Span::new(start, i),
                        "hexadecimal number is too large",
                    ));
                }
            }
        } else if c.is_ascii_digit() {
            // `1_000_000` reads as it does in Python.
            while i < bytes.len()
                && (bytes[i].is_ascii_digit()
                    || (bytes[i] == b'_' && bytes.get(i + 1).is_some_and(|b| b.is_ascii_digit())))
            {
                i += 1;
            }
            // `1e3`, `1.5e-3`: an exponent makes it a float.
            let exponent = |at: usize| {
                let sign = usize::from(matches!(bytes.get(at + 1), Some(b'+' | b'-')));
                (matches!(bytes.get(at), Some(b'e' | b'E'))
                    && bytes.get(at + 1 + sign).is_some_and(|b| b.is_ascii_digit()))
                .then_some(at + 1 + sign)
            };
            // `1..3` is a range, not the float `1.` — only take the dot
            // when a digit follows it.
            let is_float =
                bytes.get(i) == Some(&b'.') && bytes.get(i + 1).is_some_and(|b| b.is_ascii_digit());
            if is_float {
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if let Some(digits) = exponent(i) {
                i = digits;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                Tok::Float(src[start..i].replace('_', ""))
            } else if is_float {
                Tok::Float(src[start..i].replace('_', ""))
            } else {
                Tok::Int(src[start..i].replace('_', ""))
            }
        } else if c == b'"' || c == b'\'' {
            i += 1;
            let mut value = String::new();
            loop {
                let Some(ch) = src[i..].chars().next() else {
                    return Err(Diagnostic::new(
                        "E002",
                        Span::new(start, start + 1),
                        "string is never closed",
                    )
                    .hint(format!("add a closing {}", c as char)));
                };
                i += ch.len_utf8();
                if ch == c as char {
                    break;
                }
                if ch == '\\' {
                    let Some(esc) = src[i..].chars().next() else {
                        continue;
                    };
                    i += esc.len_utf8();
                    value.push(match esc {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        other => other,
                    });
                } else {
                    value.push(ch);
                }
            }
            Tok::Str(value)
        } else if c == b'`' {
            let Some(len) = src[i + 1..].find('`') else {
                return Err(Diagnostic::new(
                    "E002",
                    Span::new(start, start + 1),
                    "quoted name is never closed",
                )
                .hint("add a closing backtick"));
            };
            let name = &src[i + 1..i + 1 + len];
            i += len + 2;
            if name.is_empty() {
                return Err(Diagnostic::new(
                    "E001",
                    Span::new(start, i),
                    "quoted name is empty",
                ));
            }
            Tok::Ident(name.to_string())
        } else if c == b'$' {
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            if i == start + 1 {
                return Err(Diagnostic::new(
                    "E001",
                    Span::new(start, i),
                    "`$` must be followed by a parameter name",
                )
                .hint("write a parameter like `$name`"));
            }
            Tok::Param(src[start + 1..i].to_string())
        } else {
            let next = bytes.get(i + 1).copied();
            let (tok, len) = match (c, next) {
                (b'.', Some(b'.')) => (Tok::DotDot, 2),
                (b'=', Some(b'=')) => (Tok::Eq, 2),
                (b'=', Some(b'~')) => (Tok::RegexEq, 2),
                (b'!', Some(b'=')) => (Tok::Ne, 2),
                (b'<', Some(b'>')) => (Tok::Ne, 2),
                (b'<', Some(b'=')) => (Tok::Le, 2),
                (b'>', Some(b'=')) => (Tok::Ge, 2),
                (b'+', Some(b'=')) => (Tok::PlusEq, 2),
                (b'.', _) => (Tok::Dot, 1),
                (b'=', _) => (Tok::Eq, 1),
                (b'<', _) => (Tok::Lt, 1),
                (b'>', _) => (Tok::Gt, 1),
                (b':', _) => (Tok::Colon, 1),
                (b',', _) => (Tok::Comma, 1),
                (b'(', _) => (Tok::LParen, 1),
                (b')', _) => (Tok::RParen, 1),
                (b'{', _) => (Tok::LBrace, 1),
                (b'}', _) => (Tok::RBrace, 1),
                (b'^', _) => (Tok::Caret, 1),
                (b'&', _) => (Tok::Amp, 1),
                (b'[', _) => (Tok::LBracket, 1),
                (b']', _) => (Tok::RBracket, 1),
                (b'*', _) => (Tok::Star, 1),
                (b'+', _) => (Tok::Plus, 1),
                (b'-', _) => (Tok::Minus, 1),
                (b'/', _) => (Tok::Slash, 1),
                (b'%', _) => (Tok::Percent, 1),
                (b'|', _) => (Tok::Pipe, 1),
                (b'!', _) => (Tok::Bang, 1),
                _ => {
                    let ch = src[i..].chars().next().unwrap_or('?');
                    let hint = match ch {
                        ';' => Some("Trail queries do not end with `;`"),
                        _ => None,
                    };
                    return Err(Diagnostic::new(
                        "E001",
                        Span::new(i, i + ch.len_utf8()),
                        format!("unexpected character `{ch}`"),
                    )
                    .maybe_hint(hint.map(String::from)));
                }
            };
            i += len;
            tok
        };

        toks.push(Token {
            tok,
            span: Span::new(start, i),
        });
    }

    toks.push(Token {
        tok: Tok::Eof,
        span: Span::new(src.len(), src.len()),
    });
    Ok(toks)
}

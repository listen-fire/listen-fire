//! `fire` is a reserved word from 0.17: it starts a new run. A program
//! written before still reads (the parser never forks), so the checker can
//! refuse each name called `fire` and offer the rename that `listen-fire
//! upgrade` applies. The rename needs every place the word is written as a
//! name; this lists them, and the checker keeps the ones that resolve to
//! the declaration it refuses.

use std::collections::HashSet;

use serde::Serialize;

use crate::ast::{Loc, Span};
use crate::scan::{matching_close, opens_hop, skip_backtick_name};
use crate::util::utf16::{Utf16, is_ident_char, is_ident_start};

/// The word, as a name would spell it.
pub const FIRE: &str = "fire";

/// What `listen-fire upgrade` renames a name called `fire` to.
pub const FIRE_RENAMED: &str = "fired";

/// One place the program writes `fire` (or `` `fire` ``) where a name may go.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FireName {
    pub span: Span,
    pub kind: FireNameKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FireNameKind {
    /// The word may read a name in scope (or declare one: `fire = …`).
    Read,
    /// The word can only be where a name is declared: a parameter before its
    /// `:`, a function or a node after its keyword. A record's key, a named
    /// argument and a node's field are written the same way, and are never
    /// read as a name.
    Declares,
    /// A hop's alias, before its `:` (`-[fire:Notes]->`).
    Alias,
}

/// Every `fire` in `source` written where a name may go: not inside a string
/// (an interpolation is code) or a comment, not a field after `.`, not an
/// edge's name, and not the word of a `fire` statement or of a listen, which
/// the parser saw at `keywords`.
pub fn scan(source: &str, keywords: &HashSet<(usize, usize)>) -> Vec<FireName> {
    if !source.contains(FIRE) {
        return Vec::new();
    }
    let src = Utf16::new(source);
    let mut scanner = Scanner { units: src.units(), lines: line_starts(src.units()), keywords, found: Vec::new() };
    scanner.code(0, src.len(), &mut Vec::new());
    scanner.found
}

struct Scanner<'a> {
    units: &'a [u16],
    lines: Vec<usize>,
    keywords: &'a HashSet<(usize, usize)>,
    found: Vec<FireName>,
}

fn unit(c: char) -> u16 {
    c as u16
}

fn line_starts(units: &[u16]) -> Vec<usize> {
    std::iter::once(0).chain(units.iter().enumerate().filter(|(_, u)| **u == unit('\n')).map(|(i, _)| i + 1)).collect()
}

impl Scanner<'_> {
    fn loc(&self, offset: usize) -> Loc {
        let line = self.lines.partition_point(|start| *start <= offset);
        Loc { line, col: offset - self.lines[line - 1] + 1 }
    }

    fn at(&self, i: usize) -> Option<u16> {
        self.units.get(i).copied()
    }

    /// Code from `from` to `to`; `hops` holds, for each open bracket, whether
    /// it is a hop's (directly inside one, `#` begins a head, not a comment).
    fn code(&mut self, from: usize, to: usize, hops: &mut Vec<bool>) {
        let mut i = from;
        while i < to {
            let c = self.units[i];
            let in_hop = hops.last().copied().unwrap_or(false);
            if c == unit('"') || c == unit('\'') {
                i = self.string(i, to);
            } else if c == unit('`') {
                let end = skip_backtick_name(self.units, i, to).unwrap_or(to);
                if self.units[i + 1..end.saturating_sub(1).max(i + 1)] == *FIRE.encode_utf16().collect::<Vec<_>>() {
                    self.word(i, end, in_hop);
                }
                i = end;
            } else if c == unit('#') && !in_hop {
                while i < to && self.units[i] != unit('\n') {
                    i += 1;
                }
            } else if c == unit('(') || c == unit('[') || c == unit('{') {
                hops.push(opens_hop(self.units, i, self.units.len()));
                i += 1;
            } else if c == unit(')') || c == unit(']') || c == unit('}') {
                hops.pop();
                i += 1;
            } else if is_ident_start(c) && (i == 0 || !is_ident_char(self.units[i - 1])) {
                let mut end = i + 1;
                while end < to && is_ident_char(self.units[end]) {
                    end += 1;
                }
                if self.units[i..end] == *FIRE.encode_utf16().collect::<Vec<_>>() {
                    self.word(i, end, in_hop);
                }
                i = end;
            } else {
                i += 1;
            }
        }
    }

    /// A string opening at `start`: its interpolations are code. Past its end.
    fn string(&mut self, start: usize, to: usize) -> usize {
        let quote = self.units[start];
        let mut i = start + 1;
        while i < to {
            let c = self.units[i];
            if c == unit('\\') {
                i += 2;
                continue;
            }
            if quote == unit('"') && c == unit('$') && self.at(i + 1) == Some(unit('{')) {
                let Ok(Some(close)) = matching_close(self.units, i + 1, to) else { return to };
                self.code(i + 2, close, &mut Vec::new());
                i = close + 1;
                continue;
            }
            if c == quote {
                return i + 1;
            }
            i += 1;
        }
        to
    }

    /// The word `fire` from `start` to `end`.
    fn word(&mut self, start: usize, end: usize, in_hop: bool) {
        let at = self.loc(start);
        if self.keywords.contains(&(at.line, at.col)) {
            return;
        }
        let before = self.before(start);
        if before == Some(unit('.')) || (in_hop && before == Some(unit(':'))) {
            return;
        }
        let keyed = {
            let mut j = end;
            while matches!(self.at(j), Some(u) if u == unit(' ') || u == unit('\t')) {
                j += 1;
            }
            if self.at(j) == Some(unit('?')) {
                j += 1;
            }
            self.at(j) == Some(unit(':')) && self.at(j + 1) != Some(unit(':'))
        };
        let declared = matches!(self.word_before(start).as_deref(), Some("function" | "movement" | "node" | "type"));
        let kind = match (keyed, declared) {
            (true, _) if in_hop => FireNameKind::Alias,
            (false, false) => FireNameKind::Read,
            _ => FireNameKind::Declares,
        };
        self.found.push(FireName { span: Span { start: at, end: self.loc(end) }, kind });
    }

    /// The last unit before `at` that is not whitespace.
    fn before(&self, at: usize) -> Option<u16> {
        self.units[..at].iter().rev().copied().find(|u| ![unit(' '), unit('\t'), unit('\r'), unit('\n')].contains(u))
    }

    /// The word just before `at`, across spaces on its line.
    fn word_before(&self, at: usize) -> Option<String> {
        let mut end = at;
        while end > 0 && (self.units[end - 1] == unit(' ') || self.units[end - 1] == unit('\t')) {
            end -= 1;
        }
        let mut start = end;
        while start > 0 && is_ident_char(self.units[start - 1]) {
            start -= 1;
        }
        (start < end).then(|| String::from_utf16_lossy(&self.units[start..end]))
    }
}

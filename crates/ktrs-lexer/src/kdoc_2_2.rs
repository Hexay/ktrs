//! Port of Kotlin 2.2.21's `KDoc.flex` (ktlint 1.8.0 embeds that compiler) plus its `KDocLexer`, a
//! `MergingLexerAdapter` over `TEXT` and `CODE_BLOCK_TEXT`. Its white space includes `\n`, so a line's trailing spaces
//! are part of the line break's token, and it has no code spans. Rule selection works as in [`crate::kdoc`].

use ktrs_syntax::SyntaxKind::{self, *};

use crate::kdoc::scan::*;
use crate::kdoc::{byte_set, is_reference_required_tag};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LexState {
    Yyinitial,
    LineBeginning,
    ContentsBeginning,
    TagBeginning,
    TagTextBeginning,
    Contents,
    CodeBlock,
    CodeBlockLineBeginning,
    CodeBlockContentsBeginning,
    IndentedCodeBlock,
}

/// One variant per flex rule, in file order (the order breaks longest-match ties).
#[derive(Clone, Copy, Debug)]
enum Rule {
    Start,
    KdocEnd,
    LeadingAsterisk,
    TagName,
    TagWhiteSpace,
    TagCodeLink,
    TagQualifiedName,
    TagTextCodeLink,
    TagAny,
    IndentedCode,
    WhiteSpace,
    EscapedBracket,
    Lpar,
    Rpar,
    CodeFenceStart,
    CodeLink,
    Any,
    CodeBlockLeadingAsterisk,
    CodeFenceEnd,
    CodeBlockWhiteSpace,
    CodeBlockAny,
    BadCharacter,
}

/// The merged tokens of a KDoc's text, as `(kind, start, end)`.
pub(crate) fn tokens(text: &str) -> Vec<(SyntaxKind, usize, usize)> {
    let mut lexer = KDocFlexLexer { text, token_start: 0, pos: 0, state: LexState::Yyinitial };
    let mut merged: Vec<(SyntaxKind, usize, usize)> = Vec::new();
    while let Some((kind, start, end)) = lexer.advance() {
        match merged.last_mut() {
            Some(last) if last.0 == kind && matches!(kind, KDOC_TEXT | KDOC_CODE_BLOCK_TEXT) => last.2 = end,
            _ => merged.push((kind, start, end)),
        }
    }
    merged
}

struct KDocFlexLexer<'a> {
    text: &'a str,
    token_start: usize,
    pos: usize,
    state: LexState,
}

impl KDocFlexLexer<'_> {
    fn advance(&mut self) -> Option<(SyntaxKind, usize, usize)> {
        let start = self.pos;
        if start >= self.text.len() {
            return None;
        }
        if let Some((kind, end)) = self.plain_text_run(start) {
            self.pos = end;
            return Some((kind, start, end));
        }
        // An action without a `return` scans on: its text joins the next token (`FlexAdapter` keeps the token start).
        while self.pos < self.text.len() {
            self.token_start = self.pos;
            let (rule, end) = self.select_rule(self.pos);
            self.pos = end;
            if let Some(kind) = self.run_action(rule) {
                return Some((kind, start, end));
            }
        }
        Some((KDOC_TEXT, start, self.pos))
    }

    /// Fast path: a run of chars on which only the state's catch-all rule matches.
    fn plain_text_run(&self, start: usize) -> Option<(SyntaxKind, usize)> {
        const CONTENTS: [bool; 256] = byte_set(b"*`~\n \t\x0c\\()[");
        const CODE_BLOCK: [bool; 256] = byte_set(b"*\n \t\x0c");
        let (kind, special) = match self.state {
            LexState::Contents => (KDOC_TEXT, &CONTENTS),
            LexState::CodeBlock | LexState::IndentedCodeBlock => (KDOC_CODE_BLOCK_TEXT, &CODE_BLOCK),
            _ => return None,
        };
        let len = self.text.as_bytes()[start..].iter().take_while(|&&b| !special[b as usize]).count();
        (len > 0).then_some((kind, start + len))
    }

    /// Returns the winning rule and the end of its (lookahead-free) match.
    fn select_rule(&self, p: usize) -> (Rule, usize) {
        use LexState::*;
        let (t, s) = (self.text, self.state);
        let mut best = (Rule::BadCharacter, 0, 0);
        let mut consider = |rule: Rule, matched: Option<(usize, usize)>| {
            if let Some((total, end)) = matched
                && total > best.1
            {
                best = (rule, total, end);
            }
        };
        let plain = |m: Option<usize>| m.map(|end| (end, end));
        let not_newline = |p| any_char(t, p).filter(|_| t.as_bytes()[p] != b'\n');
        let literal = |lit: &str| t[p..].starts_with(lit).then_some(p + lit.len());

        if s == Yyinitial {
            consider(Rule::Start, plain(literal("/**")));
        }
        consider(Rule::KdocEnd, plain(asterisks_slash(t, p)));
        if s == LineBeginning {
            consider(Rule::LeadingAsterisk, plain(asterisks(t, p)));
        }
        if s == ContentsBeginning {
            consider(Rule::TagName, plain(tag_name(t, p)));
        }
        if matches!(s, TagBeginning | TagTextBeginning) {
            consider(Rule::TagWhiteSpace, plain(white_space_or_newline(t, p)));
            if s == TagBeginning {
                consider(Rule::TagCodeLink, plain(code_link(t, p)));
                consider(Rule::TagQualifiedName, plain(qualified_name(t, p)));
            } else {
                consider(Rule::TagTextCodeLink, plain(code_link(t, p)));
            }
            consider(Rule::TagAny, plain(not_newline(p)));
        }
        if matches!(s, LineBeginning | ContentsBeginning | Contents) {
            consider(Rule::IndentedCode, plain(indented_code(t, p)));
            consider(Rule::WhiteSpace, plain(white_space_or_newline(t, p)));
            consider(Rule::EscapedBracket, plain(literal("\\[").or_else(|| literal("\\]"))));
            consider(Rule::Lpar, plain(literal("(")));
            consider(Rule::Rpar, plain(literal(")")));
            consider(Rule::CodeFenceStart, plain(code_fence_start_2_2(t, p)));
            consider(Rule::CodeLink, code_link_not_followed_by_link(t, p));
            consider(Rule::Any, plain(not_newline(p)));
        }
        if s == CodeBlockLineBeginning {
            consider(Rule::CodeBlockLeadingAsterisk, plain(asterisks(t, p)));
        }
        if matches!(s, CodeBlockLineBeginning | CodeBlockContentsBeginning) {
            consider(Rule::CodeFenceEnd, code_fence_end_2_2(t, p));
        }
        if matches!(s, IndentedCodeBlock | CodeBlockLineBeginning | CodeBlockContentsBeginning | CodeBlock) {
            consider(Rule::CodeBlockWhiteSpace, plain(white_space_or_newline(t, p)));
            consider(Rule::CodeBlockAny, plain(not_newline(p)));
        }
        consider(Rule::BadCharacter, plain(any_char(t, p)));
        (best.0, best.2)
    }

    /// The token type, `None` where upstream's action has no `return`.
    fn run_action(&mut self, rule: Rule) -> Option<SyntaxKind> {
        use LexState::*;
        let token = &self.text[self.token_start..self.pos];
        let contains_line_breaks = token.contains('\n');
        let (next, kind) = match rule {
            Rule::Start => (ContentsBeginning, KDOC_START),
            Rule::KdocEnd => (self.state, if self.pos == self.text.len() { KDOC_END } else { KDOC_TEXT }),
            Rule::LeadingAsterisk => (ContentsBeginning, KDOC_LEADING_ASTERISK),
            Rule::TagName => {
                (if is_reference_required_tag(&token[1..]) { TagBeginning } else { TagTextBeginning }, KDOC_TAG_NAME)
            }
            Rule::TagWhiteSpace => (if contains_line_breaks { LineBeginning } else { self.state }, WHITE_SPACE),
            Rule::TagCodeLink | Rule::TagQualifiedName => (TagTextBeginning, KDOC_MARKDOWN_LINK),
            Rule::TagTextCodeLink | Rule::CodeLink => (Contents, KDOC_MARKDOWN_LINK),
            Rule::IndentedCode if self.state == ContentsBeginning => (IndentedCodeBlock, KDOC_CODE_BLOCK_TEXT),
            Rule::IndentedCode => return None,
            Rule::WhiteSpace if contains_line_breaks => (LineBeginning, WHITE_SPACE),
            Rule::WhiteSpace if self.state == ContentsBeginning => (ContentsBeginning, KDOC_TEXT),
            Rule::EscapedBracket => (Contents, KDOC_MARKDOWN_ESCAPED_CHAR),
            Rule::Lpar => (Contents, KDOC_LPAR),
            Rule::Rpar => (Contents, KDOC_RPAR),
            Rule::CodeFenceStart => (CodeBlockLineBeginning, KDOC_TEXT),
            Rule::TagAny | Rule::WhiteSpace | Rule::Any | Rule::CodeFenceEnd => (Contents, KDOC_TEXT),
            Rule::CodeBlockLeadingAsterisk => (CodeBlockContentsBeginning, KDOC_LEADING_ASTERISK),
            Rule::CodeBlockWhiteSpace if !contains_line_breaks => (self.state, KDOC_CODE_BLOCK_TEXT),
            Rule::CodeBlockWhiteSpace if self.state == IndentedCodeBlock => (LineBeginning, WHITE_SPACE),
            Rule::CodeBlockWhiteSpace => (CodeBlockLineBeginning, WHITE_SPACE),
            Rule::CodeBlockAny if self.state == IndentedCodeBlock => (IndentedCodeBlock, KDOC_CODE_BLOCK_TEXT),
            Rule::CodeBlockAny => (CodeBlock, KDOC_CODE_BLOCK_TEXT),
            Rule::BadCharacter => (self.state, BAD_CHARACTER),
        };
        self.state = next;
        Some(kind)
    }
}

/// `{WHITE_SPACE_CHAR}+ = [\ \t\f\n]+`.
fn white_space_or_newline(text: &str, pos: usize) -> Option<usize> {
    non_empty(pos, run(text, pos, |b| matches!(b, b' ' | b'\t' | b'\x0c' | b'\n')))
}

/// `([\ ]{4}[\ ]*)|([\t]+)`.
fn indented_code(text: &str, pos: usize) -> Option<usize> {
    let spaces = run(text, pos, |b| b == b' ');
    if spaces - pos >= 4 { Some(spaces) } else { non_empty(pos, run(text, pos, |b| b == b'\t')) }
}

fn fence(text: &str, pos: usize) -> Option<usize> {
    (text[pos..].starts_with("```") || text[pos..].starts_with("~~~")).then_some(pos + 3)
}

/// `CODE_FENCE_START=("```" | "~~~").*`: JFlex's `.` stops at every Unicode line terminator.
fn code_fence_start_2_2(text: &str, pos: usize) -> Option<usize> {
    let end = fence(text, pos)?;
    let is_terminator =
        |c| matches!(c, '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}');
    Some(text[end..].find(is_terminator).map_or(text.len(), |i| end + i))
}

/// `{CODE_FENCE_END} / [ \t\f]* [\n] [ \t\f]*`.
fn code_fence_end_2_2(text: &str, pos: usize) -> Option<(usize, usize)> {
    let end = fence(text, pos)?;
    let line_end = white_space(text, end).unwrap_or(end);
    (text.as_bytes().get(line_end) == Some(&b'\n'))
        .then(|| (white_space(text, line_end + 1).unwrap_or(line_end + 1), end))
}

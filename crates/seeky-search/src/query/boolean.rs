//! Strict Boolean and exact-phrase query parser and evaluator (ADR-0055,
//! SPEC-0010 R14, R59–R60).
//!
//! Parsing is total and bounded: any UTF-8 input is accepted without panicking,
//! and malformed operator syntax (dangling `AND`/`OR`, unbalanced quotes or
//! parentheses, bare `+`/`-`) degrades safely to literal text.

use super::normalize::{fold, nfc};
use seeky_core::BooleanExpr;

/// Output of parsing Boolean and exact-phrase syntax from a filter-stripped query.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedBoolean {
    /// Strict Boolean/phrase predicate, or `None` when the query is an
    /// unconstrained hybrid query.
    pub expr: Option<BooleanExpr>,
    /// Whether any explicit Boolean operator (`AND`, `OR`, `+`, `-`, `(...)`)
    /// fired (excluding plain quoted phrases, which already record
    /// `QueryRule::QuotedPhrase`).
    pub has_operator: bool,
    /// Clean NFC semantic text with Boolean operators and excluded terms
    /// removed, present whenever `expr.is_some()`.
    pub semantic_text: Option<String>,
    /// Positive quoted phrases (excludes `-"phrase"`), NFC, original case.
    pub positive_phrases: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Atom {
    Word(String),
    Quoted(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    LParen,
    RParen,
    And,
    Or,
    Plus(Atom),
    Minus(Atom),
    Quoted(String),
    Word(String),
}

/// Parse strict Boolean and exact-phrase syntax from `raw_text` (the NFC query
/// with recognized inline metadata filters already stripped).
#[must_use]
pub fn parse(raw_text: &str) -> ParsedBoolean {
    let raw_tokens = tokenize(raw_text);
    if raw_tokens.is_empty() {
        return ParsedBoolean::default();
    }

    // If parentheses are unbalanced, strip them so malformed queries degrade
    // cleanly without losing operators or panicking.
    let tokens = if parens_balanced(&raw_tokens) {
        raw_tokens
    } else {
        raw_tokens
            .into_iter()
            .filter(|tok| !matches!(tok, Token::LParen | Token::RParen))
            .collect()
    };

    let mut parser = Parser {
        tokens: &tokens,
        pos: 0,
        has_operator: false,
        positive_terms: Vec::new(),
        positive_phrases: Vec::new(),
    };
    let constraints = parser.parse_top_level();

    let expr = match constraints.len() {
        0 => None,
        1 => constraints.into_iter().next(),
        _ => Some(flatten_and(constraints)),
    };

    let semantic_text = expr.as_ref().map(|_| parser.positive_terms.join(" "));

    ParsedBoolean {
        expr,
        has_operator: parser.has_operator,
        semantic_text,
        positive_phrases: parser.positive_phrases,
    }
}

/// Evaluate a [`BooleanExpr`] against all passages of one document (ADR-0055).
///
/// Terms match whole case- and diacritic-folded tokens across any passage of
/// the document; phrases match contiguous folded token sequences within a
/// single passage.
#[must_use]
pub fn matches_document(expr: &BooleanExpr, passage_texts: &[&str]) -> bool {
    let tokenized: Vec<Vec<String>> = passage_texts
        .iter()
        .map(|text| folded_tokens(text))
        .collect();
    eval_doc(expr, &tokenized)
}

fn eval_doc(expr: &BooleanExpr, passages: &[Vec<String>]) -> bool {
    match expr {
        BooleanExpr::Term { term } => {
            let term = fold(term);
            !term.is_empty() && passages.iter().any(|tokens| tokens.contains(&term))
        }
        BooleanExpr::Phrase { terms } => {
            let terms: Vec<String> = terms.iter().map(|term| fold(term)).collect();
            !terms.is_empty()
                && passages.iter().any(|tokens| {
                    tokens.len() >= terms.len()
                        && tokens
                            .windows(terms.len())
                            .any(|window| window == terms.as_slice())
                })
        }
        BooleanExpr::And { children } => children.iter().all(|c| eval_doc(c, passages)),
        BooleanExpr::Or { children } => children.iter().any(|c| eval_doc(c, passages)),
        BooleanExpr::Not { inner } => !eval_doc(inner, passages),
    }
}

/// Folded whole tokens of `text`, matching SQLite FTS5 `unicode61
/// remove_diacritics 2` alphanumeric boundaries.
#[must_use]
pub fn folded_tokens(text: &str) -> Vec<String> {
    words(&nfc(text))
        .map(fold)
        .filter(|part| !part.is_empty())
        .collect()
}

/// The tokens of [`folded_tokens`], as typed: the terms of a predicate. The
/// full text keeps some letters that the fold writes out (SPEC-0006-R45).
fn typed_tokens(text: &str) -> Vec<String> {
    words(&nfc(text))
        .filter(|part| !fold(part).is_empty())
        .map(String::from)
        .collect()
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
}

fn atom_to_expr(atom: &Atom) -> Option<BooleanExpr> {
    match atom {
        Atom::Word(raw) => {
            let tokens = typed_tokens(raw);
            match tokens.len() {
                0 => None,
                1 => Some(BooleanExpr::Term {
                    term: tokens.into_iter().next().unwrap_or_default(),
                }),
                _ => Some(BooleanExpr::Phrase { terms: tokens }),
            }
        }
        Atom::Quoted(inner) => {
            let tokens = typed_tokens(inner);
            if tokens.is_empty() {
                None
            } else {
                Some(BooleanExpr::Phrase { terms: tokens })
            }
        }
    }
}

fn flatten_and(items: Vec<BooleanExpr>) -> BooleanExpr {
    let mut flat = Vec::with_capacity(items.len());
    for item in items {
        match item {
            BooleanExpr::And { children } => flat.extend(children),
            other => flat.push(other),
        }
    }
    if flat.len() == 1 {
        flat.into_iter().next().unwrap_or(BooleanExpr::And {
            children: Vec::new(),
        })
    } else {
        BooleanExpr::And { children: flat }
    }
}

fn flatten_or(items: Vec<BooleanExpr>) -> BooleanExpr {
    let mut flat = Vec::with_capacity(items.len());
    for item in items {
        match item {
            BooleanExpr::Or { children } => flat.extend(children),
            other => flat.push(other),
        }
    }
    if flat.len() == 1 {
        flat.into_iter().next().unwrap_or(BooleanExpr::Or {
            children: Vec::new(),
        })
    } else {
        BooleanExpr::Or { children: flat }
    }
}

fn parens_balanced(tokens: &[Token]) -> bool {
    let mut depth = 0_i32;
    for tok in tokens {
        match tok {
            Token::LParen => depth += 1,
            Token::RParen => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

fn closes(open: char, candidate: char) -> bool {
    match open {
        '“' => candidate == '”' || candidate == '"',
        _ => candidate == '"',
    }
}

fn tokenize(input: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = input.char_indices().peekable();

    while let Some(&(byte, ch)) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
            continue;
        }
        if ch == '(' {
            chars.next();
            tokens.push(Token::LParen);
            continue;
        }
        if ch == ')' {
            chars.next();
            tokens.push(Token::RParen);
            continue;
        }
        if matches!(ch, '"' | '“') {
            let open = ch;
            chars.next();
            let inner_start = byte + ch.len_utf8();
            let mut closed_at = None;
            while let Some(&(inner_byte, inner_ch)) = chars.peek() {
                if closes(open, inner_ch) {
                    closed_at = Some(inner_byte);
                    chars.next();
                    break;
                }
                chars.next();
            }
            match closed_at {
                Some(inner_end) => {
                    let trimmed = input[inner_start..inner_end].trim();
                    if !trimmed.is_empty() {
                        tokens.push(Token::Quoted(nfc(trimmed)));
                    }
                }
                None => {
                    // Unbalanced quote: treat remainder as literal word.
                    tokens.push(Token::Word(nfc(&input[byte..])));
                }
            }
            continue;
        }
        if matches!(ch, '+' | '-') {
            let sign = ch;
            chars.next();
            match chars.peek().copied() {
                Some((q_byte, q_ch)) if matches!(q_ch, '"' | '“') => {
                    let open = q_ch;
                    chars.next();
                    let inner_start = q_byte + q_ch.len_utf8();
                    let mut closed_at = None;
                    while let Some(&(inner_byte, inner_ch)) = chars.peek() {
                        if closes(open, inner_ch) {
                            closed_at = Some(inner_byte);
                            chars.next();
                            break;
                        }
                        chars.next();
                    }
                    match closed_at {
                        Some(inner_end) => {
                            let trimmed = input[inner_start..inner_end].trim();
                            if !trimmed.is_empty() {
                                let atom = Atom::Quoted(nfc(trimmed));
                                tokens.push(if sign == '+' {
                                    Token::Plus(atom)
                                } else {
                                    Token::Minus(atom)
                                });
                            }
                        }
                        None => {
                            tokens.push(Token::Word(nfc(&input[byte..])));
                        }
                    }
                }
                Some((w_start, w_ch)) if w_ch.is_alphanumeric() => {
                    let mut w_end = w_start;
                    while let Some(&(next_byte, next_ch)) = chars.peek() {
                        if next_ch.is_whitespace() || matches!(next_ch, '(' | ')' | '"' | '“') {
                            break;
                        }
                        chars.next();
                        w_end = next_byte + next_ch.len_utf8();
                    }
                    let word = nfc(&input[w_start..w_end]);
                    let atom = Atom::Word(word);
                    tokens.push(if sign == '+' {
                        Token::Plus(atom)
                    } else {
                        Token::Minus(atom)
                    });
                }
                _ => {
                    // Standalone `+` or `-` (or followed by non-alnum): literal word.
                    let mut w_end = byte + ch.len_utf8();
                    while let Some(&(next_byte, next_ch)) = chars.peek() {
                        if next_ch.is_whitespace() || matches!(next_ch, '(' | ')' | '"' | '“') {
                            break;
                        }
                        chars.next();
                        w_end = next_byte + next_ch.len_utf8();
                    }
                    tokens.push(Token::Word(nfc(&input[byte..w_end])));
                }
            }
            continue;
        }

        // Plain word (may contain internal hyphens/dots/colons, e.g. INV-2025 or report.pdf).
        let w_start = byte;
        let mut w_end = byte;
        while let Some(&(next_byte, next_ch)) = chars.peek() {
            if next_ch.is_whitespace() || matches!(next_ch, '(' | ')' | '"' | '“') {
                break;
            }
            chars.next();
            w_end = next_byte + next_ch.len_utf8();
        }
        let raw = &input[w_start..w_end];
        if raw == "AND" {
            tokens.push(Token::And);
        } else if raw == "OR" {
            tokens.push(Token::Or);
        } else {
            tokens.push(Token::Word(nfc(raw)));
        }
    }

    tokens
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    has_operator: bool,
    positive_terms: Vec<String>,
    positive_phrases: Vec<String>,
}

/// One parsed item: either a strict Boolean constraint, an unconstrained plain
/// word, or a parenthesized group of plain words (which only becomes strict if
/// combined with an outer `AND` / `OR` operator, so filenames and prose like
/// `invoice (1).pdf` or `Client (CT-123)` never trigger strict body-only
/// Boolean filtering).
enum ParsedItem {
    Strict(BooleanExpr),
    Plain(String),
    PlainGroup(BooleanExpr),
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<&'a Token> {
        let tok = self.tokens.get(self.pos)?;
        self.pos += 1;
        Some(tok)
    }

    fn has_valid_rhs(&self) -> bool {
        matches!(
            self.tokens.get(self.pos + 1),
            Some(
                Token::LParen
                    | Token::Plus(_)
                    | Token::Minus(_)
                    | Token::Quoted(_)
                    | Token::Word(_)
            )
        )
    }

    fn parse_top_level(&mut self) -> Vec<BooleanExpr> {
        let mut constraints = Vec::new();
        while self.pos < self.tokens.len() {
            match self.parse_or() {
                Some(ParsedItem::Strict(expr)) => constraints.push(expr),
                Some(ParsedItem::Plain(_) | ParsedItem::PlainGroup(_)) => {}
                None => {
                    // Advance past any unexpected token (e.g. dangling operator).
                    if let Some(tok) = self.next() {
                        match tok {
                            Token::And => self.positive_terms.push("AND".to_string()),
                            Token::Or => self.positive_terms.push("OR".to_string()),
                            _ => {}
                        }
                    }
                }
            }
        }
        constraints
    }

    fn parse_or(&mut self) -> Option<ParsedItem> {
        let mut left = self.parse_and()?;
        while matches!(self.peek(), Some(Token::Or)) && self.has_valid_rhs() {
            self.next(); // consume OR
            if let Some(right) = self.parse_and() {
                self.has_operator = true;
                let left_expr = item_to_expr(&left);
                let right_expr = item_to_expr(&right);
                match (left_expr, right_expr) {
                    (Some(l), Some(r)) => {
                        left = ParsedItem::Strict(flatten_or(vec![l, r]));
                    }
                    (Some(one), None) | (None, Some(one)) => {
                        left = ParsedItem::Strict(one);
                    }
                    (None, None) => {}
                }
            }
        }
        Some(left)
    }

    fn parse_and(&mut self) -> Option<ParsedItem> {
        let mut left = self.parse_primary()?;
        while matches!(self.peek(), Some(Token::And)) && self.has_valid_rhs() {
            self.next(); // consume AND
            if let Some(right) = self.parse_primary() {
                self.has_operator = true;
                let left_expr = item_to_expr(&left);
                let right_expr = item_to_expr(&right);
                match (left_expr, right_expr) {
                    (Some(l), Some(r)) => {
                        left = ParsedItem::Strict(flatten_and(vec![l, r]));
                    }
                    (Some(one), None) | (None, Some(one)) => {
                        left = ParsedItem::Strict(one);
                    }
                    (None, None) => {}
                }
            }
        }
        Some(left)
    }

    fn parse_primary(&mut self) -> Option<ParsedItem> {
        match self.peek()? {
            Token::LParen => {
                self.next(); // consume '('
                let mut inner = Vec::new();
                let mut inner_has_strict = false;
                while let Some(tok) = self.peek() {
                    if matches!(tok, Token::RParen) {
                        self.next();
                        break;
                    }
                    match self.parse_or() {
                        Some(item) => {
                            if matches!(item, ParsedItem::Strict(_)) {
                                inner_has_strict = true;
                            }
                            if let Some(expr) = item_to_expr(&item) {
                                inner.push(expr);
                            }
                        }
                        None => {
                            if let Some(dangling) = self.next() {
                                match dangling {
                                    Token::And => self.positive_terms.push("AND".to_string()),
                                    Token::Or => self.positive_terms.push("OR".to_string()),
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                if inner.is_empty() {
                    None
                } else if inner_has_strict {
                    self.has_operator = true;
                    Some(ParsedItem::Strict(flatten_and(inner)))
                } else {
                    Some(ParsedItem::PlainGroup(flatten_and(inner)))
                }
            }
            Token::Plus(atom) => {
                let atom = atom.clone();
                self.next();
                self.has_operator = true;
                match &atom {
                    Atom::Word(w) => self.positive_terms.push(w.clone()),
                    Atom::Quoted(q) => {
                        self.positive_phrases.push(q.clone());
                        self.positive_terms.push(q.clone());
                    }
                }
                atom_to_expr(&atom).map(ParsedItem::Strict)
            }
            Token::Minus(atom) => {
                let atom = atom.clone();
                self.next();
                self.has_operator = true;
                // Excluded terms are intentionally NOT pushed to positive_terms
                // or positive_phrases (SPEC-0010-R60).
                atom_to_expr(&atom).map(|inner| {
                    ParsedItem::Strict(BooleanExpr::Not {
                        inner: Box::new(inner),
                    })
                })
            }
            Token::Quoted(q) => {
                let q = q.clone();
                self.next();
                self.positive_phrases.push(q.clone());
                self.positive_terms.push(q.clone());
                atom_to_expr(&Atom::Quoted(q)).map(ParsedItem::Strict)
            }
            Token::Word(w) => {
                let w = w.clone();
                self.next();
                self.positive_terms.push(w.clone());
                Some(ParsedItem::Plain(w))
            }
            Token::And | Token::Or | Token::RParen => None,
        }
    }
}

fn item_to_expr(item: &ParsedItem) -> Option<BooleanExpr> {
    match item {
        ParsedItem::Strict(expr) | ParsedItem::PlainGroup(expr) => Some(expr.clone()),
        ParsedItem::Plain(word) => atom_to_expr(&Atom::Word(word.clone())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0010-R59
    #[test]
    fn boolean_parser_handles_and_or_plus_minus_and_phrases() {
        // physics AND relativity
        let and = parse("physics AND relativity");
        assert!(and.has_operator);
        assert_eq!(
            and.expr,
            Some(BooleanExpr::And {
                children: vec![
                    BooleanExpr::Term {
                        term: "physics".into()
                    },
                    BooleanExpr::Term {
                        term: "relativity".into()
                    },
                ],
            })
        );

        // physics OR relativity
        let or = parse("physics OR relativity");
        assert!(or.has_operator);
        assert_eq!(
            or.expr,
            Some(BooleanExpr::Or {
                children: vec![
                    BooleanExpr::Term {
                        term: "physics".into()
                    },
                    BooleanExpr::Term {
                        term: "relativity".into()
                    },
                ],
            })
        );

        // +physics +relativity
        let plus = parse("+physics +relativity");
        assert!(plus.has_operator);
        assert_eq!(plus.expr, and.expr);

        // "general relativity"
        let phrase = parse("\"general relativity\"");
        assert!(!phrase.has_operator);
        assert_eq!(
            phrase.expr,
            Some(BooleanExpr::Phrase {
                terms: vec!["general".into(), "relativity".into()],
            })
        );
        assert_eq!(phrase.positive_phrases, vec!["general relativity"]);

        // physics -quantum
        let minus = parse("physics -quantum");
        assert!(minus.has_operator);
        assert_eq!(
            minus.expr,
            Some(BooleanExpr::Not {
                inner: Box::new(BooleanExpr::Term {
                    term: "quantum".into()
                }),
            })
        );

        // Precedence: a OR b AND c == a OR (b AND c)
        let prec = parse("alpha OR beta AND gamma");
        assert_eq!(
            prec.expr,
            Some(BooleanExpr::Or {
                children: vec![
                    BooleanExpr::Term {
                        term: "alpha".into()
                    },
                    BooleanExpr::And {
                        children: vec![
                            BooleanExpr::Term {
                                term: "beta".into()
                            },
                            BooleanExpr::Term {
                                term: "gamma".into()
                            },
                        ],
                    },
                ],
            })
        );

        // Parentheses override precedence: (a OR b) AND c
        let grouped = parse("(alpha OR beta) AND gamma");
        assert_eq!(
            grouped.expr,
            Some(BooleanExpr::And {
                children: vec![
                    BooleanExpr::Or {
                        children: vec![
                            BooleanExpr::Term {
                                term: "alpha".into()
                            },
                            BooleanExpr::Term {
                                term: "beta".into()
                            },
                        ],
                    },
                    BooleanExpr::Term {
                        term: "gamma".into()
                    },
                ],
            })
        );
    }

    // SPEC-0010-R59, SPEC-0006-R45: the full text needs the word as typed.
    #[test]
    fn the_predicate_keeps_each_word_as_typed() {
        assert_eq!(
            parse("\"lange Straße\" -Łódź").expr,
            Some(BooleanExpr::And {
                children: vec![
                    BooleanExpr::Phrase {
                        terms: vec!["lange".into(), "Straße".into()],
                    },
                    BooleanExpr::Not {
                        inner: Box::new(BooleanExpr::Term {
                            term: "Łódź".into()
                        }),
                    },
                ],
            })
        );
    }

    // SPEC-0010-R61
    #[test]
    fn a_document_is_checked_without_case_and_accents() {
        let expr = parse("+Relatório \"Lange Straße\"").expr.unwrap();
        assert!(matches_document(&expr, &["RELATORIO: die lange strasse"]));
        assert!(!matches_document(&expr, &["relatorio: die lange Gasse"]));
        assert!(!matches_document(&expr, &["die lange Straße"]));
    }

    // SPEC-0010-R59
    #[test]
    fn lowercase_and_or_stay_plain_hybrid_queries() {
        for plain in [
            "physics relativity",
            "cats and dogs",
            "rent or buy",
            "INV-2025",
            "foo - bar",
            "AND",
            "OR",
        ] {
            let parsed = parse(plain);
            assert!(
                parsed.expr.is_none(),
                "plain query `{plain}` must stay unconstrained, got {:?}",
                parsed.expr
            );
            assert!(!parsed.has_operator);
        }
    }

    // SPEC-0010-R60
    #[test]
    fn semantic_text_strips_operators_and_excluded_terms() {
        assert_eq!(
            parse("physics -quantum").semantic_text.as_deref(),
            Some("physics")
        );
        assert_eq!(
            parse("physics AND relativity -quantum")
                .semantic_text
                .as_deref(),
            Some("physics relativity")
        );
        assert_eq!(
            parse("+einstein +gravity -\"string theory\"")
                .semantic_text
                .as_deref(),
            Some("einstein gravity")
        );
        assert_eq!(
            parse("(alpha OR beta) AND gamma").semantic_text.as_deref(),
            Some("alpha beta gamma")
        );
        // Plain parenthetical text (filenames like `invoice (1).pdf` or prose
        // like `Client (CT-2019-01157)`) must NOT trigger a strict Boolean
        // predicate unless combined with an explicit Boolean operator.
        for plain in [
            "Supply Agreement — solar energy (cópia idêntica 257).xlsx",
            "Maintenance Contract Amendment — Client Alpha (CT-2019-01157)",
            "invoice (1).pdf",
            "São Paulo (SP)",
        ] {
            let parsed = parse(plain);
            assert!(
                parsed.expr.is_none(),
                "plain parenthetical query must not become strict Boolean: {plain}"
            );
            assert!(!parsed.has_operator, "{plain}");
        }
        // Parenthesized plain words combined with an outer Boolean operator
        // STILL form a strict Boolean expression.
        let grouped_or = parse("(alpha beta) OR gamma");
        assert!(grouped_or.has_operator);
        assert!(grouped_or.expr.is_some());
        // Excluded phrase is not in positive_phrases.
        assert!(
            parse("physics -\"quantum mechanics\"")
                .positive_phrases
                .is_empty()
        );
    }

    // SPEC-0010-R59
    #[test]
    fn boolean_parser_never_panics_on_arbitrary_utf8() {
        let alphabet = [
            "AND",
            "OR",
            "+",
            "-",
            "(",
            ")",
            "\"",
            "“",
            "”",
            " ",
            "physics",
            "relativity",
            "quantum",
            "café",
            "a",
            "",
            "\0",
            "\n",
            "\t",
            "((",
            "))",
            "+-",
            "-+",
        ];
        let mut seed = 0x5eed_b001_u64;
        for _ in 0..2_000 {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let count = ((seed >> 33) as usize % 12) + 1;
            let mut query = String::new();
            for _ in 0..count {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                let idx = (seed >> 33) as usize % alphabet.len();
                query.push_str(alphabet[idx]);
                if (seed & 1) == 0 {
                    query.push(' ');
                }
            }
            let parsed = parse(&query);
            if let Some(expr) = &parsed.expr {
                let _ = matches_document(expr, &["physics relativity general"]);
            }
        }
    }
}

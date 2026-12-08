//! Structured source-code extractor across five lightweight lexical families
//! (ADR-0075, SPEC-0008 Appendix A/B).
//!
//! Preserves 100 % of non-whitespace source text with 1-based `Locator::Line`
//! positions (SPEC-0008-R1, R5), while classifying:
//! - comments and docstrings as [`BlockKind::Paragraph`];
//! - top-level and member declarations as [`BlockKind::Heading`];
//! - remaining code lines as [`BlockKind::Code`].

use crate::blocks::Builder;
use crate::formats::text::{accepted_chars, partial_line_advance, strip_line_ending};
use crate::read::{EncodingHint, read_text_with_hint};
use seeky_core::{
    BlockKind, CancelToken, DocumentFormat, ExtractError, ExtractInput, ExtractLimits,
    ExtractedDocument, Extractor, Locator,
};
use std::borrow::Cow;
use std::time::Instant;

/// Lightweight lexical family used to classify comments and declarations
/// without external AST grammar dependencies (ADR-0075).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CodeFamily {
    /// C, C++, C#, Java, Kotlin, Go, Rust, JS/TS, PHP, Swift, Scala, Dart,
    /// CUDA, Zig, Groovy, Protobuf, Verilog/SV, shaders, Objective-C/C++.
    CLike {
        /// Header files where function prototypes end with `;`.
        is_header: bool,
        /// PHP also accepts `#` as a line comment.
        hash_comment: bool,
    },
    /// Python, Ruby, Perl, R, Julia, Shell, PowerShell, Elixir, Nim, Crystal,
    /// AWK, CMake, Make, Terraform/HCL, Nix, GraphQL, Tcl.
    HashScript {
        /// Python/Julia triple-quoted docstrings (`"""` / `'''`).
        triple_quotes: bool,
        /// PowerShell `<# ... #>` block comments.
        ps_block: bool,
        /// Ruby `=begin` / `=end` block comments.
        ruby_block: bool,
    },
    /// Fortran 77 (fixed-form) and Fortran 90/95/2003/2008/2018 (free-form).
    Fortran {
        /// Fixed-form (`.f`, `.for`, `.f77`): column 1 `C`/`c`/`*`/`!` is a comment.
        fixed_form: bool,
    },
    /// SQL, Lua, Haskell, Ada, VHDL, Elm, Pascal/Delphi.
    DashSqlPascal {
        /// Pascal/Delphi also accepts `//`, `{ ... }`, and `(* ... *)`.
        pascal: bool,
        /// Haskell/Elm `{- ... -}` block comments.
        brace_dash: bool,
        /// Lua `--[[ ... ]]` block comments.
        lua_block: bool,
    },
    /// Assembly, Erlang, Clojure/Lisp/Scheme/Elisp, MATLAB/Octave, Batch, VBScript.
    SemicolonPercentBatch(MiscVariant),
}

/// Sub-syntax for the fifth family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MiscVariant {
    /// `;` comments (Assembly, Lisp, Scheme, Clojure, Emacs Lisp).
    Semicolon { lisp: bool },
    /// `%` comments (Erlang, MATLAB/Octave).
    Percent { matlab: bool },
    /// `REM` / `::` comments (Windows Batch).
    Batch,
    /// `'` / `REM` comments (VBScript).
    VbScript,
}

/// Resolve the lexical family from a file extension (without dot, any case)
/// and a sample of the file's text (used only to disambiguate `.m`).
#[must_use]
pub(crate) fn resolve_code_family(extension: &str, sample: &str) -> CodeFamily {
    let ext = extension.trim_start_matches('.').to_ascii_lowercase();
    match ext.as_str() {
        "h" | "hpp" | "hh" | "hxx" | "cuh" => CodeFamily::CLike {
            is_header: true,
            hash_comment: false,
        },
        "php" => CodeFamily::CLike {
            is_header: false,
            hash_comment: true,
        },
        "c" | "cpp" | "cc" | "cxx" | "cs" | "java" | "kt" | "go" | "rs" | "js" | "jsx" | "mjs"
        | "cjs" | "ts" | "tsx" | "swift" | "scala" | "dart" | "cu" | "zig" | "groovy" | "proto"
        | "v" | "sv" | "glsl" | "hlsl" | "wgsl" | "mm" => CodeFamily::CLike {
            is_header: false,
            hash_comment: false,
        },
        "py" | "pyw" | "jl" => CodeFamily::HashScript {
            triple_quotes: true,
            ps_block: false,
            ruby_block: false,
        },
        "ps1" | "psm1" | "psd1" => CodeFamily::HashScript {
            triple_quotes: false,
            ps_block: true,
            ruby_block: false,
        },
        "rb" => CodeFamily::HashScript {
            triple_quotes: false,
            ps_block: false,
            ruby_block: true,
        },
        "pl" | "r" | "sh" | "bash" | "zsh" | "fish" | "ksh" | "awk" | "ex" | "exs" | "nim"
        | "cr" | "cmake" | "mk" | "tf" | "hcl" | "nix" | "graphql" | "gql" | "tcl" => {
            CodeFamily::HashScript {
                triple_quotes: false,
                ps_block: false,
                ruby_block: false,
            }
        }
        "f" | "for" | "f77" => CodeFamily::Fortran { fixed_form: true },
        "f90" | "f95" | "f03" | "f08" | "f18" => CodeFamily::Fortran { fixed_form: false },
        "pas" | "dpr" => CodeFamily::DashSqlPascal {
            pascal: true,
            brace_dash: false,
            lua_block: false,
        },
        "hs" | "elm" => CodeFamily::DashSqlPascal {
            pascal: false,
            brace_dash: true,
            lua_block: false,
        },
        "lua" => CodeFamily::DashSqlPascal {
            pascal: false,
            brace_dash: false,
            lua_block: true,
        },
        "sql" | "ada" | "adb" | "ads" | "vhdl" => CodeFamily::DashSqlPascal {
            pascal: false,
            brace_dash: false,
            lua_block: false,
        },
        "erl" | "hrl" => CodeFamily::SemicolonPercentBatch(MiscVariant::Percent { matlab: false }),
        "clj" | "cljs" | "cljc" | "lisp" | "scm" | "el" => {
            CodeFamily::SemicolonPercentBatch(MiscVariant::Semicolon { lisp: true })
        }
        "asm" | "s" => CodeFamily::SemicolonPercentBatch(MiscVariant::Semicolon { lisp: false }),
        "bat" | "cmd" => CodeFamily::SemicolonPercentBatch(MiscVariant::Batch),
        "vbs" => CodeFamily::SemicolonPercentBatch(MiscVariant::VbScript),
        "m" => detect_m_family(sample),
        // Unknown or missing extension (e.g. synthetic fuzz input): safe C-like default.
        _ => CodeFamily::CLike {
            is_header: false,
            hash_comment: false,
        },
    }
}

/// First-line content heuristic for `.m` files (Decision D1):
/// Objective-C (`CLike`) vs MATLAB/Octave (`Percent { matlab: true }`).
fn detect_m_family(sample: &str) -> CodeFamily {
    let mut objc_score = 0i32;
    let mut matlab_score = 0i32;
    for raw_line in sample
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(30)
    {
        if raw_line.starts_with("#import")
            || raw_line.starts_with("@interface")
            || raw_line.starts_with("@implementation")
            || raw_line.starts_with("@protocol")
            || raw_line.starts_with("@property")
            || raw_line.starts_with("@end")
            || raw_line.starts_with("//")
            || raw_line.starts_with("/*")
            || raw_line.contains("NSString")
            || raw_line.contains("NSObject")
        {
            objc_score += 2;
        }
        if raw_line.starts_with('%')
            || raw_line.starts_with("classdef ")
            || raw_line.starts_with("function ")
            || raw_line == "methods"
            || raw_line == "properties"
        {
            matlab_score += 2;
        }
    }
    if objc_score > matlab_score {
        CodeFamily::CLike {
            is_header: false,
            hash_comment: false,
        }
    } else {
        CodeFamily::SemicolonPercentBatch(MiscVariant::Percent { matlab: true })
    }
}

/// Structured extractor for `DocumentFormat::CodeText`.
pub(crate) struct CodeExtractor;

impl Extractor for CodeExtractor {
    fn format(&self) -> DocumentFormat {
        DocumentFormat::CodeText
    }

    fn supports(&self, format: DocumentFormat) -> bool {
        format == DocumentFormat::CodeText
    }

    fn extract(
        &self,
        input: &ExtractInput<'_>,
        limits: &ExtractLimits,
        cancel: &CancelToken,
    ) -> Result<ExtractedDocument, ExtractError> {
        let decoded = read_text_with_hint(input.path, limits, cancel, EncodingHint::Code)?;
        let total_chars = u64::try_from(decoded.text.chars().count()).unwrap_or(u64::MAX);
        let start = usize::try_from(limits.start_char).unwrap_or(usize::MAX);
        let (text, line_offset) = if start > 0 {
            let line_offset = decoded
                .text
                .chars()
                .take(start)
                .filter(|character| *character == '\n')
                .count();
            let text: String = decoded.text.chars().skip(start).collect();
            (
                Cow::Owned(text),
                u32::try_from(line_offset).unwrap_or(u32::MAX),
            )
        } else {
            (Cow::Borrowed(decoded.text.as_str()), 0)
        };

        let extension = input
            .path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("");
        let family = resolve_code_family(extension, decoded.text.as_str());

        let mut builder = Builder::new(DocumentFormat::CodeText, limits.max_chars);
        builder.set_bytes_read(decoded.bytes_read);
        builder.add_lossy_replacements(decoded.lossy_replacements);
        builder.set_chars_total(total_chars);
        builder.set_line_offset(line_offset);
        builder.set_deadline(Instant::now() + limits.deadline.mul_f64(0.85));

        let consumed = build_code(&mut builder, text.as_ref(), family, line_offset)?;
        if builder.is_truncated() {
            let advance = consumed.max(u64::from(builder.chars())).max(1);
            let next = limits.start_char.saturating_add(advance).min(total_chars);
            builder.set_next_char(next);
        }

        crate::registry::finish(builder, limits, cancel)
    }
}

/// Multi-line comment/docstring state carried across lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BlockCommentState {
    None,
    /// `/* ... */`
    SlashStar,
    /// Python/Julia `"""` or `'''`
    TripleQuote(&'static str),
    /// PowerShell `<# ... #>`
    PowerShell,
    /// Ruby `=begin ... =end`
    Ruby,
    /// Haskell/Elm `{- ... -}`
    BraceDash,
    /// Lua `--[[ ... ]]`
    Lua,
    /// Pascal `(* ... *)`
    ParenStar,
    /// Pascal `{ ... }`
    CurlyBrace,
    /// MATLAB `%{ ... %}`
    PercentBrace,
}

/// Line-level classification produced by the 5-family scanner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CodeLineKind {
    Comment,
    Declaration { level: u8 },
    Body,
}

/// Stateful line classifier shared between structured extraction (Wave 2) and
/// semantic distillation (Wave 3).
pub(crate) struct CodeScanner {
    family: CodeFamily,
    in_comment: BlockCommentState,
}

impl CodeScanner {
    pub(crate) fn new(family: CodeFamily) -> Self {
        Self {
            family,
            in_comment: BlockCommentState::None,
        }
    }

    /// Classify one source line (without trailing `\r`/`\n`), updating
    /// multi-line comment state.
    pub(crate) fn classify_line(&mut self, raw_line: &str) -> CodeLineKind {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            return CodeLineKind::Body;
        }

        // 1. Continue an open multi-line comment or docstring.
        if self.in_comment != BlockCommentState::None {
            if self.closes_block_comment(trimmed) {
                self.in_comment = BlockCommentState::None;
            }
            return CodeLineKind::Comment;
        }

        // 2. Check for block-comment / docstring openers or full-line comments.
        if let Some(opened) = self.opens_block_comment(trimmed) {
            if !self.closes_on_same_line(trimmed, opened) {
                self.in_comment = opened;
            }
            return CodeLineKind::Comment;
        }
        if self.is_line_comment(raw_line, trimmed) {
            return CodeLineKind::Comment;
        }

        // 3. Check for top-level or member declarations.
        if let Some(level) = self.declaration_level(raw_line, trimmed) {
            return CodeLineKind::Declaration { level };
        }

        CodeLineKind::Body
    }

    fn closes_block_comment(&self, trimmed: &str) -> bool {
        match self.in_comment {
            BlockCommentState::None => false,
            BlockCommentState::SlashStar => trimmed.contains("*/"),
            BlockCommentState::TripleQuote(delim) => trimmed.contains(delim),
            BlockCommentState::PowerShell => trimmed.contains("#>"),
            BlockCommentState::Ruby => trimmed == "=end" || trimmed.starts_with("=end "),
            BlockCommentState::BraceDash => trimmed.contains("-}"),
            BlockCommentState::Lua => trimmed.contains("]]"),
            BlockCommentState::ParenStar => trimmed.contains("*)"),
            BlockCommentState::CurlyBrace => trimmed.contains('}'),
            BlockCommentState::PercentBrace => trimmed.contains("%}"),
        }
    }

    fn opens_block_comment(&self, trimmed: &str) -> Option<BlockCommentState> {
        match self.family {
            CodeFamily::CLike { .. } => {
                if trimmed.starts_with("/*") {
                    Some(BlockCommentState::SlashStar)
                } else {
                    None
                }
            }
            CodeFamily::HashScript {
                triple_quotes,
                ps_block,
                ruby_block,
            } => {
                if triple_quotes && trimmed.starts_with("\"\"\"") {
                    Some(BlockCommentState::TripleQuote("\"\"\""))
                } else if triple_quotes && trimmed.starts_with("'''") {
                    Some(BlockCommentState::TripleQuote("'''"))
                } else if ps_block && trimmed.starts_with("<#") {
                    Some(BlockCommentState::PowerShell)
                } else if ruby_block && (trimmed == "=begin" || trimmed.starts_with("=begin ")) {
                    Some(BlockCommentState::Ruby)
                } else {
                    None
                }
            }
            CodeFamily::Fortran { .. } => None,
            CodeFamily::DashSqlPascal {
                pascal,
                brace_dash,
                lua_block,
            } => {
                if trimmed.starts_with("/*") {
                    Some(BlockCommentState::SlashStar)
                } else if brace_dash && trimmed.starts_with("{-") {
                    Some(BlockCommentState::BraceDash)
                } else if lua_block && trimmed.starts_with("--[[") {
                    Some(BlockCommentState::Lua)
                } else if pascal && trimmed.starts_with("(*") {
                    Some(BlockCommentState::ParenStar)
                } else if pascal && trimmed.starts_with('{') && !trimmed.starts_with("{$") {
                    Some(BlockCommentState::CurlyBrace)
                } else {
                    None
                }
            }
            CodeFamily::SemicolonPercentBatch(MiscVariant::Percent { matlab: true }) => {
                if trimmed.starts_with("%{") {
                    Some(BlockCommentState::PercentBrace)
                } else {
                    None
                }
            }
            CodeFamily::SemicolonPercentBatch(_) => None,
        }
    }

    fn closes_on_same_line(&self, trimmed: &str, state: BlockCommentState) -> bool {
        match state {
            BlockCommentState::None => true,
            BlockCommentState::SlashStar => {
                trimmed.get(2..).is_some_and(|rest| rest.contains("*/"))
            }
            BlockCommentState::TripleQuote(delim) => {
                trimmed.get(3..).is_some_and(|rest| rest.contains(delim))
            }
            BlockCommentState::PowerShell => {
                trimmed.get(2..).is_some_and(|rest| rest.contains("#>"))
            }
            BlockCommentState::Ruby => false,
            BlockCommentState::BraceDash => {
                trimmed.get(2..).is_some_and(|rest| rest.contains("-}"))
            }
            BlockCommentState::Lua => trimmed.get(4..).is_some_and(|rest| rest.contains("]]")),
            BlockCommentState::ParenStar => {
                trimmed.get(2..).is_some_and(|rest| rest.contains("*)"))
            }
            BlockCommentState::CurlyBrace => {
                trimmed.get(1..).is_some_and(|rest| rest.contains('}'))
            }
            BlockCommentState::PercentBrace => {
                trimmed.get(2..).is_some_and(|rest| rest.contains("%}"))
            }
        }
    }

    fn is_line_comment(&self, raw_line: &str, trimmed: &str) -> bool {
        match self.family {
            CodeFamily::CLike { hash_comment, .. } => {
                trimmed.starts_with("//") || (hash_comment && trimmed.starts_with('#'))
            }
            CodeFamily::HashScript { .. } => trimmed.starts_with('#'),
            CodeFamily::Fortran { fixed_form } => {
                if trimmed.starts_with('!') {
                    return true;
                }
                if fixed_form {
                    matches!(raw_line.as_bytes().first(), Some(b'C' | b'c' | b'*' | b'!'))
                } else {
                    false
                }
            }
            CodeFamily::DashSqlPascal { pascal, .. } => {
                trimmed.starts_with("--") || (pascal && trimmed.starts_with("//"))
            }
            CodeFamily::SemicolonPercentBatch(variant) => match variant {
                MiscVariant::Semicolon { .. } => trimmed.starts_with(';'),
                MiscVariant::Percent { .. } => trimmed.starts_with('%'),
                MiscVariant::Batch => {
                    trimmed.starts_with("::")
                        || starts_with_keyword_ci(trimmed, "rem")
                        || starts_with_keyword_ci(trimmed.trim_start_matches('@'), "rem")
                }
                MiscVariant::VbScript => {
                    trimmed.starts_with('\'') || starts_with_keyword_ci(trimmed, "rem")
                }
            },
        }
    }

    fn declaration_level(&self, raw_line: &str, trimmed: &str) -> Option<u8> {
        match self.family {
            CodeFamily::CLike { is_header, .. } => {
                classify_clike_declaration(raw_line, trimmed, is_header)
            }
            CodeFamily::HashScript { .. } => classify_hash_declaration(trimmed),
            CodeFamily::Fortran { .. } => classify_fortran_declaration(trimmed),
            CodeFamily::DashSqlPascal { pascal, .. } => {
                classify_dash_sql_pascal_declaration(trimmed, pascal)
            }
            CodeFamily::SemicolonPercentBatch(variant) => {
                classify_misc_declaration(raw_line, trimmed, variant)
            }
        }
    }
}

fn build_code(
    builder: &mut Builder,
    text: &str,
    family: CodeFamily,
    line_offset: u32,
) -> Result<u64, ExtractError> {
    let mut scanner = CodeScanner::new(family);
    let mut consumed = 0u64;
    let mut physical_line = i64::from(line_offset);

    for raw_line in text.split_inclusive('\n') {
        physical_line = physical_line.saturating_add(1);
        let line_chars = u64::try_from(raw_line.chars().count()).unwrap_or(u64::MAX);
        let line = strip_line_ending(raw_line);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            consumed = consumed.saturating_add(line_chars);
            continue;
        }

        let kind = match scanner.classify_line(line) {
            CodeLineKind::Comment => BlockKind::Paragraph,
            CodeLineKind::Declaration { level } => BlockKind::Heading { level },
            CodeLineKind::Body => BlockKind::Code,
        };
        let before = builder.chars();
        builder.block(
            kind,
            Some(Locator::Line {
                line: physical_line,
            }),
            None,
            trimmed,
        )?;
        if builder.is_truncated() {
            let accepted = accepted_chars(before, builder.chars());
            consumed = consumed.saturating_add(partial_line_advance(raw_line, trimmed, accepted));
            break;
        }
        consumed = consumed.saturating_add(line_chars);
    }

    Ok(consumed)
}

/// True when `text` starts with ASCII keyword `kw` (case-insensitive) followed
/// by end-of-string or a non-identifier character.
fn starts_with_keyword_ci(text: &str, kw: &str) -> bool {
    let bytes = text.as_bytes();
    let kw_bytes = kw.as_bytes();
    if bytes.len() < kw_bytes.len() {
        return false;
    }
    if !bytes[..kw_bytes.len()].eq_ignore_ascii_case(kw_bytes) {
        return false;
    }
    bytes
        .get(kw_bytes.len())
        .is_none_or(|b| !(b.is_ascii_alphanumeric() || *b == b'_'))
}

/// Strip leading C-like visibility / storage / async modifiers.
fn strip_clike_modifiers(mut s: &str) -> &str {
    const MODIFIERS: &[&str] = &[
        "pub(crate)",
        "pub(super)",
        "pub",
        "public",
        "private",
        "protected",
        "internal",
        "export",
        "default",
        "static",
        "async",
        "unsafe",
        "extern",
        "const",
        "final",
        "abstract",
        "sealed",
        "open",
        "override",
        "virtual",
        "inline",
        "constexpr",
        "template",
        "suspend",
        "__global__",
        "__device__",
        "__host__",
    ];
    loop {
        let trimmed = s.trim_start();
        let mut matched = false;
        for modifier in MODIFIERS {
            if let Some(rest) = trimmed.strip_prefix(modifier)
                && rest
                    .as_bytes()
                    .first()
                    .is_some_and(|b| b.is_ascii_whitespace() || *b == b'<')
            {
                // Skip simple `template<...>` parameter list if present.
                if *modifier == "template" && rest.trim_start().starts_with('<') {
                    if let Some(close) = rest.find('>') {
                        s = &rest[close + 1..];
                        matched = true;
                        break;
                    }
                    return trimmed;
                }
                s = rest;
                matched = true;
                break;
            }
        }
        if !matched {
            return trimmed;
        }
    }
}

fn classify_clike_declaration(raw_line: &str, trimmed: &str, is_header: bool) -> Option<u8> {
    // Preprocessor directives (except Objective-C `@interface` etc.) are body.
    if trimmed.starts_with('#') {
        return None;
    }
    // Objective-C declarations.
    if trimmed.starts_with("@interface ")
        || trimmed.starts_with("@implementation ")
        || trimmed.starts_with("@protocol ")
    {
        return Some(1);
    }
    if (trimmed.starts_with("- (") || trimmed.starts_with("+ ("))
        && (trimmed.ends_with('{') || is_header || !trimmed.ends_with(';'))
    {
        return Some(2);
    }

    let rest = strip_clike_modifiers(trimmed);

    // Level 1: type / module / container declarations.
    for kw in [
        "class",
        "struct",
        "enum",
        "interface",
        "trait",
        "impl",
        "mod",
        "module",
        "namespace",
        "package",
        "protocol",
        "record",
        "object",
        "union",
        "message",
        "service",
    ] {
        if starts_with_keyword_ci(rest, kw) {
            // Avoid `return struct ...` or statements ending in `;` unless header/mod/package.
            if !trimmed.ends_with(';') || is_header || kw == "mod" || kw == "package" {
                return Some(1);
            }
        }
    }

    // Level 2: keyword-introduced functions/methods.
    for kw in ["fn", "func", "function", "fun", "def", "sub", "kernel"] {
        if starts_with_keyword_ci(rest, kw) {
            return Some(2);
        }
    }

    // Level 2: C / C++ / Java / C# / GLSL / CUDA function definitions or header prototypes.
    // Must not be a control-flow keyword or assignment.
    let indented = raw_line.starts_with(' ') || raw_line.starts_with('\t');
    let first_word = rest
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()
        .unwrap_or("");
    if matches!(
        first_word,
        "" | "if"
            | "else"
            | "for"
            | "while"
            | "switch"
            | "case"
            | "return"
            | "catch"
            | "throw"
            | "new"
            | "delete"
            | "sizeof"
            | "typeof"
            | "assert"
            | "print"
            | "printf"
            | "fprintf"
            | "using"
            | "typedef"
            | "import"
    ) {
        return None;
    }

    if let Some(paren) = rest.find('(') {
        let before_paren = rest[..paren].trim();
        // Must look like `<return_type> <name>` (at least two tokens, no `=`, no `.`, no `->` call).
        let has_type_and_name = before_paren.split_whitespace().count() >= 2
            && !before_paren.contains('=')
            && !before_paren.contains('.')
            && !before_paren.contains("->");
        let looks_like_def = trimmed.ends_with('{')
            || (!indented && trimmed.ends_with(')'))
            || (is_header && trimmed.ends_with(';'));
        if has_type_and_name && looks_like_def {
            return Some(2);
        }
    }

    None
}

fn classify_hash_declaration(trimmed: &str) -> Option<u8> {
    let rest = trimmed
        .strip_prefix("async ")
        .or_else(|| trimmed.strip_prefix("export "))
        .unwrap_or(trimmed)
        .trim_start();

    for kw in [
        "class",
        "module",
        "defmodule",
        "struct",
        "type",
        "interface",
        "enum",
        "schema",
        "resource",
        "data",
        "provider",
        "object",
    ] {
        if starts_with_keyword_ci(rest, kw) {
            return Some(1);
        }
    }

    for kw in [
        "def", "defp", "defmacro", "function", "func", "sub", "proc", "macro", "fn", "filter",
    ] {
        if starts_with_keyword_ci(rest, kw) {
            return Some(2);
        }
    }

    // POSIX shell `name() {` or `name () {`.
    if let Some(paren) = trimmed.find("()") {
        let name = trimmed[..paren].trim();
        if !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            && trimmed[paren + 2..].trim_start().starts_with('{')
        {
            return Some(2);
        }
    }

    // R `name <- function(...)`.
    if trimmed.contains("<- function(") || trimmed.contains("= function(") {
        return Some(2);
    }

    None
}

fn classify_fortran_declaration(trimmed: &str) -> Option<u8> {
    // Strip common Fortran prefixes (`PURE`, `ELEMENTAL`, `RECURSIVE`, `IMPURE`,
    // `MODULE`, or return-type specifiers before `FUNCTION`).
    let upper = trimmed.to_ascii_uppercase();
    if upper.starts_with("END ")
        || upper == "END"
        || upper.starts_with("ENDFUNCTION")
        || upper.starts_with("ENDSUBROUTINE")
        || upper.starts_with("ENDMODULE")
        || upper.starts_with("ENDPROGRAM")
        || upper.starts_with("ENDTYPE")
    {
        return None;
    }

    for kw in ["PROGRAM", "MODULE", "SUBMODULE", "BLOCK DATA"] {
        if starts_with_keyword_ci(&upper, kw) {
            // `MODULE PROCEDURE` is a member binding, not a module header.
            if kw == "MODULE" && upper.contains("PROCEDURE") {
                return Some(2);
            }
            return Some(1);
        }
    }
    // `TYPE :: foo` or `TYPE, EXTENDS(bar) :: foo` or `TYPE foo` (not `TYPE(foo)` variable decl).
    if starts_with_keyword_ci(&upper, "TYPE")
        && !upper.starts_with("TYPE(")
        && !upper.starts_with("TYPE (")
    {
        return Some(1);
    }

    // `SUBROUTINE`, `FUNCTION`, `ENTRY` (possibly preceded by `PURE`, `RECURSIVE`, `INTEGER`, `REAL*8`, etc.).
    let tokens: Vec<&str> = upper.split_whitespace().collect();
    if tokens.iter().any(|tok| {
        *tok == "SUBROUTINE"
            || *tok == "FUNCTION"
            || *tok == "ENTRY"
            || tok.starts_with("SUBROUTINE(")
            || tok.starts_with("FUNCTION(")
    }) {
        // Guard against comments/calls like `CALL SUBROUTINE_X` (already excluded by exact token match)
        // or `INTERFACE` / `USE` lines.
        if !matches!(
            tokens.first().copied(),
            Some("USE" | "CALL" | "PRINT" | "WRITE")
        ) {
            return Some(2);
        }
    }

    None
}

fn classify_dash_sql_pascal_declaration(trimmed: &str, pascal: bool) -> Option<u8> {
    let upper = trimmed.to_ascii_uppercase();

    // SQL DDL declarations.
    if upper.starts_with("CREATE ") {
        if upper.contains(" FUNCTION ")
            || upper.contains(" PROCEDURE ")
            || upper.contains(" TRIGGER ")
        {
            return Some(2);
        }
        if upper.contains(" TABLE ")
            || upper.contains(" VIEW ")
            || upper.contains(" SCHEMA ")
            || upper.contains(" TYPE ")
            || upper.contains(" PACKAGE ")
            || upper.contains(" INDEX ")
        {
            return Some(1);
        }
    }

    // Ada / VHDL / Haskell / Elm / Pascal containers.
    for kw in [
        "MODULE",
        "PACKAGE",
        "ENTITY",
        "ARCHITECTURE",
        "UNIT",
        "PROGRAM",
        "CLASS",
        "DATA",
        "NEWTYPE",
    ] {
        if starts_with_keyword_ci(&upper, kw) {
            return Some(1);
        }
    }

    // Lua / Ada / Pascal / VHDL functions and procedures.
    if starts_with_keyword_ci(&upper, "FUNCTION")
        || starts_with_keyword_ci(&upper, "LOCAL FUNCTION")
        || starts_with_keyword_ci(&upper, "PROCEDURE")
        || (pascal
            && (starts_with_keyword_ci(&upper, "CONSTRUCTOR")
                || starts_with_keyword_ci(&upper, "DESTRUCTOR")))
    {
        return Some(2);
    }

    None
}

fn classify_misc_declaration(raw_line: &str, trimmed: &str, variant: MiscVariant) -> Option<u8> {
    match variant {
        MiscVariant::Percent { matlab } => {
            if matlab {
                if starts_with_keyword_ci(trimmed, "classdef") {
                    return Some(1);
                }
                if starts_with_keyword_ci(trimmed, "function") {
                    return Some(2);
                }
            } else {
                // Erlang
                if trimmed.starts_with("-module(") || trimmed.starts_with("-behaviour(") {
                    return Some(1);
                }
                // Top-level Erlang function clause: `foo(Bar) ->`
                if !raw_line.starts_with(' ')
                    && !raw_line.starts_with('\t')
                    && !trimmed.starts_with('-')
                    && trimmed.contains('(')
                    && trimmed.contains("->")
                {
                    return Some(2);
                }
            }
            None
        }
        MiscVariant::Semicolon { lisp } => {
            if lisp {
                if trimmed.starts_with("(ns ")
                    || trimmed.starts_with("(defprotocol ")
                    || trimmed.starts_with("(defrecord ")
                    || trimmed.starts_with("(deftype ")
                    || trimmed.starts_with("(defstruct ")
                    || trimmed.starts_with("(defclass ")
                {
                    return Some(1);
                }
                if trimmed.starts_with("(defn ")
                    || trimmed.starts_with("(defn- ")
                    || trimmed.starts_with("(defmacro ")
                    || trimmed.starts_with("(defun ")
                    || trimmed.starts_with("(define ")
                {
                    return Some(2);
                }
            } else {
                // Assembly top-level label `my_func:` or `.globl` / `PROC`
                let upper = trimmed.to_ascii_uppercase();
                if upper.starts_with(".SECTION ") || upper.starts_with("SECTION ") {
                    return Some(1);
                }
                if !raw_line.starts_with(' ')
                    && !raw_line.starts_with('\t')
                    && trimmed.ends_with(':')
                    && trimmed.len() > 1
                    && !trimmed.contains(' ')
                {
                    return Some(2);
                }
                if upper.contains(" PROC") {
                    return Some(2);
                }
            }
            None
        }
        MiscVariant::Batch => {
            if trimmed.starts_with(':') && !trimmed.starts_with("::") && trimmed.len() > 1 {
                Some(2)
            } else {
                None
            }
        }
        MiscVariant::VbScript => {
            if starts_with_keyword_ci(trimmed, "class") {
                return Some(1);
            }
            let rest = if starts_with_keyword_ci(trimmed, "public") {
                trimmed[6..].trim_start()
            } else if starts_with_keyword_ci(trimmed, "private") {
                trimmed[7..].trim_start()
            } else {
                trimmed
            };
            if starts_with_keyword_ci(rest, "function")
                || starts_with_keyword_ci(rest, "sub")
                || starts_with_keyword_ci(rest, "property")
            {
                return Some(2);
            }
            None
        }
    }
}

/// Split compound identifiers in `text` into space-separated words.
///
/// `camelCase`, `PascalCase`, `snake_case`, and `kebab-case` become separate
/// words so a natural-language embedder can match a symbol name against a
/// multilingual query (ADR-0075). Non-identifier text, punctuation, and
/// whitespace are preserved; digits stay attached to the word they follow
/// (`u32` is one token). The function is pure and deterministic.
#[must_use]
pub fn split_identifiers(text: &str) -> String {
    let characters: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + text.len() / 4);
    let mut token = String::new();
    let mut index = 0;
    while index < characters.len() {
        let character = characters[index];
        if is_identifier_character(character) {
            token.push(character);
            index += 1;
            continue;
        }
        if character == '-'
            && !token.is_empty()
            && characters
                .get(index + 1)
                .is_some_and(|next| is_identifier_character(*next))
        {
            // A kebab-case separator only when it joins two identifier parts.
            token.push('-');
            index += 1;
            continue;
        }
        flush_identifier_token(&mut token, &mut out);
        out.push(character);
        index += 1;
    }
    flush_identifier_token(&mut token, &mut out);
    out
}

fn is_identifier_character(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

fn flush_identifier_token(token: &mut String, out: &mut String) {
    if token.is_empty() {
        return;
    }
    let mut first_word = true;
    for part in token.split(['_', '-']) {
        if part.is_empty() {
            continue;
        }
        let characters: Vec<char> = part.chars().collect();
        let mut start = 0;
        for index in 1..characters.len() {
            let previous = characters[index - 1];
            let current = characters[index];
            let next = characters.get(index + 1).copied();
            // Lowercase/digit -> uppercase starts a new word; an uppercase run
            // followed by a lowercase letter ends the acronym (`HTTPServer`).
            let boundary = current.is_uppercase()
                && (previous.is_lowercase()
                    || previous.is_ascii_digit()
                    || (previous.is_uppercase() && next.is_some_and(char::is_lowercase)));
            if boundary {
                push_identifier_word(&characters[start..index], &mut first_word, out);
                start = index;
            }
        }
        push_identifier_word(&characters[start..], &mut first_word, out);
    }
    token.clear();
}

fn push_identifier_word(word: &[char], first_word: &mut bool, out: &mut String) {
    if word.is_empty() {
        return;
    }
    if !*first_word {
        out.push(' ');
    }
    out.extend(word);
    *first_word = false;
}

/// Distil one code passage into the text a text embedder sees (ADR-0075).
///
/// The result contains the in-document `heading_path` (identifier-split), then
/// the passage's comments/docstrings (with comment delimiters stripped and
/// identifiers split) and declaration lines in source order. Bodies, braces,
/// imports, and other boilerplate are omitted. `None` means the passage carries
/// no semantic signal and the semantic lane must not embed it (the caller
/// applies the passage-0 fallback for a whole uncommented file).
///
/// The function receives only the extension, the in-document heading path, and
/// the passage text: the file name, folder path, and extension never enter the
/// output (SPEC-0008-R18).
#[must_use]
pub fn distill_code_embedding_input(
    extension: &str,
    heading_path: Option<&str>,
    text: &str,
) -> Option<String> {
    let family = resolve_code_family(extension, text);
    let mut scanner = CodeScanner::new(family);
    distill_passage_with_scanner(&mut scanner, family, heading_path, text)
}

/// Distil all passages of one code file in order (ADR-0075).
///
/// Unlike calling [`distill_code_embedding_input`] on each passage in isolation,
/// this resolves the lexical family once from the file's opening passage (so
/// `.m` files stay consistently classified as Objective-C or MATLAB across
/// later passages) and carries multi-line block-comment state across chunk
/// boundaries.
#[must_use]
pub fn distill_code_passages(
    extension: &str,
    passages: &[(Option<&str>, &str)],
) -> Vec<Option<String>> {
    let sample = passages.first().map_or("", |(_, text)| *text);
    let family = resolve_code_family(extension, sample);
    let mut scanner = CodeScanner::new(family);
    passages
        .iter()
        .map(|(heading_path, text)| {
            distill_passage_with_scanner(&mut scanner, family, *heading_path, text)
        })
        .collect()
}

fn distill_passage_with_scanner(
    scanner: &mut CodeScanner,
    family: CodeFamily,
    heading_path: Option<&str>,
    text: &str,
) -> Option<String> {
    let mut signals: Vec<String> = Vec::new();
    for raw_line in text.split_inclusive('\n') {
        let line = strip_line_ending(raw_line);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        match scanner.classify_line(line) {
            CodeLineKind::Comment => {
                let cleaned = strip_comment_markers(line, trimmed, family);
                if cleaned.chars().any(char::is_alphanumeric) {
                    signals.push(split_identifiers(cleaned));
                }
            }
            CodeLineKind::Declaration { .. } => {
                signals.push(split_identifiers(trimmed));
            }
            CodeLineKind::Body => {}
        }
    }
    if signals.is_empty() {
        return None;
    }
    let mut out = String::new();
    if let Some(heading) = heading_path
        .map(str::trim)
        .filter(|heading| !heading.is_empty())
    {
        out.push_str(&split_identifiers(heading));
        out.push('\n');
    }
    for (index, signal) in signals.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(signal);
    }
    Some(out)
}

/// Remove leading and trailing comment delimiters so the embedder sees clean
/// natural-language prose instead of syntax noise (`//`, `/*`, `*`, `#`, `--`).
fn strip_comment_markers<'a>(raw_line: &'a str, trimmed: &'a str, family: CodeFamily) -> &'a str {
    let mut s = trimmed;
    match family {
        CodeFamily::CLike { hash_comment, .. } => {
            if let Some(rest) = s.strip_prefix("/*") {
                s = rest;
            } else if let Some(rest) = s.strip_prefix("///") {
                s = rest;
            } else if let Some(rest) = s.strip_prefix("//!") {
                s = rest;
            } else if let Some(rest) = s.strip_prefix("//") {
                s = rest;
            } else if hash_comment && let Some(rest) = s.strip_prefix('#') {
                s = rest;
            }
            if let Some(rest) = s.strip_suffix("*/") {
                s = rest;
            }
            s = s.trim_start_matches('*');
        }
        CodeFamily::HashScript {
            triple_quotes,
            ps_block,
            ruby_block,
        } => {
            if triple_quotes {
                if let Some(rest) = s.strip_prefix("\"\"\"") {
                    s = rest;
                } else if let Some(rest) = s.strip_prefix("'''") {
                    s = rest;
                }
                if let Some(rest) = s.strip_suffix("\"\"\"") {
                    s = rest;
                } else if let Some(rest) = s.strip_suffix("'''") {
                    s = rest;
                }
            }
            if ps_block {
                if let Some(rest) = s.strip_prefix("<#") {
                    s = rest;
                }
                if let Some(rest) = s.strip_suffix("#>") {
                    s = rest;
                }
            }
            if ruby_block && (s == "=begin" || s == "=end") {
                return "";
            }
            s = s.trim_start_matches('#');
        }
        CodeFamily::Fortran { fixed_form } => {
            if let Some(rest) = s.strip_prefix('!') {
                s = rest;
            } else if fixed_form
                && matches!(raw_line.as_bytes().first(), Some(b'C' | b'c' | b'*' | b'!'))
            {
                s = &raw_line[1..];
            }
        }
        CodeFamily::DashSqlPascal {
            pascal,
            brace_dash,
            lua_block,
        } => {
            if lua_block {
                if let Some(rest) = s.strip_prefix("--[[") {
                    s = rest;
                }
                if let Some(rest) = s.strip_suffix("]]") {
                    s = rest;
                }
            }
            if brace_dash {
                if let Some(rest) = s.strip_prefix("{-") {
                    s = rest;
                }
                if let Some(rest) = s.strip_suffix("-}") {
                    s = rest;
                }
            }
            if pascal {
                if let Some(rest) = s.strip_prefix("(*") {
                    s = rest;
                } else if let Some(rest) = s.strip_prefix('{') {
                    s = rest;
                } else if let Some(rest) = s.strip_prefix("//") {
                    s = rest;
                }
                if let Some(rest) = s.strip_suffix("*)") {
                    s = rest;
                } else if let Some(rest) = s.strip_suffix('}') {
                    s = rest;
                }
            }
            if let Some(rest) = s.strip_prefix("/*") {
                s = rest;
            }
            if let Some(rest) = s.strip_suffix("*/") {
                s = rest;
            }
            s = s.trim_start_matches('-').trim_start_matches('*');
        }
        CodeFamily::SemicolonPercentBatch(variant) => match variant {
            MiscVariant::Semicolon { .. } => {
                s = s.trim_start_matches(';');
            }
            MiscVariant::Percent { matlab } => {
                if matlab {
                    if let Some(rest) = s.strip_prefix("%{") {
                        s = rest;
                    }
                    if let Some(rest) = s.strip_suffix("%}") {
                        s = rest;
                    }
                }
                s = s.trim_start_matches('%');
            }
            MiscVariant::Batch => {
                let no_at = s.trim_start_matches('@');
                if let Some(rest) = s.strip_prefix("::") {
                    s = rest;
                } else if starts_with_keyword_ci(no_at, "rem") {
                    s = &no_at[3..];
                }
            }
            MiscVariant::VbScript => {
                if let Some(rest) = s.strip_prefix('\'') {
                    s = rest;
                } else if starts_with_keyword_ci(s, "rem") {
                    s = &s[3..];
                }
            }
        },
    }
    s.trim()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use seeky_core::FileClass;
    use std::path::PathBuf;

    struct Scratch {
        dir: PathBuf,
    }

    impl Scratch {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("seeky-code-test-{}-{label}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("temp dir");
            Self { dir }
        }

        fn write(&self, name: &str, content: &str) -> PathBuf {
            let path = self.dir.join(name);
            std::fs::write(&path, content).expect("write");
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn extract_code(path: &std::path::Path) -> ExtractedDocument {
        let extractor = CodeExtractor;
        let limits = ExtractLimits::for_format(DocumentFormat::CodeText);
        let input = ExtractInput {
            path,
            format: DocumentFormat::CodeText,
            class: FileClass::Code,
        };
        extractor
            .extract(&input, &limits, &CancelToken::new())
            .expect("extracted")
    }

    fn block_kinds_and_text(doc: &ExtractedDocument) -> Vec<(BlockKind, String)> {
        let chars: Vec<char> = doc.text.chars().collect();
        doc.blocks
            .iter()
            .map(|b| {
                let s: String = chars[b.span.start as usize..b.span.end as usize]
                    .iter()
                    .collect();
                (b.kind, s)
            })
            .collect()
    }

    #[test]
    fn code_extractor_classifies_comments_and_declarations_across_five_families() {
        let scratch = Scratch::new("five-families");

        // 1. C-like (C++ + header + PHP + Objective-C .m)
        let cpp = scratch.write(
            "invoice.cpp",
            "// Computes invoice totals\n/* Multi-line\n   doc comment */\nclass InvoiceCalculator {\n    double computeTotal(int count) {\n        return count * 10.0;\n    }\n};\n",
        );
        let doc = extract_code(&cpp);
        let items = block_kinds_and_text(&doc);
        assert_eq!(items[0].0, BlockKind::Paragraph);
        assert_eq!(items[1].0, BlockKind::Paragraph);
        assert_eq!(items[2].0, BlockKind::Paragraph);
        assert_eq!(items[3].0, BlockKind::Heading { level: 1 });
        assert_eq!(items[4].0, BlockKind::Heading { level: 2 });
        assert_eq!(items[5].0, BlockKind::Code);

        let header = scratch.write(
            "math.h",
            "// Header prototype\ndouble fast_fft(const double* x, int n);\n",
        );
        let hdoc = extract_code(&header);
        assert_eq!(hdoc.blocks[0].kind, BlockKind::Paragraph);
        assert_eq!(hdoc.blocks[1].kind, BlockKind::Heading { level: 2 });

        let php = scratch.write(
            "cpf.php",
            "# Valida CPF\nclass CpfValidator {\nfunction validarCpf($cpf) {\nreturn true;\n}\n}\n",
        );
        let pdoc = extract_code(&php);
        assert_eq!(pdoc.blocks[0].kind, BlockKind::Paragraph);
        assert_eq!(pdoc.blocks[1].kind, BlockKind::Heading { level: 1 });
        assert_eq!(pdoc.blocks[2].kind, BlockKind::Heading { level: 2 });
        assert_eq!(pdoc.blocks[3].kind, BlockKind::Code);

        // 2. Hash/Script (Python + Shell)
        let py = scratch.write(
            "etl.py",
            "# ETL pipeline\nclass DataLoader:\n    \"\"\"\n    Loads CSV records.\n    \"\"\"\n    def load_records(self, path):\n        return []\n",
        );
        let pydoc = extract_code(&py);
        let py_kinds: Vec<BlockKind> = pydoc.blocks.iter().map(|b| b.kind).collect();
        assert_eq!(
            py_kinds,
            vec![
                BlockKind::Paragraph,
                BlockKind::Heading { level: 1 },
                BlockKind::Paragraph,
                BlockKind::Paragraph,
                BlockKind::Paragraph,
                BlockKind::Heading { level: 2 },
                BlockKind::Code,
            ]
        );

        let sh = scratch.write(
            "deploy.sh",
            "#!/usr/bin/env bash\n# Deploy helper\nrun_backup() {\n  echo ok\n}\n",
        );
        let shdoc = extract_code(&sh);
        assert_eq!(shdoc.blocks[0].kind, BlockKind::Paragraph);
        assert_eq!(shdoc.blocks[1].kind, BlockKind::Paragraph);
        assert_eq!(shdoc.blocks[2].kind, BlockKind::Heading { level: 2 });
        assert_eq!(shdoc.blocks[3].kind, BlockKind::Code);

        // 4. Dash/SQL/Pascal
        let sql = scratch.write(
            "billing.sql",
            "-- Monthly billing view\nCREATE VIEW monthly_totals AS\nSELECT sum(amount) FROM invoices;\n",
        );
        let sqldoc = extract_code(&sql);
        assert_eq!(sqldoc.blocks[0].kind, BlockKind::Paragraph);
        assert_eq!(sqldoc.blocks[1].kind, BlockKind::Heading { level: 1 });
        assert_eq!(sqldoc.blocks[2].kind, BlockKind::Code);

        // 5. Semicolon/Percent/Batch + `.m` heuristic (Objective-C vs MATLAB)
        let matlab = scratch.write(
            "signal.m",
            "% Fourier filter\nfunction y = apply_filter(x)\n  y = fft(x);\nend\n",
        );
        let mdoc = extract_code(&matlab);
        assert_eq!(mdoc.blocks[0].kind, BlockKind::Paragraph);
        assert_eq!(mdoc.blocks[1].kind, BlockKind::Heading { level: 2 });
        assert_eq!(mdoc.blocks[2].kind, BlockKind::Code);

        let objc = scratch.write(
            "widget.m",
            "#import <Foundation/Foundation.h>\n// Widget controller\n@implementation WidgetController\n- (void)refreshView {\n  return;\n}\n@end\n",
        );
        let odoc = extract_code(&objc);
        assert_eq!(odoc.blocks[0].kind, BlockKind::Code);
        assert_eq!(odoc.blocks[1].kind, BlockKind::Paragraph);
        assert_eq!(odoc.blocks[2].kind, BlockKind::Heading { level: 1 });
        assert_eq!(odoc.blocks[3].kind, BlockKind::Heading { level: 2 });

        let clj = scratch.write(
            "core.clj",
            "; Tax rules\n(ns app.tax)\n(defn calc-icms [v]\n  (* v 0.18))\n",
        );
        let cljdoc = extract_code(&clj);
        assert_eq!(cljdoc.blocks[0].kind, BlockKind::Paragraph);
        assert_eq!(cljdoc.blocks[1].kind, BlockKind::Heading { level: 1 });
        assert_eq!(cljdoc.blocks[2].kind, BlockKind::Heading { level: 2 });
        assert_eq!(cljdoc.blocks[3].kind, BlockKind::Code);
    }

    #[test]
    fn fortran_fixed_and_free_form_comments_and_subroutines_are_classified() {
        let scratch = Scratch::new("fortran");

        // Fixed-form .f77: column 1 C / c / * are full-line comments.
        let f77 = scratch.write(
            "integral.f77",
            "C     NUMERICAL INTEGRATION ROUTINE\n*     TRAPEZOIDAL RULE\n      PROGRAM INTEGRAL\n      CALL TRAPZ(A, B)\n      END\n      SUBROUTINE TRAPZ(A, B)\n      REAL A, B\n      END\n",
        );
        let doc77 = extract_code(&f77);
        let kinds77: Vec<BlockKind> = doc77.blocks.iter().map(|b| b.kind).collect();
        assert_eq!(
            kinds77,
            vec![
                BlockKind::Paragraph,
                BlockKind::Paragraph,
                BlockKind::Heading { level: 1 },
                BlockKind::Code,
                BlockKind::Code,
                BlockKind::Heading { level: 2 },
                BlockKind::Code,
                BlockKind::Code,
            ]
        );

        // Free-form .f90: `!` comments, MODULE, TYPE, PURE FUNCTION.
        let f90 = scratch.write(
            "solver.f90",
            "! Linear algebra module\nmodule linear_solver\n  type :: matrix_t\n    integer :: n\n  end type\n  pure function dot_product_fast(a, b) result(res)\n    res = sum(a * b)\n  end function\nend module\n",
        );
        let doc90 = extract_code(&f90);
        let kinds90: Vec<BlockKind> = doc90.blocks.iter().map(|b| b.kind).collect();
        assert_eq!(
            kinds90,
            vec![
                BlockKind::Paragraph,
                BlockKind::Heading { level: 1 },
                BlockKind::Heading { level: 1 },
                BlockKind::Code,
                BlockKind::Code,
                BlockKind::Heading { level: 2 },
                BlockKind::Code,
                BlockKind::Code,
                BlockKind::Code,
            ]
        );
    }

    #[test]
    fn code_extractor_preserves_all_text_and_line_locators() {
        let scratch = Scratch::new("locators");
        let path = scratch.write(
            "sample.rs",
            "// Line 1 comment\n\n\npub fn compute() {\n    let x = 42;\n}\n",
        );
        let doc = extract_code(&path);
        // Exact 1-based physical line numbers despite blank lines 2 and 3.
        let lines: Vec<Option<Locator>> = doc.blocks.iter().map(|b| b.locator).collect();
        assert_eq!(
            lines,
            vec![
                Some(Locator::Line { line: 1 }),
                Some(Locator::Line { line: 4 }),
                Some(Locator::Line { line: 5 }),
                Some(Locator::Line { line: 6 }),
            ]
        );
        // Ordered, disjoint, non-empty spans covering all non-whitespace text.
        let total = doc.char_len();
        let mut prev = 0u32;
        for block in &doc.blocks {
            assert!(block.span.is_within(total));
            assert!(block.span.start >= prev);
            assert!(!block.span.is_empty());
            prev = block.span.end;
        }
        assert!(doc.text.contains("let x = 42;"));
    }

    #[test]
    fn code_extractor_handles_unterminated_comments_without_panic() {
        let scratch = Scratch::new("malformed");
        let cases = [
            ("unterm.c", "/* never closed\nint x = 1;\n"),
            ("unterm.py", "\"\"\" never closed\ndef f(): pass\n"),
            ("unterm.ps1", "<# never closed\nfunction Test {}\n"),
            ("unterm.hs", "{- never closed\nmodule M where\n"),
            ("unterm.lua", "--[[ never closed\nfunction f() end\n"),
            ("unterm.pas", "(* never closed\nprocedure P;\n"),
            ("unterm.m", "%{\nfunction y = f(x)\n"),
        ];
        for (name, content) in cases {
            let path = scratch.write(name, content);
            let doc = extract_code(&path);
            assert!(!doc.blocks.is_empty(), "{name}");
            assert!(
                doc.blocks.iter().all(|b| b.kind == BlockKind::Paragraph),
                "unterminated block comment in {name} stays Paragraph"
            );
        }
    }

    #[test]
    fn resumed_code_extraction_advances_cleanly() {
        let scratch = Scratch::new("resume");
        let path = scratch.write("app.c", "   \r\n\r\n// hi\r\n\r\nint x;\r\n");

        let extractor = CodeExtractor;
        let mut limits = ExtractLimits {
            max_chars: 5,
            ..ExtractLimits::for_format(DocumentFormat::CodeText)
        };
        let cancel = CancelToken::new();

        let first = extractor
            .extract(
                &ExtractInput {
                    path: &path,
                    format: DocumentFormat::CodeText,
                    class: FileClass::Code,
                },
                &limits,
                &cancel,
            )
            .expect("first pass");
        assert_eq!(first.text, "// hi");
        assert_eq!(first.blocks[0].kind, BlockKind::Paragraph);
        assert_eq!(first.blocks[0].locator, Some(Locator::Line { line: 3 }));
        let next_char = first.partial.coverage.next_char.expect("next_char");

        limits.start_char = next_char;
        let second = extractor
            .extract(
                &ExtractInput {
                    path: &path,
                    format: DocumentFormat::CodeText,
                    class: FileClass::Code,
                },
                &limits,
                &cancel,
            )
            .expect("second pass");
        assert_eq!(second.text, "int x");
        assert_eq!(second.blocks[0].kind, BlockKind::Code);
    }

    #[test]
    fn split_identifiers_splits_compound_symbols_without_touching_other_text() {
        assert_eq!(
            split_identifiers("computeInvoiceTotal"),
            "compute Invoice Total"
        );
        assert_eq!(split_identifiers("HTTPServer"), "HTTP Server");
        assert_eq!(split_identifiers("snake_case_name"), "snake case name");
        assert_eq!(split_identifiers("kebab-case-name"), "kebab case name");
        assert_eq!(split_identifiers("u32"), "u32");
        assert_eq!(
            split_identifiers("(computeInvoiceTotal(1), snake_case)"),
            "(compute Invoice Total(1), snake case)"
        );
        // Deterministic: the same input always yields the same output.
        let once = split_identifiers("XMLHttpRequest_v2");
        let twice = split_identifiers("XMLHttpRequest_v2");
        assert_eq!(once, twice);
        assert_eq!(once, "XML Http Request v2");
    }

    #[test]
    fn code_distillation_extracts_comments_declarations_and_splits_identifiers() {
        // SPEC-0008-R31.
        let c = "// Computes the invoice total for a customer\n\
                 double computeInvoiceTotal(int itemCount) {\n\
                 \x20   double total = 0.0;\n\
                 \x20   return total;\n\
                 }\n";
        let distilled =
            distill_code_embedding_input("cpp", None, c).expect("comments and declarations");
        assert!(distilled.contains("Computes the invoice total"));
        assert!(distilled.contains("compute Invoice Total"));
        assert!(distilled.contains("item Count"));
        assert!(!distilled.contains("return total"));

        let python =
            "# Loads CSV records into the warehouse\ndef loadRecords(recordPath):\n    pass\n";
        let distilled = distill_code_embedding_input("py", None, python).expect("python");
        assert!(distilled.contains("Loads CSV records"));
        assert!(distilled.contains("load Records"));
        assert!(distilled.contains("record Path"));

        let fortran =
            "! Solves the linear system\n      SUBROUTINE solve_system(a, b)\n      END\n";
        let distilled = distill_code_embedding_input("f77", None, fortran).expect("fortran");
        assert!(distilled.contains("Solves the linear system"));
        assert!(distilled.contains("SUBROUTINE solve system"));

        let sql = "-- Monthly billing totals\nCREATE VIEW monthly_totals AS\nSELECT 1;\n";
        let distilled = distill_code_embedding_input("sql", None, sql).expect("sql");
        assert!(distilled.contains("Monthly billing totals"));
        assert!(distilled.contains("monthly totals"));

        let batch = "REM Rebuilds the search index\n:rebuildIndex\n@echo off\n";
        let distilled = distill_code_embedding_input("bat", None, batch).expect("batch");
        assert!(distilled.contains("Rebuilds the search index"));
        assert!(distilled.contains("rebuild Index"));

        // The heading path is prepended and identifier-split, never a file name.
        let heading = "# class InvoiceCalculator {";
        let distilled = distill_code_embedding_input(
            "cpp",
            Some(heading),
            "void resetTotals() {\n  total = 0;\n}\n",
        )
        .expect("declaration");
        assert!(distilled.starts_with("# class Invoice Calculator {"));
        assert!(distilled.contains("void reset Totals"));

        // A passage with no comments or declarations has no semantic signal.
        assert_eq!(
            distill_code_embedding_input("rs", None, "let total = item_count * 2;\ntotal += 1;\n"),
            None
        );
        // A heading path alone is context, not signal.
        assert_eq!(
            distill_code_embedding_input("rs", Some("# fn compute()"), "let total = 2;\n"),
            None
        );

        // Comment markers are stripped and identifiers inside comments are split.
        let commented = "/*\n * Calls computeInvoiceTotal for billing\n */\nint x = 1;\n";
        let distilled = distill_code_embedding_input("c", None, commented).expect("comment");
        assert_eq!(distilled, "Calls compute Invoice Total for billing");
    }

    #[test]
    fn distill_code_passages_carries_m_family_and_multiline_comments_across_chunks() {
        // Objective-C `.m` file: passage 0 has `#import`, passage 1 has only a
        // `//` comment and a method (no Objective-C header markers).
        let objc_passages = [
            (
                None,
                "#import <Foundation/Foundation.h>\n@implementation Ledger\n",
            ),
            (
                Some("# @implementation Ledger"),
                "// Reconciles monthlyBalance\n- (void)syncLedger {\n  return;\n}\n",
            ),
        ];
        let distilled = distill_code_passages("m", &objc_passages);
        let second = distilled[1]
            .as_deref()
            .expect("passage 1 stays Objective-C");
        assert!(
            second.contains("Reconciles monthly Balance"),
            "second={second}"
        );
        assert!(second.contains("sync Ledger"), "second={second}");

        // Multi-line block comment crossing a passage boundary stays Comment.
        let c_passages = [
            (
                None,
                "/* Start of long explanation\n   about spectral_filter",
            ),
            (
                None,
                "   continued explanation of fourierTransform\n*/\nint body = 0;\n",
            ),
        ];
        let distilled = distill_code_passages("c", &c_passages);
        let second = distilled[1].as_deref().expect("continued comment kept");
        assert!(
            second.contains("continued explanation of fourier Transform"),
            "second={second}"
        );
        assert!(!second.contains("int body"), "second={second}");
    }

    proptest! {
        // SPEC-0008-R18, SPEC-0008-R31: the distilled input is derived only from
        // its arguments, so no file name, path, or extension can leak into it.
        #[test]
        fn code_embedding_input_never_contains_filename_or_path(
            extension in "[a-z0-9]{1,8}",
            heading in ".{0,120}",
            text in ".{0,400}",
            secret in "[A-Za-z0-9_-]{6,20}",
        ) {
            prop_assume!(!heading.contains(&secret));
            prop_assume!(!text.contains(&secret));
            prop_assume!(!extension.contains(&secret));
            if let Some(input) = distill_code_embedding_input(&extension, Some(&heading), &text) {
                prop_assert!(!input.contains(&secret));
            }
        }
    }
}

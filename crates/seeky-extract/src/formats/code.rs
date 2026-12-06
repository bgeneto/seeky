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
use crate::read::read_text;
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
        "sql" | "ada" | "adb" | "ads" | "vhd" | "vhdl" => CodeFamily::DashSqlPascal {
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
        let decoded = read_text(input.path, limits, cancel)?;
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

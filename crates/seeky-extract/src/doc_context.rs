//! Zero-model deterministic document context enrichment (ADR-0077, SPEC-0008-R32).
//!
//! Pure-Rust, zero-dependency helpers for `FileClass::Document`:
//! - Locale-aware bilingual (`pt` + `en`) date normalization that suppresses
//!   secondary/due/expiration dates so due dates never pollute billing-month queries.
//! - Table-aware header-cell linearization for CSV and pipe-delimited tables.
//! - De-noised document head builder that strips barcode runs, long numeric/transaction
//!   keys, and legal boilerplate without ever accepting or emitting file names or paths.

use std::collections::BTreeSet;

/// Default character cap for [`build_denoised_doc_head`] (~400 tokens).
pub const DEFAULT_DOC_HEAD_MAX_CHARS: usize = 1_600;

/// Maximum number of distinct primary `(year, month)` pairs extracted per document.
const MAX_PRIMARY_DATES: usize = 4;

/// Maximum number of data rows linearized from a table into the document head.
const MAX_TABLE_ROWS: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DocLocale {
    Pt,
    En,
}

fn month_names_pt(month: u32) -> &'static str {
    match month {
        1 => "janeiro",
        2 => "fevereiro",
        3 => "marco março",
        4 => "abril",
        5 => "maio",
        6 => "junho",
        7 => "julho",
        8 => "agosto",
        9 => "setembro",
        10 => "outubro",
        11 => "novembro",
        12 => "dezembro",
        _ => "",
    }
}

fn month_names_en(month: u32) -> &'static str {
    match month {
        1 => "january",
        2 => "february",
        3 => "march",
        4 => "april",
        5 => "may",
        6 => "june",
        7 => "july",
        8 => "august",
        9 => "september",
        10 => "october",
        11 => "november",
        12 => "december",
        _ => "",
    }
}

const PT_HINTS: &[&str] = &[
    "referencia",
    "referência",
    "vencimento",
    "competencia",
    "competência",
    "fatura",
    "comprovante",
    "certidao",
    "certidão",
    "declaracao",
    "declaração",
    "cnpj",
    "cpf",
    "reais",
    "locacao",
    "locação",
    "emissao",
    "emissão",
    "favorecido",
    "pagador",
    "tese",
    "doutorado",
    "condominio",
    "condomínio",
];

const SECONDARY_DATE_LABELS: &[&str] = &[
    "vencimento",
    "due date",
    "payment due",
    "first half due",
    "second half due",
    "due",
    "validade",
    "devolucao",
    "devolução",
    "return",
    "ship date",
    "leitura anterior",
    "leitura atual",
    "statement date",
    "dob",
    "vigencia",
    "vigência",
];

const BOILERPLATE_PREFIXES: &[&str] = &[
    "aviso:",
    "consulte historico",
    "consulte histórico",
    "autenticacao mecanica",
    "autenticação mecânica",
    "linha digitavel",
    "linha digitável",
    "codigo de barras",
    "código de barras",
    "chave de acesso",
    "remittance stub",
    "30-day return window",
    "copy b -",
];

fn detect_locale(text: &str, declared_language: Option<&str>) -> DocLocale {
    if let Some(lang) = declared_language {
        let lower = lang.trim().to_ascii_lowercase();
        if lower.starts_with("pt") {
            return DocLocale::Pt;
        }
        if lower.starts_with("en") {
            return DocLocale::En;
        }
    }
    let lower = text.to_lowercase();
    for word in lower.split(|ch: char| !ch.is_alphanumeric()) {
        if PT_HINTS.contains(&word) {
            return DocLocale::Pt;
        }
    }
    DocLocale::En
}

fn is_secondary_date_label(line: &str, match_start_byte: usize) -> bool {
    let prefix = &line[..match_start_byte];
    // Split on 2+ spaces, '|', or ';' and inspect the immediate label segment.
    let mut segment = prefix;
    if let Some(pos) = prefix.rfind(['|', ';']) {
        segment = &prefix[pos + 1..];
    }
    if let Some(pos) = segment.rfind("  ") {
        segment = &segment[pos + 2..];
    }
    let cleaned = segment
        .trim_end_matches(|ch: char| ch.is_whitespace() || ch == ':' || ch == '-')
        .trim()
        .to_lowercase();
    let normalized_ws = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    SECONDARY_DATE_LABELS
        .iter()
        .any(|label| normalized_ws.ends_with(label))
}

fn disambiguate_month(a: u32, b: u32, locale: DocLocale) -> Option<u32> {
    if a > 12 && (1..=12).contains(&b) {
        return Some(b);
    }
    if b > 12 && (1..=12).contains(&a) {
        return Some(a);
    }
    if (1..=12).contains(&a) && (1..=12).contains(&b) {
        return Some(match locale {
            DocLocale::Pt => b,
            DocLocale::En => a,
        });
    }
    None
}

fn is_date_sep(byte: u8) -> bool {
    byte == b'/' || byte == b'-'
}

fn parse_u32_ascii(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(bytes).ok()?.parse::<u32>().ok()
}

fn valid_year(year: u32) -> bool {
    (1990..=2035).contains(&year)
}

fn record_date(
    found: &mut Vec<(u32, u32)>,
    seen: &mut BTreeSet<(u32, u32)>,
    year: u32,
    month: u32,
) {
    if valid_year(year)
        && (1..=12).contains(&month)
        && found.len() < MAX_PRIMARY_DATES
        && seen.insert((year, month))
    {
        found.push((year, month));
    }
}

/// Extract unique primary `(year, month)` pairs from `text` in document order.
///
/// Suppresses dates immediately preceded by secondary/due/expiration labels
/// (`Vencimento`, `Due Date`, `Statement Date`, `Validade`, etc.).
#[must_use]
pub fn extract_primary_year_months(text: &str, declared_language: Option<&str>) -> Vec<(u32, u32)> {
    let locale = detect_locale(text, declared_language);
    let mut found: Vec<(u32, u32)> = Vec::new();
    let mut seen: BTreeSet<(u32, u32)> = BTreeSet::new();

    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let bytes = line.as_bytes();
        let len = bytes.len();
        let mut i = 0;
        while i < len {
            if !bytes[i].is_ascii_digit() {
                i += 1;
                continue;
            }
            // Must not be preceded by a digit or date separator.
            if i > 0 && (bytes[i - 1].is_ascii_digit() || is_date_sep(bytes[i - 1])) {
                i += 1;
                continue;
            }
            let start = i;
            // Read first numeric run.
            while i < len && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let end1 = i;
            if i >= len || !is_date_sep(bytes[i]) {
                continue;
            }
            let sep1 = bytes[i];
            i += 1;
            let start2 = i;
            while i < len && bytes[i].is_ascii_digit() {
                i += 1;
            }
            let end2 = i;
            if start2 == end2 {
                continue;
            }

            // Check for 3-part date: A sep B sep C
            if i < len && is_date_sep(bytes[i]) {
                let start3 = i + 1;
                let mut j = start3;
                while j < len && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                let end3 = j;
                let bounded_after = end3 == len || !bytes[end3].is_ascii_digit();
                if start3 < end3 && bounded_after {
                    i = end3;
                    if is_secondary_date_label(line, start) {
                        continue;
                    }
                    let p1 = parse_u32_ascii(&bytes[start..end1]);
                    let p2 = parse_u32_ascii(&bytes[start2..end2]);
                    let p3 = parse_u32_ascii(&bytes[start3..end3]);
                    if let (Some(n1), Some(n2), Some(n3)) = (p1, p2, p3) {
                        if end1 - start == 4
                            && valid_year(n1)
                            && (1..=12).contains(&n2)
                            && (1..=31).contains(&n3)
                        {
                            // ISO YYYY-MM-DD
                            record_date(&mut found, &mut seen, n1, n2);
                        } else if end3 - start3 == 4
                            && valid_year(n3)
                            && (1..=31).contains(&n1)
                            && (1..=31).contains(&n2)
                            && let Some(month) = disambiguate_month(n1, n2, locale)
                        {
                            record_date(&mut found, &mut seen, n3, month);
                        }
                    }
                    continue;
                }
            }

            // Check for 2-part MM/YYYY or MM-YYYY
            let bounded_after =
                end2 == len || (!bytes[end2].is_ascii_digit() && !is_date_sep(bytes[end2]));
            if bounded_after
                && (sep1 == b'/' || sep1 == b'-')
                && (1..=2).contains(&(end1 - start))
                && end2 - start2 == 4
                && !is_secondary_date_label(line, start)
                && let (Some(month), Some(year)) = (
                    parse_u32_ascii(&bytes[start..end1]),
                    parse_u32_ascii(&bytes[start2..end2]),
                )
            {
                record_date(&mut found, &mut seen, year, month);
            }
        }
        if found.len() >= MAX_PRIMARY_DATES {
            break;
        }
    }

    found
}

/// Extract normalized bilingual (`pt` + `en`) date tokens for `files.doc_context`.
///
/// Returns `None` when the document carries no primary numeric dates.
#[must_use]
pub fn extract_bilingual_date_context(
    text: &str,
    declared_language: Option<&str>,
) -> Option<String> {
    let pairs = extract_primary_year_months(text, declared_language);
    if pairs.is_empty() {
        return None;
    }
    let parts: Vec<String> = pairs
        .into_iter()
        .map(|(year, month)| {
            format!(
                "{year:04}-{month:02} {} {} {year:04}",
                month_names_pt(month),
                month_names_en(month)
            )
        })
        .collect();
    Some(parts.join(" ; "))
}

/// Split a single CSV line handling double-quoted fields without external crates.
fn parse_csv_line(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' if in_quotes => {
                if chars.peek() == Some(&'"') {
                    let _ = chars.next();
                    current.push('"');
                } else {
                    in_quotes = false;
                }
            }
            '"' if current.trim().is_empty() => {
                in_quotes = true;
            }
            ',' if !in_quotes => {
                fields.push(current.trim().to_string());
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    fields.push(current.trim().to_string());
    fields
}

fn looks_like_csv_header(headers: &[String]) -> bool {
    headers.len() >= 3
        && headers.iter().all(|header| {
            let trimmed = header.trim();
            !trimmed.is_empty()
                && trimmed.chars().count() <= 32
                && !trimmed.contains(['.', '!', '?'])
                && trimmed.split_whitespace().count() <= 4
        })
}

/// Linearize CSV or pipe-delimited tables into semantic `Header: Value` pairs.
///
/// Leaves non-tabular prose lines unchanged.
#[must_use]
pub fn linearize_tables(text: &str) -> String {
    let non_empty: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    if non_empty.is_empty() {
        return text.to_string();
    }

    // Case A: Whole-document CSV (concise header + >=2 rows with matching >=3 column count).
    if non_empty.len() >= 3 && non_empty[0].contains(',') && !non_empty[0].contains('|') {
        let headers = parse_csv_line(non_empty[0]);
        let col_count = headers.len();
        if looks_like_csv_header(&headers) {
            let sample_end = non_empty.len().min(6);
            let parsed_rows: Vec<Vec<String>> = non_empty[1..sample_end]
                .iter()
                .map(|line| parse_csv_line(line))
                .collect();
            if parsed_rows.iter().all(|row| row.len() == col_count) {
                let mut out = Vec::with_capacity(1 + MAX_TABLE_ROWS.min(non_empty.len() - 1));
                out.push(headers.join(" | "));
                for line in non_empty.iter().skip(1).take(MAX_TABLE_ROWS) {
                    let row = parse_csv_line(line);
                    let pairs: Vec<String> = headers
                        .iter()
                        .zip(row.iter())
                        .filter(|(_, value)| !value.is_empty())
                        .map(|(header, value)| format!("{header}: {value}"))
                        .collect();
                    out.push(pairs.join(" | "));
                }
                return out.join("\n");
            }
        }
    }

    // Case B: Embedded pipe-delimited tables (`Col1 | Col2 | Col3`).
    let mut out_lines = Vec::new();
    let mut active_headers: Option<Vec<String>> = None;
    let mut emitted_rows = 0usize;
    for line in text.lines() {
        if line.matches('|').count() >= 2 {
            let cells: Vec<String> = line
                .split('|')
                .map(|cell| cell.trim().to_string())
                .collect();
            match &active_headers {
                None => {
                    out_lines.push(cells.join(" | "));
                    active_headers = Some(cells);
                    emitted_rows = 0;
                }
                Some(headers) if cells.len() == headers.len() && emitted_rows < MAX_TABLE_ROWS => {
                    let pairs: Vec<String> = headers
                        .iter()
                        .zip(cells.iter())
                        .filter(|(_, value)| !value.is_empty())
                        .map(|(header, value)| format!("{header}: {value}"))
                        .collect();
                    out_lines.push(pairs.join(" | "));
                    emitted_rows += 1;
                }
                Some(_) => out_lines.push(line.to_string()),
            }
        } else {
            active_headers = None;
            out_lines.push(line.to_string());
        }
    }
    out_lines.join("\n")
}

fn is_barcode_line(line: &str) -> bool {
    line.len() >= 24
        && line
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b' ' || b == b'.' || b == b'-')
}

fn is_boilerplate_line(line: &str) -> bool {
    let lower = line.to_lowercase();
    BOILERPLATE_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}

fn is_long_noise_token(token: &str) -> bool {
    let trimmed = token.trim_matches(|ch: char| matches!(ch, ',' | ';' | ':' | '(' | ')'));
    if trimmed.len() >= 12 && trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    if trimmed.len() >= 21
        && trimmed.starts_with('E')
        && trimmed.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return true;
    }
    // Hex authentication tokens like `9F4E-2B1C-88A1-4402`
    if trimmed.len() >= 19
        && trimmed.contains('-')
        && trimmed
            .split('-')
            .all(|part| part.len() == 4 && part.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return true;
    }
    false
}

/// Build a clean, bounded document head from in-document text only.
///
/// Linearizes tables, strips barcode lines, long numeric/E2E/hex noise tokens,
/// and legal boilerplate lines, and caps cleanly at a whitespace boundary
/// within `max_chars` Unicode scalar values. Never accepts or embeds file names,
/// folder paths, or extensions (SPEC-0008-R18, ADR-0077).
#[must_use]
pub fn build_denoised_doc_head(text: &str, max_chars: usize) -> String {
    let linearized = linearize_tables(text);
    let mut cleaned_lines = Vec::new();

    for raw_line in linearized.lines() {
        let line = raw_line.trim();
        if line.is_empty() || is_barcode_line(line) || is_boilerplate_line(line) {
            continue;
        }
        let kept_tokens: Vec<&str> = line
            .split_whitespace()
            .filter(|token| !is_long_noise_token(token))
            .collect();
        if !kept_tokens.is_empty() {
            cleaned_lines.push(kept_tokens.join(" "));
        }
    }

    let joined = cleaned_lines.join("\n");
    if joined.chars().count() <= max_chars {
        return joined;
    }
    let byte_end = joined
        .char_indices()
        .nth(max_chars)
        .map_or(joined.len(), |(idx, _)| idx);
    let prefix = &joined[..byte_end];
    match prefix.rfind(char::is_whitespace) {
        Some(pos) if pos > 0 => prefix[..pos].trim_end().to_string(),
        _ => prefix.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // SPEC-0008-R32
    #[test]
    fn bilingual_date_normalizer_expands_numeric_dates_without_false_matches() {
        // Portuguese bill: Referencia 03/2026 expanded; Vencimento 14/04/2026 suppressed.
        let pt_bill = "LUZNORTE DISTRIBUIDORA S.A.\n\
                       Instalacao: 77102944   Referencia: 03/2026   Vencimento: 14/04/2026\n\
                       Consumo Ativo kWh: 342";
        let pt_ctx = extract_bilingual_date_context(pt_bill, Some("pt-BR")).expect("date context");
        assert!(pt_ctx.contains("2026-03"), "got {pt_ctx}");
        assert!(pt_ctx.contains("março"), "got {pt_ctx}");
        assert!(pt_ctx.contains("march"), "got {pt_ctx}");
        assert!(!pt_ctx.contains("abril"), "due date leaked: {pt_ctx}");
        assert!(!pt_ctx.contains("april"), "due date leaked: {pt_ctx}");

        // Ambiguous 03/06/2026 in Portuguese is June (DD/MM/YYYY), never March.
        let pt_rental = "TERMO DE LOCACAO DE VEICULO\nRetirada: 03/06/2026 10:00";
        assert_eq!(
            extract_primary_year_months(pt_rental, Some("pt-BR")),
            vec![(2026, 6)]
        );

        // Ambiguous 04/02/2026 in English is April (MM/DD/YYYY), never February.
        let en_receipt = "RETAIL SALES RECEIPT\nOrder Date: 04/02/2026";
        assert_eq!(
            extract_primary_year_months(en_receipt, Some("en-US")),
            vec![(2026, 4)]
        );

        // English bill: Statement Date & Due Date suppressed while Billing Period kept.
        let en_bill = "METROGRID POWER & LIGHT LLC\n\
                       Account: 8821-4409-12   Billing Period: 02/28/2026 - 03/31/2026\n\
                       Statement Date: 04/02/2026   Due Date: 04/24/2026";
        let en_pairs = extract_primary_year_months(en_bill, Some("en-US"));
        assert!(en_pairs.contains(&(2026, 3)), "got {en_pairs:?}");
        assert!(
            !en_pairs.contains(&(2026, 4)),
            "due/statement leaked: {en_pairs:?}"
        );

        // Plain prose without dates produces None.
        assert_eq!(
            extract_bilingual_date_context("Just plain notes.", Some("en")),
            None
        );
    }

    // SPEC-0008-R32
    #[test]
    fn table_linearizer_pairs_column_headers_with_row_cells() {
        let csv = "Data,Estabelecimento,Categoria,Valor_BRL\n\
                   02/05/2026,SUPERMERCADO VERDE VALE,Alimentacao,342.80\n\
                   05/05/2026,POSTO RODOVIA SUL,Combustivel,245.00\n";
        let lin_csv = linearize_tables(csv);
        assert!(lin_csv.contains("Estabelecimento: SUPERMERCADO VERDE VALE"));
        assert!(lin_csv.contains("Categoria: Alimentacao"));
        assert!(lin_csv.contains("Valor_BRL: 342.80"));

        let pipe = "LABORATORIO VIDAPLENA\n\
                    EXAME | RESULTADO | UNIDADE | REFERENCIA\n\
                    Colesterol LDL | 124 | mg/dL | < 130\n";
        let lin_pipe = linearize_tables(pipe);
        assert!(lin_pipe.contains("EXAME: Colesterol LDL | RESULTADO: 124 | UNIDADE: mg/dL"));

        // Prose paragraphs containing identical comma counts must NOT be misclassified as CSV.
        let prose = "Paragrafo 0 descreve a renovacao contratual, orcamento anual aprovado, prazos de entrega.\n\
                     Paragrafo 1 descreve a renovacao contratual, orcamento anual aprovado, prazos de entrega.\n\
                     Paragrafo 2 descreve a renovacao contratual, orcamento anual aprovado, prazos de entrega.";
        assert_eq!(linearize_tables(prose), prose);
    }

    // SPEC-0008-R32
    #[test]
    fn doc_head_builder_strips_barcodes_and_excludes_filename_or_path() {
        let noisy = "ELETROSUL DISTRIBUICAO S.A.\n\
                     Referencia: 07/2019   Consumo: 288 kWh\n\
                     83690000002-1 22730048101-7 40019283407-0 20190722882-9\n\
                     Chave de Acesso NF3e: 53260300202303000122660010004910221004910228\n\
                     ID Transacao: E00000101202603121432A91B884102\n\
                     Aviso: o nao pagamento apos 15 dias sujeita a suspensao.\n";
        let head = build_denoised_doc_head(noisy, DEFAULT_DOC_HEAD_MAX_CHARS);
        assert!(head.contains("ELETROSUL DISTRIBUICAO S.A."));
        assert!(head.contains("288 kWh"));
        assert!(!head.contains("83690000002-1"));
        assert!(!head.contains("53260300202303000122660010004910221004910228"));
        assert!(!head.contains("E00000101202603121432A91B884102"));
        assert!(!head.contains("Aviso:"));
        // Malformed / empty input never panics.
        assert_eq!(build_denoised_doc_head("", DEFAULT_DOC_HEAD_MAX_CHARS), "");
    }
}

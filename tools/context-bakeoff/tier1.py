"""Tier 1 zero-model contextual document enrichment (T1a and T1b).

Designed for direct portability to `crates/seeky-extract` and `crates/seeky-engine`
in Wave 3:
  - Deterministic, locale-aware bilingual date normalization (`pt` + `en`)
    that distinguishes primary/reference dates from due/expiration dates.
  - Table-aware header-cell linearization for CSV and pipe-delimited tables.
  - De-noised document head builder (strips barcodes, long hashes, legal footers;
    never includes filename, folder, or extension — preserving SPEC-0008-R18).
  - Zero-shot multilingual prototype taxonomy matcher (`T1b`) that reuses the
    active `bekko-a8m` embedder with a strict similarity + margin gate.
"""

from __future__ import annotations

import csv
import io
import re
from dataclasses import dataclass
from typing import Protocol, Sequence

import numpy as np

# ---------------------------------------------------------------------------
# 1. Locale-aware deterministic bilingual date normalization
# ---------------------------------------------------------------------------

MONTH_NAMES_PT: dict[int, tuple[str, ...]] = {
    1: ("janeiro",),
    2: ("fevereiro",),
    3: ("marco", "março"),
    4: ("abril",),
    5: ("maio",),
    6: ("junho",),
    7: ("julho",),
    8: ("agosto",),
    9: ("setembro",),
    10: ("outubro",),
    11: ("novembro",),
    12: ("dezembro",),
}

MONTH_NAMES_EN: dict[int, tuple[str, ...]] = {
    1: ("january",),
    2: ("february",),
    3: ("march",),
    4: ("april",),
    5: ("may",),
    6: ("june",),
    7: ("july",),
    8: ("august",),
    9: ("september",),
    10: ("october",),
    11: ("november",),
    12: ("december",),
}

# Labels that indicate a secondary/due/expiration date rather than the document's
# primary reference period. Skipping expansion for these prevents false positives
# such as a March 2026 bill (due 14/04/2026) matching "energy bill april 2026".
SECONDARY_DATE_LABEL_RE = re.compile(
    r"(?:vencimento|due\s*date|payment\s*due|due|validade|devolucao|devolução|"
    r"return|ship\s*date|first\s*half\s*due|second\s*half\s*due|"
    r"leitura\s*anterior|leitura\s*atual|statement\s*date|dob|vigencia|vigência)"
    r"\s*[:\-]?\s*$",
    re.IGNORECASE,
)

# Date patterns:
# 1. ISO: YYYY-MM-DD or YYYY/MM/DD
ISO_DATE_RE = re.compile(r"(?<!\d)(19\d{2}|20\d{2})[-/](0?[1-9]|1[0-2])[-/](0?[1-9]|[12]\d|3[01])(?!\d)")
# 2. Full numeric: A/B/YYYY or A-B-YYYY
DMY_OR_MDY_RE = re.compile(r"(?<!\d)(0?[1-9]|[12]\d|3[01])[/\-](0?[1-9]|[12]\d|3[01])[/\-](19\d{2}|20\d{2})(?!\d)")
# 3. Month/Year: MM/YYYY (avoiding matching inside DD/MM/YYYY via negative lookbehind for digit + separator)
MY_RE = re.compile(r"(?<![\d/\-])(0?[1-9]|1[0-2])[/\-](19\d{2}|20\d{2})(?![\d/\-])")

PT_HINTS_RE = re.compile(
    r"\b(?:referencia|referência|vencimento|competencia|competência|fatura|comprovante|"
    r"certidao|certidão|declaracao|declaração|cnpj|cpf|reais|locacao|locação|"
    r"emissao|emissão|favorecido|pagador|tese|doutorado|condominio|condomínio)\b",
    re.IGNORECASE,
)


def detect_doc_locale(text: str, declared_language: str | None = None) -> str:
    """Return 'pt' or 'en' for date-order disambiguation."""
    if declared_language:
        low = declared_language.lower()
        if low.startswith("pt"):
            return "pt"
        if low.startswith("en"):
            return "en"
    if PT_HINTS_RE.search(text):
        return "pt"
    return "en"


def _is_secondary_date(line: str, match_start: int) -> bool:
    """Check whether the immediately preceding label on the line marks a due/secondary date."""
    prefix = line[:match_start]
    # Look at the last ~45 chars before the date (after any separator like '  ' or '|')
    segment = re.split(r"(?:\s{2,}|\||;)", prefix)[-1]
    return bool(SECONDARY_DATE_LABEL_RE.search(segment))


def _disambiguate_month(a: int, b: int, locale: str) -> int | None:
    """Given A/B/YYYY integers, return the month (1..12) or None if invalid."""
    if a > 12 and 1 <= b <= 12:
        return b  # Unambiguously DD/MM/YYYY
    if b > 12 and 1 <= a <= 12:
        return a  # Unambiguously MM/DD/YYYY
    if 1 <= a <= 12 and 1 <= b <= 12:
        return b if locale == "pt" else a
    return None


def extract_primary_year_months(
    text: str,
    declared_language: str | None = None,
    max_dates: int = 4,
) -> list[tuple[int, int]]:
    """Extract unique primary (year, month) pairs from document text.

    Prefers explicit billing/reference MM/YYYY and primary full dates;
    skips secondary due/expiration/return dates so they do not pollute
    month-specific queries.
    """
    locale = detect_doc_locale(text, declared_language)
    found: list[tuple[int, int]] = []
    seen: set[tuple[int, int]] = set()

    def record(year: int, month: int) -> None:
        if 1990 <= year <= 2035 and 1 <= month <= 12:
            pair = (year, month)
            if pair not in seen and len(found) < max_dates:
                seen.add(pair)
                found.append(pair)

    for line in text.splitlines():
        if not line.strip():
            continue
        # 1. Explicit MM/YYYY (e.g. Referencia: 03/2026, Mes/Ano Ref: 10/2026)
        for m in MY_RE.finditer(line):
            if _is_secondary_date(line, m.start()):
                continue
            record(int(m.group(2)), int(m.group(1)))

        # 2. ISO YYYY-MM-DD
        for m in ISO_DATE_RE.finditer(line):
            if _is_secondary_date(line, m.start()):
                continue
            record(int(m.group(1)), int(m.group(2)))

        # 3. Full numeric DD/MM/YYYY or MM/DD/YYYY
        for m in DMY_OR_MDY_RE.finditer(line):
            if _is_secondary_date(line, m.start()):
                continue
            month = _disambiguate_month(int(m.group(1)), int(m.group(2)), locale)
            if month is not None:
                record(int(m.group(3)), month)

        if len(found) >= max_dates:
            break

    return found


def format_bilingual_date_context(year_months: Sequence[tuple[int, int]]) -> str:
    """Format (year, month) pairs as normalized bilingual index-only tokens."""
    tokens: list[str] = []
    for year, month in year_months:
        pt_names = " ".join(MONTH_NAMES_PT[month])
        en_names = " ".join(MONTH_NAMES_EN[month])
        tokens.append(f"{year:04d}-{month:02d} {pt_names} {en_names} {year:04d}")
    return " ; ".join(tokens)


# ---------------------------------------------------------------------------
# 2. Table-aware header-cell linearization
# ---------------------------------------------------------------------------

def linearize_tables(text: str, max_rows: int = 16) -> str:
    """Linearize CSV or pipe-delimited tables into `Header: Value` pairs.

    Preserves non-tabular prose lines unchanged.
    """
    lines = text.splitlines()
    if not lines:
        return text

    # Case A: Whole-document CSV (header + >=2 comma-separated rows with matching column count)
    non_empty = [ln for ln in lines if ln.strip()]
    if len(non_empty) >= 3 and "," in non_empty[0] and "|" not in non_empty[0]:
        try:
            rows = list(csv.reader(io.StringIO("\n".join(non_empty))))
            col_count = len(rows[0])
            if col_count >= 3 and all(len(r) == col_count for r in rows[1: min(len(rows), 6)]):
                headers = [h.strip() for h in rows[0]]
                out = [" | ".join(headers)]
                for row in rows[1 : 1 + max_rows]:
                    pairs = [
                        f"{h}: {val.strip()}"
                        for h, val in zip(headers, row)
                        if val.strip()
                    ]
                    out.append(" | ".join(pairs))
                return "\n".join(out)
        except csv.Error:
            pass

    # Case B: Embedded pipe-delimited tables (`Col1 | Col2 | Col3`)
    out_lines: list[str] = []
    active_headers: list[str] | None = None
    emitted_rows = 0
    for line in lines:
        if line.count("|") >= 2:
            cells = [c.strip() for c in line.split("|")]
            if active_headers is None:
                active_headers = cells
                emitted_rows = 0
                out_lines.append(" | ".join(cells))
            elif len(cells) == len(active_headers) and emitted_rows < max_rows:
                pairs = [
                    f"{h}: {v}" for h, v in zip(active_headers, cells) if v
                ]
                out_lines.append(" | ".join(pairs))
                emitted_rows += 1
            else:
                out_lines.append(line)
        else:
            active_headers = None
            out_lines.append(line)
    return "\n".join(out_lines)


# ---------------------------------------------------------------------------
# 3. De-noised document head builder (rename-invariant: never takes filename)
# ---------------------------------------------------------------------------

BARCODE_LINE_RE = re.compile(r"^[\d\s.\-]{24,}$")
LONG_CODE_RE = re.compile(r"\b(?:[0-9]{12,}|E[0-9A-Za-z]{20,}|[0-9A-F]{4}(?:-[0-9A-F]{4}){3,})\b")
BOILERPLATE_LINE_RE = re.compile(
    r"^(?:aviso:|consulte\s+historico|autenticacao\s+mecanica|linha\s+digitavel|"
    r"codigo\s+de\s+barras|chave\s+de\s+acesso|remittance\s+stub|"
    r"30-day\s+return\s+window|copy\s+b\s*-)",
    re.IGNORECASE,
)


def build_denoised_doc_head(
    text: str,
    title: str | None = None,
    max_chars: int = 1600,
) -> str:
    """Build a clean, bounded document-head sample for 1-per-doc embedding.

    Strictly uses in-document content and optional in-document title metadata.
    Never accepts or embeds filesystem paths, folder names, or filenames.
    """
    linearized = linearize_tables(text)
    cleaned_lines: list[str] = []
    if title and title.strip():
        cleaned_lines.append(title.strip())

    for raw_line in linearized.splitlines():
        line = raw_line.strip()
        if not line:
            continue
        if BARCODE_LINE_RE.match(line):
            continue
        if BOILERPLATE_LINE_RE.match(line):
            continue
        line = LONG_CODE_RE.sub("", line)
        line = re.sub(r"\s{2,}", " ", line).strip()
        if line:
            cleaned_lines.append(line)

    joined = "\n".join(cleaned_lines)
    if len(joined) <= max_chars:
        return joined
    # Cut cleanly on whitespace before max_chars
    cut = joined[:max_chars].rsplit(" ", 1)[0].strip()
    return cut if cut else joined[:max_chars]


# ---------------------------------------------------------------------------
# 4. Zero-shot multilingual prototype taxonomy matcher (T1b)
# ---------------------------------------------------------------------------

@dataclass(frozen=True)
class ArchetypePrototype:
    archetype_id: str
    prototype_text: str
    bilingual_labels: str


DOCUMENT_ARCHETYPES: tuple[ArchetypePrototype, ...] = (
    ArchetypePrototype(
        "electricity_bill",
        "Fatura de energia eletrica consumo kWh distribuidora bandeira tarifaria iluminacao publica; "
        "residential electric power utility bill statement kWh supply delivery charge",
        "conta de luz conta de energia eletrica fatura energia electricity bill energy bill power bill",
    ),
    ArchetypePrototype(
        "water_bill",
        "Fatura de servicos de agua e esgotamento sanitario hidrometro volume m3 saneamento; "
        "municipal water district sewer service statement gallons consumption",
        "conta de agua fatura agua esgoto water bill utility bill",
    ),
    ArchetypePrototype(
        "internet_telecom_bill",
        "Demonstrativo servicos banda larga fixa fibra optica telefonia movel 5G; "
        "fiber internet monthly billing statement gigabit residential plan",
        "fatura internet conta internet telefone banda larga internet bill telecom bill",
    ),
    ArchetypePrototype(
        "gas_bill",
        "Fatura fornecimento gas natural encanado canalizado m3; "
        "residential natural gas heating statement therms delivery",
        "conta de gas fatura gas natural gas bill utility bill",
    ),
    ArchetypePrototype(
        "bank_transfer_proof",
        "Comprovante de transferencia bancaria via Pix TED boleto efetivado favorecido; "
        "domestic wire transfer ACH Zelle instant payment confirmation receipt settled",
        "comprovante pagamento comprovante pix transferencia bancaria bank transfer proof of payment receipt",
    ),
    ArchetypePrototype(
        "purchase_receipt_invoice",
        "DANFE nota fiscal eletronica NF-e NFS-e venda produto mercadoria garantia; "
        "retail sales receipt order invoice packing slip item description unit price",
        "nota fiscal recibo compra purchase receipt sales invoice",
    ),
    ArchetypePrototype(
        "birth_certificate",
        "Registro civil das pessoas naturais certidao de nascimento filiacao comarca; "
        "birth certificate civil registry date of birth",
        "certidao de nascimento registro civil birth certificate",
    ),
    ArchetypePrototype(
        "marriage_certificate",
        "Registro civil certidao de casamento contraentes regime de bens celebracao; "
        "marriage certificate civil registry wedding",
        "certidao de casamento marriage certificate",
    ),
    ArchetypePrototype(
        "income_tax_return",
        "Receita Federal recibo de entrega declaracao de ajuste anual IRPF rendimentos tributaveis imposto; "
        "Form W-2 wage and tax statement Form 1099-NEC nonemployee compensation federal income tax withheld",
        "declaracao imposto de renda irpf informe rendimentos income tax return wage statement tax form",
    ),
    ArchetypePrototype(
        "tax_payment_slip",
        "DARF carne-leao guia arrecadacao receitas federais IPTU IPVA GPS previdencia social; "
        "annual real property tax statement county treasury parcel assessed value levy",
        "guia imposto darf iptu ipva gps property tax slip tax bill",
    ),
    ArchetypePrototype(
        "credit_card_statement",
        "Extrato cartao de credito compras estabelecimento parcela categoria valor; "
        "credit card activity statement post date merchant groceries amount",
        "extrato cartao de credito fatura cartao credit card statement",
    ),
    ArchetypePrototype(
        "lab_blood_test",
        "Laboratorio diagnostico coleta exame hemoglobina glicemia jejum colesterol LDL HDL triglicerideos TSH; "
        "clinical labs blood panel fasting glucose total cholesterol LDL HDL reference range",
        "exame de sangue laudo laboratorial colesterol blood test lab report",
    ),
    ArchetypePrototype(
        "car_rental_contract",
        "Locadora frota termo de locacao de veiculo automotor diarias retirada devolucao tanque cheio; "
        "short-term vehicle lease agreement car rental pickup return unlimited mileage fuel policy",
        "contrato aluguel de carro locacao veiculo car rental contract vehicle lease",
    ),
    ArchetypePrototype(
        "residential_lease",
        "Instrumento particular de locacao residencial urbana imovel apartamento aluguel mensal caucao; "
        "residential apartment lease agreement landlord tenant monthly rent",
        "contrato aluguel imovel locacao residencial apartment lease contract",
    ),
    ArchetypePrototype(
        "service_nda_contract",
        "Contrato prestacao servicos engenharia software propriedade intelectual vigencia; "
        "mutual non-disclosure agreement NDA confidential information obligation term",
        "contrato prestacao servicos confidencialidade NDA service agreement",
    ),
    ArchetypePrototype(
        "insurance_policy",
        "Apolice de seguro residencial automovel coberturas incendio danos eletricos premio anual; "
        "insurance policy schedule coverage deductible premium",
        "apolice seguro residencial insurance policy",
    ),
    ArchetypePrototype(
        "academic_thesis",
        "Programa de pos-graduacao tese de doutorado dissertacao mestrado orientadora resultados experimentais; "
        "PhD thesis master of science dissertation advisor experimental results field trial",
        "tese de doutorado dissertacao mestrado PhD thesis master dissertation",
    ),
    ArchetypePrototype(
        "technical_manual_guide",
        "Manual operador manutencao preventiva guia tecnico arquitetura migracao protocolo; "
        "operator and maintenance manual troubleshooting alarm codes architecture migration guide triage protocol",
        "manual tecnico guia manutencao operator manual troubleshooting guide",
    ),
    ArchetypePrototype(
        "condo_bylaws_statement",
        "Condominio residencial regimento interno assembleia horario silencio garagem balancete rateio; "
        "homeowners association condominium bylaws rules monthly assessment",
        "regimento interno condominio regras balancete condominium rules bylaws",
    ),
    ArchetypePrototype(
        "budget_timesheet_ledger",
        "Orcamento departamental planilha horas trabalhadas consultoria inventario patrimonio carteira investimentos; "
        "quarterly department budget variance timesheet consulting hours asset register holdings portfolio",
        "tabela orcamento planilha horas inventario budget table timesheet ledger",
    ),
    ArchetypePrototype(
        "identity_vaccination_diploma",
        "Diploma universitario bacharel engenharia DETRAN renovacao CNH habilitacao declaracao residencia; "
        "international certificate of vaccination prophylaxis yellow fever immunization record",
        "diploma certificado vacinacao CNH habilitacao vaccination certificate diploma license",
    ),
)


class TextEmbedder(Protocol):
    """Minimal protocol matching Seeky's TextEmbedder trait for offline bake-offs."""

    def embed_passages(self, texts: Sequence[str]) -> np.ndarray: ...
    def embed_queries(self, texts: Sequence[str]) -> np.ndarray: ...


class PrototypeTaxonomyMatcher:
    """Zero-shot multilingual archetype tagger reusing the active text embedder."""

    def __init__(
        self,
        embedder: TextEmbedder,
        archetypes: Sequence[ArchetypePrototype] = DOCUMENT_ARCHETYPES,
        min_similarity: float = 0.58,
        min_margin: float = 0.03,
        top_k: int = 1,
    ) -> None:
        self.archetypes = tuple(archetypes)
        self.min_similarity = min_similarity
        self.min_margin = min_margin
        self.top_k = top_k
        proto_texts = [a.prototype_text for a in self.archetypes]
        self._proto_vecs = _l2_normalize(embedder.embed_passages(proto_texts))

    def match(self, doc_head_vec: np.ndarray) -> list[tuple[ArchetypePrototype, float]]:
        """Return matched archetypes clearing both similarity and margin gates."""
        vec = _l2_normalize(doc_head_vec.reshape(1, -1))[0]
        sims = self._proto_vecs @ vec
        order = np.argsort(-sims)
        if len(order) == 0:
            return []
        best_idx = int(order[0])
        best_sim = float(sims[best_idx])
        second_sim = float(sims[int(order[1])]) if len(order) > 1 else -1.0
        if best_sim < self.min_similarity or (best_sim - second_sim) < self.min_margin:
            return []
        out: list[tuple[ArchetypePrototype, float]] = []
        for idx in order[: self.top_k]:
            sim = float(sims[int(idx)])
            if sim >= self.min_similarity:
                out.append((self.archetypes[int(idx)], sim))
        return out


def _l2_normalize(matrix: np.ndarray) -> np.ndarray:
    arr = np.asarray(matrix, dtype=np.float32)
    norms = np.linalg.norm(arr, axis=-1, keepdims=True)
    norms = np.where(norms > 1e-12, norms, 1.0)
    return arr / norms


@dataclass(frozen=True)
class Tier1Enrichment:
    doc_id: str
    denoised_head: str
    date_context: str
    prototype_context: str
    matched_archetypes: tuple[str, ...]

    @property
    def doc_context_text(self) -> str:
        parts = [p for p in (self.date_context, self.prototype_context) if p.strip()]
        return " | ".join(parts)


def enrich_document_t1a(
    doc_id: str,
    text: str,
    title: str | None = None,
    declared_language: str | None = None,
) -> Tier1Enrichment:
    """Zero-model T1a enrichment: bilingual date normalization + de-noised doc head."""
    head = build_denoised_doc_head(text, title=title)
    ym = extract_primary_year_months(text, declared_language=declared_language)
    date_ctx = format_bilingual_date_context(ym)
    return Tier1Enrichment(
        doc_id=doc_id,
        denoised_head=head,
        date_context=date_ctx,
        prototype_context="",
        matched_archetypes=(),
    )


def enrich_documents_t1b(
    t1a_items: Sequence[Tier1Enrichment],
    doc_head_vecs: np.ndarray,
    matcher: PrototypeTaxonomyMatcher,
) -> list[Tier1Enrichment]:
    """Upgrade T1a enrichments to T1b by adding calibrated prototype archetype tags."""
    out: list[Tier1Enrichment] = []
    for item, vec in zip(t1a_items, doc_head_vecs):
        matches = matcher.match(vec)
        labels = " ".join(m.bilingual_labels for m, _ in matches)
        ids = tuple(m.archetype_id for m, _ in matches)
        out.append(
            Tier1Enrichment(
                doc_id=item.doc_id,
                denoised_head=item.denoised_head,
                date_context=item.date_context,
                prototype_context=labels,
                matched_archetypes=ids,
            )
        )
    return out

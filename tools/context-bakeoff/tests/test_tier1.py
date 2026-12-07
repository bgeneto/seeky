"""Unit tests for Tier 1 enrichment (T1a, T1b) and offline bake-off harness."""

from __future__ import annotations

import sys
import unittest
from pathlib import Path

import numpy as np

TOOLS_DIR = Path(__file__).resolve().parents[1]
REPO_ROOT = Path(__file__).resolve().parents[3]
if str(TOOLS_DIR) not in sys.path:
    sys.path.insert(0, str(TOOLS_DIR))

from harness import (  # noqa: E402
    DeterministicHashEmbedder,
    evaluate_tier1_arms,
    paired_bootstrap_ci,
    score_query,
)
from tier1 import (  # noqa: E402
    ArchetypePrototype,
    PrototypeTaxonomyMatcher,
    build_denoised_doc_head,
    extract_primary_year_months,
    format_bilingual_date_context,
    linearize_tables,
)


class TestDateNormalizer(unittest.TestCase):
    def test_pt_dmy_vs_en_mdy_disambiguation(self) -> None:
        # 03/06/2026 in Portuguese is June 3, 2026 (NOT March!)
        pt_text = "TERMO DE LOCACAO DE VEICULO\nRetirada: 03/06/2026 10:00"
        self.assertEqual(extract_primary_year_months(pt_text, "pt-BR"), [(2026, 6)])

        # 04/02/2026 in English is April 2, 2026 (NOT February!)
        en_text = "RETAIL SALES RECEIPT\nOrder Date: 04/02/2026"
        self.assertEqual(extract_primary_year_months(en_text, "en-US"), [(2026, 4)])

        # Unambiguous 18/03/2026 is always March 2026
        self.assertEqual(
            extract_primary_year_months("Collection: 18/03/2026", "en-US"),
            [(2026, 3)],
        )

    def test_due_date_does_not_pollute_billing_month(self) -> None:
        pt_bill = (
            "LUZNORTE DISTRIBUIDORA S.A.\n"
            "Instalacao: 77102944   Referencia: 03/2026   Vencimento: 14/04/2026\n"
            "Consumo Ativo kWh: 342"
        )
        ym = extract_primary_year_months(pt_bill, "pt-BR")
        self.assertEqual(ym, [(2026, 3)])
        ctx = format_bilingual_date_context(ym)
        self.assertIn("2026-03", ctx)
        self.assertIn("março", ctx)
        self.assertIn("march", ctx)
        self.assertNotIn("abril", ctx)
        self.assertNotIn("april", ctx)

    def test_en_statement_and_due_dates_suppressed(self) -> None:
        en_bill = (
            "METROGRID POWER & LIGHT LLC\n"
            "Account: 8821-4409-12   Billing Period: 02/28/2026 - 03/31/2026\n"
            "Statement Date: 04/02/2026   Due Date: 04/24/2026\n"
        )
        ym = extract_primary_year_months(en_bill, "en-US")
        self.assertIn((2026, 3), ym)
        self.assertNotIn((2026, 4), ym)


class TestTableLinearizerAndDocHead(unittest.TestCase):
    def test_csv_table_linearization(self) -> None:
        csv_doc = (
            "Data,Estabelecimento,Categoria,Valor_BRL\n"
            "02/05/2026,SUPERMERCADO VERDE VALE,Alimentacao,342.80\n"
            "05/05/2026,POSTO RODOVIA SUL,Combustivel,245.00\n"
        )
        lin = linearize_tables(csv_doc)
        self.assertIn("Estabelecimento: SUPERMERCADO VERDE VALE", lin)
        self.assertIn("Categoria: Alimentacao", lin)
        self.assertIn("Valor_BRL: 342.80", lin)

    def test_pipe_table_linearization(self) -> None:
        lab_doc = (
            "LABORATORIO VIDAPLENA\n"
            "EXAME | RESULTADO | UNIDADE | REFERENCIA\n"
            "Colesterol LDL | 124 | mg/dL | < 130\n"
        )
        lin = linearize_tables(lab_doc)
        self.assertIn("EXAME: Colesterol LDL | RESULTADO: 124 | UNIDADE: mg/dL", lin)

    def test_denoised_head_strips_barcodes_and_boilerplate(self) -> None:
        noisy = (
            "ELETROSUL DISTRIBUICAO S.A.\n"
            "Referencia: 07/2019   Consumo: 288 kWh\n"
            "83690000002-1 22730048101-7 40019283407-0 20190722882-9\n"
            "Chave de Acesso NF3e: 53260300202303000122660010004910221004910228\n"
            "Aviso: o nao pagamento apos 15 dias sujeita a suspensao.\n"
        )
        head = build_denoised_doc_head(noisy, title="Fatura Mensal 07/2019")
        self.assertIn("ELETROSUL DISTRIBUICAO S.A.", head)
        self.assertIn("288 kWh", head)
        self.assertNotIn("83690000002-1", head)
        self.assertNotIn("53260300202303000122660010004910221004910228", head)
        self.assertNotIn("Aviso:", head)


class TestPrototypeMatcherAndHarness(unittest.TestCase):
    def test_prototype_matcher_enforces_similarity_and_margin(self) -> None:
        class FixedEmbedder:
            def embed_passages(self, texts):
                # Two orthogonal prototypes
                return np.array([[1.0, 0.0], [0.0, 1.0]], dtype=np.float32)[: len(texts)]

            def embed_queries(self, texts):
                return self.embed_passages(texts)

        protos = (
            ArchetypePrototype("a", "proto a", "label a"),
            ArchetypePrototype("b", "proto b", "label b"),
        )
        matcher = PrototypeTaxonomyMatcher(
            FixedEmbedder(), archetypes=protos, min_similarity=0.70, min_margin=0.10
        )
        # Strong match on prototype A
        strong = matcher.match(np.array([0.95, 0.10], dtype=np.float32))
        self.assertEqual([m.archetype_id for m, _ in strong], ["a"])

        # Ambiguous 50/50 vector fails margin gate
        ambiguous = matcher.match(np.array([0.71, 0.70], dtype=np.float32))
        self.assertEqual(ambiguous, [])

        # Weak vector fails similarity gate
        weak = matcher.match(np.array([0.0, 0.0], dtype=np.float32))
        self.assertEqual(weak, [])

    def test_metrics_and_bootstrap_ci(self) -> None:
        qm = score_query(["d1", "d2", "d3"], {"d1": 3, "d2": 0, "d3": 0})
        self.assertAlmostEqual(qm.ndcg_10, 1.0)
        self.assertAlmostEqual(qm.success_1, 1.0)

        mean_d, lo, hi = paired_bootstrap_ci([0.2, 0.4, 0.6], [0.5, 0.7, 0.9])
        self.assertAlmostEqual(mean_d, 0.3, places=5)
        self.assertAlmostEqual(lo, 0.3, places=5)
        self.assertAlmostEqual(hi, 0.3, places=5)

    def test_hermetic_tier1_harness_runs_on_sdc_context_dev(self) -> None:
        embedder = DeterministicHashEmbedder(dim=384)
        report = evaluate_tier1_arms(REPO_ROOT, embedder=embedder, min_proto_sim=0.35, min_proto_margin=0.02)
        self.assertIn("B0_lex", report["arms"])
        self.assertIn("B0_hybrid", report["arms"])
        self.assertIn("T1a", report["arms"])
        self.assertIn("T1b", report["arms"])
        # Even with a simple hash embedder, T1a's deterministic bilingual date normalization
        # should deliver a measurable positive lift over B0_hybrid on sdc-context-dev.
        self.assertGreater(
            report["arms"]["T1a"]["macro_ndcg_10"],
            report["arms"]["B0_hybrid"]["macro_ndcg_10"],
        )


if __name__ == "__main__":
    unittest.main()

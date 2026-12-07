#!/usr/bin/env python3
"""Deterministic synthetic generator for the `sdc-context-dev` evaluation slice.

Generates a 100% fictional, redistributable, MIT-licensed corpus and dev
judgment set targeting contextual document retrieval pain points:
  1. Utility bills (electricity, water, internet, gas) with numeric dates & OCR noise
  2. Bank transfers and proofs of payment (PIX, TED, boleto, wire)
  3. Purchase receipts and invoices (pt & en, cross-lingual)
  4. Civil registry and identity certificates with cryptic filenames
  5. Tax and fiscal documents (IRPF, DARF, W-2, 1099, IPTU)
  6. Table-only documents (CSV & flattened PDF tables: statements, lab results, budgets)
  7. Contracts and legal agreements (car rental vs apartment lease distractors)
  8. Long multi-section documents (PhD thesis, dissertation, manuals, reports)

All names, identifiers, organizations, and numbers are strictly synthetic.
"""

from __future__ import annotations

import hashlib
import json
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

REPO_ROOT = Path(__file__).resolve().parents[2]
CORPUS_ID = "sdc-context-dev"
JUDGMENT_SET_ID = "sdc-context-dev-v1"
CORPUS_DIR = REPO_ROOT / "bench" / "corpora" / "sdc" / CORPUS_ID
QRELS_DIR = REPO_ROOT / "bench" / "qrels" / "sdc" / JUDGMENT_SET_ID

GENERATOR_VERSION = "context-bakeoff/0.1.0"
SEED = "sdc-context-dev-v1"
DRAFTED_BY = "tool:context-bakeoff@0.1.0"
VERIFIED_BY = ["llm:gemini-flash@2026-12-06-s1-3-audit"]


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_text(text: str) -> str:
    return sha256_bytes(text.encode("utf-8"))


def canonical_json(obj: Any) -> str:
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def write_jsonl(path: Path, rows: list[dict[str, Any]]) -> str:
    content = "".join(canonical_json(r) + "\n" for r in rows)
    data = content.encode("utf-8")
    path.write_bytes(data)
    return sha256_bytes(data)


@dataclass
class DocSpec:
    doc_id: str
    rel_path: str  # under files/documents/...
    title: str
    language: str  # pt-BR or en-US
    family: str
    text: str
    modified_at: str = "2026-06-01T12:00:00Z"
    media_type: str = "text/plain"
    fmt: str = "txt"
    passages: list[tuple[str, int, int, str]] = field(default_factory=list)


def split_passages(doc_id: str, text: str) -> list[dict[str, Any]]:
    """Split text into paragraph/section passages with exact UTF-8 byte offsets."""
    raw_blocks = [b for b in text.split("\n\n") if b.strip()]
    passages: list[dict[str, Any]] = []
    cursor = 0
    for idx, block in enumerate(raw_blocks, start=1):
        start_char = text.index(block, cursor)
        end_char = start_char + len(block)
        cursor = end_char
        start_utf8 = len(text[:start_char].encode("utf-8"))
        end_utf8 = len(text[:end_char].encode("utf-8"))
        line_start = text[:start_char].count("\n") + 1
        line_end = line_start + block.count("\n")
        passages.append(
            {
                "_id": f"{doc_id}:p:b-{idx:04d}",
                "boilerplate_family_id": None,
                "document_id": doc_id,
                "end_utf8": end_utf8,
                "kind": "paragraph",
                "locator": {
                    "block_id": f"b-{idx:04d}",
                    "line_end": line_end,
                    "line_start": line_start,
                },
                "start_utf8": start_utf8,
                "text": block,
                "text_sha256": sha256_text(block),
            }
        )
    return passages


def make_long_doc(header: str, sections: list[tuple[str, str]]) -> str:
    parts = [header.strip()]
    for heading, body in sections:
        parts.append(f"{heading}\n{body.strip()}")
    return "\n\n".join(parts) + "\n"


def build_documents() -> list[DocSpec]:
    docs: list[DocSpec] = []

    def add(
        doc_id: str,
        filename: str,
        title: str,
        language: str,
        family: str,
        text: str,
        modified_at: str = "2026-06-01T12:00:00Z",
    ) -> None:
        ext = Path(filename).suffix.lstrip(".") or "txt"
        media = "text/csv" if ext == "csv" else ("text/markdown" if ext == "md" else "text/plain")
        docs.append(
            DocSpec(
                doc_id=doc_id,
                rel_path=f"files/documents/{filename}",
                title=title,
                language=language,
                family=family,
                text=text.strip() + "\n",
                modified_at=modified_at,
                media_type=media,
                fmt=ext,
            )
        )

    # ------------------------------------------------------------------
    # 1. Utility Bills (12 docs: electricity, water, internet, gas; pt & en)
    # ------------------------------------------------------------------
    add(
        "doc-util-001",
        "scan_7419_a.txt",
        "Fatura Mensal 07/2019",
        "pt-BR",
        "utility_bill",
        """ELETROSUL DISTRIBUICAO S.A. - CNPJ 00.101.202/0001-11
NOTA FISCAL / FATURA DE FORNECIMENTO - VIA CLIENTE
Unidade Consumidora: 40019283-4  Classe: Residencial B1  Bifasico
Referencia: 07/2019   Emissao: 09/07/2019   Vencimento: 22/07/2019

Medidor: M-882104   Leitura Anterior: 14210   Leitura Atual: 14498
Consumo Faturado: 288 kWh   Bandeira Tarifaria: Amarela
TE 288 kWh x 0,3120 = R$ 89,86
TUSD 288 kWh x 0,3940 = R$ 113,47
CIP Iluminacao Publica Municipal = R$ 19,40
Total a Pagar: R$ 222,73

AUTENTICACAO MECANICA / LINHA DIGITAVEL
83690000002-1 22730048101-7 40019283407-0 20190722882-9
Aviso: o nao pagamento apos 15 dias da notificacao sujeita a unidade a suspensao do fornecimento.""",
        "2019-07-10T10:00:00Z",
    )

    add(
        "doc-util-002",
        "doc_99201_b.txt",
        "Demonstrativo 03/2026",
        "pt-BR",
        "utility_bill",
        """LUZNORTE DISTRIBUIDORA S.A. - CNPJ 00.202.303/0001-22
FATURA ELETRONICA - GRUPO B RESIDENCIAL
Instalacao: 77102944   Referencia: 03/2026   Vencimento: 14/04/2026
Titular: Gabriel Nogueira Teles   Endereco: Rua das Acacias, 140

Descricao | Quantidade | Tarifa | Valor (R$)
Consumo Ativo kWh | 342 | 0,7450 | 254,79
Adicional Bandeira Verde | 342 | 0,0000 | 0,00
Contribuicao Ilum. Publica | 1 | 24,50 | 24,50
TOTAL FATURA: R$ 279,29

Codigo de Barras: 83610000002 79290048202 77102944032 02604140001
Chave de Acesso NF3e: 53260300202303000122660010004910221004910228""",
        "2026-04-02T09:15:00Z",
    )

    add(
        "doc-util-003",
        "download_202610.txt",
        "Segunda Via 10/2026",
        "pt-BR",
        "utility_bill",
        """SOLARGRID REGIONAL DISTRIBUICAO - CNPJ 00.303.404/0001-33
NOTA FISCAL DE CONSUMO ELETRICO - SERIE 004
Codigo do Cliente: 9081273   Mes/Ano Ref: 10/2026   Vencimento: 18/11/2026

Leitura Anterior 02/10/2026: 29810
Leitura Atual 01/11/2026: 30205
Consumo Medido: 395 kWh
Valor Consumo + Encargos Setoriais: R$ 318,60
Iluminacao Publica: R$ 26,10
Valor Total: R$ 344,70

83650000003-2 44700048303-5 90812731026-1 20261118990-4
Consulte historico de consumo dos ultimos 12 meses no portal do consumidor.""",
        "2026-11-03T14:20:00Z",
    )

    add(
        "doc-util-004",
        "anexo_044.txt",
        "Fatura 03/2026",
        "pt-BR",
        "utility_bill",
        """AQUAVERDE SANEAMENTO E ABASTECIMENTO S.A.
FATURA DE SERVICOS DE AGUA E ESGOTAMENTO SANITARIO
Matricula: 551029-8   Competencia: 03/2026   Vencimento: 20/04/2026

Hidrometro: H-440219   Volume Medido: 18 m3
Tarifa Agua Residencial (18 m3): R$ 68,40
Tarifa Coleta e Tratamento de Esgoto: R$ 54,72
Total a Pagar: R$ 123,12

Linha Digitavel: 82640000001-9 23120055102-3 98032026042-0 00001800001-2""",
        "2026-04-05T08:00:00Z",
    )

    add(
        "doc-util-005",
        "file_8831.txt",
        "Fatura Mensal 08/2025",
        "pt-BR",
        "utility_bill",
        """FIBRAMAX TELECOMUNICACOES LTDA - CNPJ 00.404.505/0001-44
DEMONSTRATIVO DE SERVICOS DE BANDA LARGA FIXA
Contrato: FM-991042   Referencia: 08/2025   Vencimento: 10/09/2025

Plano Fibra Optica 600 Mbps Residencial: R$ 119,90
Aluguel Roteador Wi-Fi 6 (Isento): R$ 0,00
Total Liquido: R$ 119,90

Pagamento automatico cadastrado ou via codigo de barras:
84620000001-0 19900099104-2 20250809100-7 00000001199-4""",
        "2025-08-28T11:30:00Z",
    )

    add(
        "doc-util-006",
        "scan_00912.txt",
        "Fatura 05/2026",
        "pt-BR",
        "utility_bill",
        """GASURBANO DISTRIBUIDORA DE GAS CANALIZADO S.A.
FATURA DE FORNECIMENTO - RESIDENCIAL
Codigo Cliente: GU-33019   Ref: 05/2026   Vencimento: 15/06/2026

Consumo Medido: 14,2 m3 (Fator de Correcao 1,012)
Tarifa Gas Natural Encanado: R$ 94,80
Total a Pagar: R$ 94,80

83690000000-4 94800033019-2 20260515060-8 00000142001-1""",
        "2026-06-02T10:10:00Z",
    )

    add(
        "doc-util-007",
        "stmt_2026_03.txt",
        "Monthly Statement 03/2026",
        "en-US",
        "utility_bill",
        """METROGRID POWER & LIGHT LLC
RESIDENTIAL SERVICE STATEMENT
Account Number: 8821-4409-12   Billing Period: 02/28/2026 - 03/31/2026
Statement Date: 04/02/2026   Due Date: 04/24/2026

Meter #MG-77401   Usage: 412 kWh
Supply Charge (412 kWh @ $0.142): $58.50
Delivery & Distribution Charge: $41.20
State Regulatory Fee: $4.85
Amount Due: $104.55

Remittance Stub: 00088214409120001045504242026""",
        "2026-04-02T15:00:00Z",
    )

    add(
        "doc-util-008",
        "stmt_2025_11.txt",
        "Monthly Statement 11/2025",
        "en-US",
        "utility_bill",
        """CLEARSTREAM MUNICIPAL WATER DISTRICT
ACCOUNT STATEMENT - RESIDENTIAL METERED SERVICE
Account: CW-551902   Service Period: 10/25/2025 - 11/24/2025
Due Date: 12/15/2025

Water Consumption: 3,800 gallons   Tier 1 Rate: $34.20
Sewer Service Charge: $28.60
Stormwater Management Fee: $6.00
Total Amount Due: $68.80""",
        "2025-11-26T09:00:00Z",
    )

    add(
        "doc-util-009",
        "doc_41008.txt",
        "Service Notice 01/2025",
        "en-US",
        "utility_bill",
        """NORTHWAVE FIBER INTERNET INC.
MONTHLY BILLING STATEMENT
Customer ID: NW-70419   Billing Cycle: 01/01/2025 - 01/31/2025
Payment Due: 02/10/2025

Gigabit Fiber Residential Plan (1000 Mbps): $79.99
Equipment Rental: $0.00
Taxes & Surcharges: $3.41
Total Balance Due: $83.40""",
        "2025-01-22T12:00:00Z",
    )

    add(
        "doc-util-010",
        "fatura_2024_09.txt",
        "Fatura 09/2024",
        "pt-BR",
        "utility_bill",
        """ELETROSUL DISTRIBUICAO S.A.
NOTA FISCAL DE FORNECIMENTO - RESIDENCIAL B1
Unidade Consumidora: 40019283-4   Referencia: 09/2024   Vencimento: 21/10/2024

Consumo Medido: 265 kWh   Bandeira Tarifaria: Vermelha P1
Energia Eletrica + TUSD + CIP: R$ 248,90
Total a Pagar: R$ 248,90

83690000002-7 48900048101-1 40019283409-3 20241021265-8""",
        "2024-10-05T10:00:00Z",
    )

    add(
        "doc-util-011",
        "doc_2026_02_tel.txt",
        "Fatura Movel 02/2026",
        "pt-BR",
        "utility_bill",
        """VOZBRASIL TELEFONIA MOVEL S.A.
FATURA POS-PAGO - LINHA (11) 99000-0101
Referencia: 02/2026   Vencimento: 12/03/2026

Plano 5G 40 GB + Ligacoes Ilimitadas: R$ 74,90
Roaming Internacional: R$ 0,00
Total Fatura: R$ 74,90""",
        "2026-03-01T08:00:00Z",
    )

    add(
        "doc-util-012",
        "doc_2025_12_gas.txt",
        "Statement 12/2025",
        "en-US",
        "utility_bill",
        """HEARTLAND NATURAL GAS CO.
RESIDENTIAL HEATING STATEMENT
Account: HG-301922   Period: 11/20/2025 - 12/20/2025   Due: 01/12/2026

Gas Delivered: 84 therms
Distribution & Supply Charges: $118.40
Customer Service Charge: $14.00
Total Due: $132.40""",
        "2025-12-22T11:00:00Z",
    )

    # ------------------------------------------------------------------
    # 2. Bank Transfers & Proofs of Payment (12 docs: PIX, TED, boleto, wire)
    # ------------------------------------------------------------------
    add(
        "doc-pay-001",
        "comp_884102.txt",
        "Comprovante de Operacao 12/03/2026",
        "pt-BR",
        "payment_proof",
        """BANCO HORIZONTE S.A. - ISPB 00000101
COMPROVANTE DE TRANSFERENCIA VIA PIX
Data/Hora: 12/03/2026 14:32:18
ID Transacao: E00000101202603121432A91B884102

Pagador: Gabriel Nogueira Teles   CPF: ***.111.222-**
Favorecido: OFICINA MECANICA BELA VISTA LTDA
CNPJ: 00.555.666/0001-77   Chave Pix: financeiro@belavista.example
Valor: R$ 1.480,00
Descricao: Troca de pastilhas de freio e revisao 40000 km
Situacao: EFETIVADO""",
        "2026-03-12T14:35:00Z",
    )

    add(
        "doc-pay-002",
        "comp_773910.txt",
        "Comprovante 28/08/2025",
        "pt-BR",
        "payment_proof",
        """COOPERATIVA ATLANTICO DE CREDITO
COMPROVANTE DE OPERACAO PIX
Data: 28/08/2025 18:10:04
Autenticacao: E00000202202508281810C773910FF

Origem: Gabriel Nogueira Teles   Agencia 0001 Conta 12345-6
Destino: CLINICA ODONTO VIDA INTEGRADA LTDA
CNPJ: 00.777.888/0001-99
Valor Transferido: R$ 620,00
Mensagem: Profilaxia e restauracao molar
Status: LIQUIDADO""",
        "2025-08-28T18:12:00Z",
    )

    add(
        "doc-pay-003",
        "comp_119044.txt",
        "Comprovante TED 05/05/2026",
        "pt-BR",
        "payment_proof",
        """BANCO HORIZONTE S.A.
COMPROVANTE DE TRANSFERENCIA ELETRONICA DISPONIVEL (TED)
Data da Operacao: 05/05/2026   Protocolo: TED-20260505-119044

Remetente: Gabriel Nogueira Teles
Beneficiario: Helena Duarte Imoveis Administradora Ltda
Banco Destino: 341   Agencia: 0412   Conta: 88210-3
Valor: R$ 2.850,00
Finalidade: 00010 - Credito em conta (Aluguel mensal apto 402)
Autenticacao Bancaria: 9F4E-2B1C-88A1-4402""",
        "2026-05-05T10:05:00Z",
    )

    add(
        "doc-pay-004",
        "comp_boleto_04.txt",
        "Recibo de Pagamento 19/04/2026",
        "pt-BR",
        "payment_proof",
        """BANCO HORIZONTE S.A.
COMPROVANTE DE PAGAMENTO DE TITULO DE COBRANCA
Data do Pagamento: 19/04/2026   Vencimento: 20/04/2026
Beneficiario: CONDOMINIO RESIDENCIAL PARQUE DAS FLORES
Codigo de Barras: 23793.38128 60000.000003 00000.000402 1 10420000078500
Valor do Documento: R$ 785,00
Desconto: R$ 0,00   Juros/Multa: R$ 0,00
Valor Pago: R$ 785,00
Controle Interno: PGB-20260419-00412""",
        "2026-04-19T09:30:00Z",
    )

    add(
        "doc-pay-005",
        "comp_pix_escola.txt",
        "Comprovante 07/02/2026",
        "pt-BR",
        "payment_proof",
        """COOPERATIVA ATLANTICO DE CREDITO
COMPROVANTE DE PIX ENVIADO
Data: 07/02/2026 09:14:52   ID: E00000202202602070914K019283

Favorecido: COLEGIO HORIZONTE EDUCACAO BASICA LTDA
Valor: R$ 1.320,00
Observacao: Mensalidade escolar fevereiro + material didatico
Situacao: CONCLUIDO""",
        "2026-02-07T09:15:00Z",
    )

    add(
        "doc-pay-006",
        "wire_2026_03_18.txt",
        "Transfer Confirmation 03/18/2026",
        "en-US",
        "payment_proof",
        """MERIDIAN TRUST BANK N.A.
DOMESTIC WIRE TRANSFER CONFIRMATION
Reference Number: WIR-20260318-88412   Value Date: 03/18/2026

Originator: Daniel Brooks   Account Ending: 4921
Beneficiary: Summit Architectural Consulting LLC
Routing Number: 021000021   Account Ending: 7740
Wire Amount: USD 3,250.00   Fee: USD 15.00
Memo: Phase 1 kitchen renovation engineering drawings
Status: SETTLED / COMPLETED""",
        "2026-03-18T16:40:00Z",
    )

    add(
        "doc-pay-007",
        "ach_2025_10_04.txt",
        "Payment Receipt 10/04/2025",
        "en-US",
        "payment_proof",
        """MERIDIAN TRUST BANK N.A.
ELECTRONIC ACH PAYMENT CONFIRMATION
Confirmation ID: ACH-9910428   Processed: 10/04/2025

Payee: Oakridge Childcare Center
Amount Debited: $1,140.00
Funding Account: Checking ****4921
Memo: October tuition installment
Status: POSTED""",
        "2025-10-04T11:20:00Z",
    )

    add(
        "doc-pay-008",
        "comp_pix_vet.txt",
        "Comprovante 16/11/2025",
        "pt-BR",
        "payment_proof",
        """BANCO HORIZONTE S.A.
COMPROVANTE DE TRANSFERENCIA PIX
Data: 16/11/2025 11:48:20   E2E: E00000101202511161148V00291

Favorecido: HOSPITAL VETERINARIO AMIGO FIEL LTDA
Valor: R$ 410,00
Descricao: Vacina anual V10 e consulta clinica
Situacao: EFETIVADO""",
        "2025-11-16T11:50:00Z",
    )

    add(
        "doc-pay-009",
        "recibo_aluguel_01.txt",
        "Recibo 05/01/2026",
        "pt-BR",
        "payment_proof",
        """RECIBO DE QUITACAO DE LOCACAO
Recebemos de Gabriel Nogueira Teles a importancia de R$ 2.850,00 (dois mil oitocentos e cinquenta reais),
referente ao aluguel do imovel situado na Rua das Acacias 140 Apto 402, competencia 12/2025.
Data da Quitacao: 05/01/2026
Assinado eletronicamente: Helena Duarte Imoveis Ltda.""",
        "2026-01-05T13:00:00Z",
    )

    add(
        "doc-pay-010",
        "transfer_2026_06_02.txt",
        "Zelle Confirmation 06/02/2026",
        "en-US",
        "payment_proof",
        """FIRST VALLEY CREDIT UNION
INSTANT TRANSFER CONFIRMATION
Transaction ID: ZEL-6620194   Date: 06/02/2026

Recipient: Claire Bennett (claire.bennett@example.org)
Amount Sent: $475.00
Note: Shared cabin rental deposit for Lake Tahoe weekend
Status: DELIVERED""",
        "2026-06-02T19:00:00Z",
    )

    add(
        "doc-pay-011",
        "comp_pix_seguro.txt",
        "Comprovante 22/01/2026",
        "pt-BR",
        "payment_proof",
        """BANCO HORIZONTE S.A.
COMPROVANTE DE PAGAMENTO DE BOLETO
Data: 22/01/2026   Autenticacao: 4C11-9902-BB78
Favorecido: PROTEGE SEGUROS AUTO S.A.
Parcela 1/4 Apolice 99201844   Valor Pago: R$ 540,00""",
        "2026-01-22T10:15:00Z",
    )

    add(
        "doc-pay-012",
        "receipt_tuition_en.txt",
        "Receipt 09/03/2025",
        "en-US",
        "payment_proof",
        """PACIFIC EXTENSION UNIVERSITY - BURSAR OFFICE
OFFICIAL PAYMENT CONFIRMATION
Receipt #: PEU-2025-8841   Date: 09/03/2025
Student: Daniel Brooks   Program: Certificate in Data Systems
Payment Method: Card Ending 8812   Amount Paid: $1,890.00
Balance Remaining: $0.00""",
        "2025-09-03T14:00:00Z",
    )

    # ------------------------------------------------------------------
    # 3. Purchase Receipts & Invoices (8 docs: camera, laptop, appliance, etc.)
    # ------------------------------------------------------------------
    add(
        "doc-inv-001",
        "new_document_m4200.txt",
        "Order Invoice 12/14/2011",
        "en-US",
        "purchase_receipt",
        """APEX PHOTO & OPTICS - 420 NINTH AVE, NEW YORK, NY
SALES ORDER & PACKING SLIP
Order #: 99482104   Order Date: 12/14/2011   Ship Date: 12/15/2011
Bill To: Rafael Monteiro   Payment: Credit Card ****3041

Qty | SKU | Item Description | Unit Price | Extended
1 | NK-M4200-K | Nikonos M4200 Digital SLR Body w/ 18-55mm VR Lens | $549.95 | $549.95
1 | SD-32G-CL10 | SanFlash 32GB SDHC Class 10 Memory Card | $29.95 | $29.95
1 | BG-SLR-02 | Padded Shoulder Holster Case | $24.50 | $24.50

Subtotal: $604.40   Shipping: $0.00   Total Charged: $604.40
30-day return window requires original serial number and packing slip.""",
        "2011-12-15T16:00:00Z",
    )

    add(
        "doc-inv-002",
        "danfe_551029.txt",
        "DANFE 19/02/2026",
        "pt-BR",
        "purchase_receipt",
        """DANFE - DOCUMENTO AUXILIAR DA NOTA FISCAL ELETRONICA
Emitente: TECHSTORE INFORMATICA COMERCIO LTDA - CNPJ 00.811.922/0001-05
NF-e No. 000.551.029   Serie: 002   Data Emissao: 19/02/2026
Chave de Acesso: 35260200811922000105550020005510291005510294

Item 01: Notebook UltraSlim 14" 16GB RAM 512GB NVMe (Cod. NB-14PRO)
Qtd: 1 UN   Valor Unit: R$ 4.799,00   ICMS: 18%
Valor Total da Nota: R$ 4.799,00   Garantia Fabricante: 12 meses""",
        "2026-02-19T17:10:00Z",
    )

    add(
        "doc-inv-003",
        "danfe_338120.txt",
        "DANFE 04/07/2025",
        "pt-BR",
        "purchase_receipt",
        """DANFE - DOCUMENTO AUXILIAR DA NOTA FISCAL ELETRONICA
Emitente: CASA ELETRO MAGAZINES S.A. - CNPJ 00.912.345/0001-88
NF-e No. 000.338.120   Data Emissao: 04/07/2025

Item 01: Refrigerador Frost Free Duplex Inox 410L 220V
Qtd: 1 UN   Valor Total dos Produtos: R$ 3.490,00   Frete: R$ 89,00
Valor Total da Nota: R$ 3.579,00""",
        "2025-07-04T15:00:00Z",
    )

    add(
        "doc-inv-004",
        "inv_bike_2025.txt",
        "Sales Receipt 05/21/2025",
        "en-US",
        "purchase_receipt",
        """TRAILHEAD CYCLERY & GEAR
RETAIL SALES RECEIPT #TH-2025-4410   Date: 05/21/2025

1 x GravelMaster Carbon 54cm Bicycle (Frame #GM54-90128): $2,150.00
1 x MIPS Road Helmet Matte Black: $115.00
Sales Tax (7.5%): $169.88
Total Paid (Visa ****7741): $2,434.88""",
        "2025-05-21T13:25:00Z",
    )

    add(
        "doc-inv-005",
        "nfse_dentista.txt",
        "NFS-e 29/08/2025",
        "pt-BR",
        "purchase_receipt",
        """PREFEITURA MUNICIPAL DE CAMPINAS - NOTA FISCAL DE SERVICOS ELETRONICA (NFS-e)
Numero: 2025/0008412   Data Emissao: 29/08/2025
Prestador: CLINICA ODONTO VIDA INTEGRADA LTDA
Tomador: Gabriel Nogueira Teles
Discriminacao: Servicos odontologicos - profilaxia e restauracao em resina composta.
Valor dos Servicos: R$ 620,00   ISS (2%): R$ 12,40""",
        "2025-08-29T09:00:00Z",
    )

    add(
        "doc-inv-006",
        "inv_monitor_2026.txt",
        "Order Confirmation 01/11/2026",
        "en-US",
        "purchase_receipt",
        """CLEARVIEW DISPLAYS DIRECT
INVOICE #CV-882910   Date: 01/11/2026

1 x ProColor 27-inch 4K IPS USB-C Monitor (S/N PC27-449102): $429.00
1 x Articulating Desk Arm Mount: $69.00
Total: $498.00   Status: PAID IN FULL""",
        "2026-01-11T11:45:00Z",
    )

    add(
        "doc-inv-007",
        "nf_pneus_2026.txt",
        "NF-e 11/03/2026",
        "pt-BR",
        "purchase_receipt",
        """DANFE - NOTA FISCAL ELETRONICA No. 000.194.220
Emitente: AUTO CENTER RODOVIA PNEUS LTDA
Data Emissao: 11/03/2026

4 x Pneu Aro 16 205/55R16 91V Touring: R$ 1.960,00
Alinhamento e Balanceamento 3D: R$ 180,00
Valor Total da Nota: R$ 2.140,00""",
        "2026-03-11T16:20:00Z",
    )

    add(
        "doc-inv-008",
        "inv_chair_2024.txt",
        "Purchase Order 11/08/2024",
        "en-US",
        "purchase_receipt",
        """ERGOWORKS OFFICE FURNITURE
INVOICE #EW-40192   Date: 11/08/2024
1 x ErgoMesh Task Chair with Lumbar Support (Graphite): $645.00
Delivery & Assembly: $45.00   Total Charged: $690.00""",
        "2024-11-08T10:30:00Z",
    )

    # ------------------------------------------------------------------
    # 4. Civil Registry & Identity Certificates (6 docs, cryptic filenames!)
    # ------------------------------------------------------------------
    add(
        "doc-cert-001",
        "xkq92mza01.txt",
        "Registro 08/07/2008",
        "pt-BR",
        "civil_certificate",
        """REPUBLICA FEDERATIVA DO BRASIL - REGISTRO CIVIL DAS PESSOAS NATURAIS
OFICIO DO 2o SUBDISTRITO - COMARCA DE CAMPINAS - SP
Matricula: 114209 01 55 2008 1 00412 088 0091824 19

Nome: LUCAS FERREIRA ALMEIDA
Data de Nascimento: 08/07/2008 (Oito de Julho de Dois Mil e Oito)
Hora: 09:42   Municipio de Nascimento: Campinas - SP   Sexo: Masculino
Filiacao: Gabriel Nogueira Teles e Marina Ferreira Almeida
Averbacoes: Nenhuma.   Certidao emitida em conformidade com o Provimento CNJ.""",
        "2008-07-14T10:00:00Z",
    )

    add(
        "doc-cert-002",
        "zpw814kqt.txt",
        "Registro 15/10/2005",
        "pt-BR",
        "civil_certificate",
        """REGISTRO CIVIL DAS PESSOAS NATURAIS - 1o OFICIO DE CURITIBA - PR
CERTIDAO DE CASAMENTO
Matricula: 082104 01 55 2005 2 00119 042 0044210 55

Contraentes: Gabriel Nogueira Teles e Marina Ferreira Almeida
Data da Celebracao: 15/10/2005
Regime de Bens: Comunhao Parcial de Bens
O referido e verdade e dou fe.""",
        "2005-10-18T11:00:00Z",
    )

    add(
        "doc-cert-003",
        "img_scan_771.txt",
        "Diploma 18/12/2014",
        "pt-BR",
        "civil_certificate",
        """UNIVERSIDADE FEDERAL DO PLANALTO CENTRAL
A Reitoria da Universidade Federal do Planalto Central, no uso de suas atribuicoes,
confere o grau de BACHAREL EM ENGENHARIA ELETRICA a Gabriel Nogueira Teles,
concluido em 18/12/2014. Registro MEC no. 441920-UFPC, Livro 19, Folha 204.""",
        "2014-12-20T12:00:00Z",
    )

    add(
        "doc-cert-004",
        "vax_record_99.txt",
        "Immunization Record 04/12/2024",
        "en-US",
        "civil_certificate",
        """INTERNATIONAL CERTIFICATE OF VACCINATION OR PROPHYLAXIS
Holder: Daniel Brooks   DOB: 04/19/1984
Vaccine: Yellow Fever (Live Attenuated)   Batch: YF-2024-8812
Date Administered: 04/12/2024   Clinic: Pacific Travel Health Center
Valid For: Life (per WHO IHR 2005 amendment)""",
        "2024-04-12T15:00:00Z",
    )

    add(
        "doc-cert-005",
        "doc_cnh_renov.txt",
        "Protocolo 03/02/2026",
        "pt-BR",
        "civil_certificate",
        """DEPARTAMENTO ESTADUAL DE TRANSITO - DETRAN
COMPROVANTE DE RENOVACAO DE HABILITACAO NACIONAL
Registro: 00441928371   Categoria: B   Data Emissao: 03/02/2026   Validade: 03/02/2036
Exame de Aptidao Fisica e Mental: APTO   Taxa paga via guia DARE.""",
        "2026-02-03T10:30:00Z",
    )

    add(
        "doc-cert-006",
        "cert_res_2026.txt",
        "Declaracao 10/05/2026",
        "pt-BR",
        "civil_certificate",
        """DECLARACAO DE RESIDENCIA E DOMICILIO
Declaro para os devidos fins que Gabriel Nogueira Teles reside na Rua das Acacias, 140,
Apto 402, Bairro Jardim Paulista, Campinas - SP, CEP 13000-000, desde 01/2022.
Data: 10/05/2026.""",
        "2026-05-10T10:00:00Z",
    )

    # ------------------------------------------------------------------
    # 5. Tax & Fiscal Documents (10 docs: IRPF, DARF, W-2, 1099, IPTU)
    # ------------------------------------------------------------------
    add(
        "doc-tax-001",
        "recibo_2025_04.txt",
        "Recibo de Entrega 2025",
        "pt-BR",
        "tax_doc",
        """MINISTERIO DA FAZENDA - SECRETARIA ESPECIAL DA RECEITA FEDERAL DO BRASIL
RECIBO DE ENTREGA - DECLARACAO DE AJUSTE ANUAL (EXERCICIO 2025 / ANO-CALENDARIO 2024)
Contribuinte: Gabriel Nogueira Teles   CPF: 000.111.222-33
Numero do Recibo: 41.20.881920-44   Transmitido em: 24/04/2025 21:14:09

Resumo Tributario:
Total de Rendimentos Tributaveis: R$ 148.920,00
Deducoes Legais (Previdencia + Instrucao + Saude): R$ 26.410,00
Base de Calculo: R$ 122.510,00
Imposto Devido: R$ 21.840,50   Imposto Retido na Fonte: R$ 23.190,00
Imposto a Restituir: R$ 1.349,50""",
        "2025-04-24T21:15:00Z",
    )

    add(
        "doc-tax-002",
        "guia_022026.txt",
        "Guia 02/2026",
        "pt-BR",
        "tax_doc",
        """DOCUMENTO DE ARRECADACAO DE RECEITAS FEDERAIS - DARF
Periodo de Apuracao: 28/02/2026   CPF/CNPJ: 000.111.222-33
Codigo da Receita: 0190 (Carne-Leao Pessoa Fisica)
Data de Vencimento: 31/03/2026

Valor do Principal: R$ 684,20
Valor da Multa: R$ 0,00   Valor dos Juros: R$ 0,00
Valor Total: R$ 684,20
Codigo de Barras: 85840000006-1 84200385260-4 33101900001-2 00000000684-9""",
        "2026-03-20T10:00:00Z",
    )

    add(
        "doc-tax-003",
        "informe_2025_bk.txt",
        "Informe 2025",
        "pt-BR",
        "tax_doc",
        """BANCO HORIZONTE S.A. - CNPJ 00.100.200/0001-01
COMPROVANTE DE RENDIMENTOS FINANCEIROS - ANO-CALENDARIO 2025
Titular: Gabriel Nogueira Teles

Saldo em Conta Corrente em 31/12/2025: R$ 12.450,00
Aplicacoes em Renda Fixa (CDB / LCI): R$ 84.300,00
Rendimentos Sujeitos a Tributacao Exclusiva na Fonte: R$ 7.890,40
Rendimentos Isentos (LCI/LCA): R$ 2.110,00""",
        "2026-02-26T09:00:00Z",
    )

    add(
        "doc-tax-004",
        "form_2025_ns.txt",
        "Form W-2 2025",
        "en-US",
        "tax_doc",
        """FORM W-2 WAGE AND TAX STATEMENT - TAX YEAR 2025
Employer: Northstar Labs Inc.   EIN: 00-9182736
Employee: Daniel Brooks   SSN: XXX-XX-4921

Box 1 Wages, tips, other compensation: $138,400.00
Box 2 Federal income tax withheld: $24,912.00
Box 3 Social security wages: $138,400.00   Box 4 SS tax withheld: $8,580.80
Box 5 Medicare wages: $138,400.00   Box 6 Medicare tax withheld: $2,006.80
Box 16 State wages (WA): $138,400.00""",
        "2026-01-28T10:00:00Z",
    )

    add(
        "doc-tax-005",
        "form_1099_2025.txt",
        "Form 1099-NEC 2025",
        "en-US",
        "tax_doc",
        """FORM 1099-NEC NONEMPLOYEE COMPENSATION - 2025
Payer: Cascade Advisory Partners LLC   TIN: 00-7741290
Recipient: Daniel Brooks

Box 1 Nonemployee compensation: $14,600.00
Box 4 Federal income tax withheld: $0.00
Copy B - For Recipient (Report on Schedule C).""",
        "2026-01-30T11:00:00Z",
    )

    add(
        "doc-tax-006",
        "guia_iptu_2026.txt",
        "Carne 2026",
        "pt-BR",
        "tax_doc",
        """PREFEITURA MUNICIPAL DE CAMPINAS - SECRETARIA DE FINANCAS
NOTIFICACAO DE LANCAMENTO - IPTU / TAXA DE LIXO - EXERCICIO 2026
Inscricao Imobiliaria: 3421.08.11.0042.01004
Endereco do Imovel: Rua das Acacias, 140 Apto 402
Valor Venal: R$ 410.000,00   Cota Unica (5% desconto): R$ 1.824,00
Vencimento Cota Unica: 10/02/2026""",
        "2026-01-15T08:00:00Z",
    )

    add(
        "doc-tax-007",
        "guia_ipva_2026.txt",
        "Guia Veiculo 2026",
        "pt-BR",
        "tax_doc",
        """SECRETARIA DA FAZENDA DO ESTADO DE SAO PAULO
GUIA DE RECOLHIMENTO - IPVA EXERCICIO 2026
RENAVAM: 00192837465   Placa: ABC-1D23   Ano Fab: 2022
Valor Venal Tabela FIPE: R$ 82.000,00   Aliquota: 4,0%
Valor Integral: R$ 3.280,00   Cota Unica com Desconto (3%): R$ 3.181,60
Vencimento: 16/01/2026""",
        "2026-01-06T09:00:00Z",
    )

    add(
        "doc-tax-008",
        "recibo_2024_04.txt",
        "Recibo de Entrega 2024",
        "pt-BR",
        "tax_doc",
        """RECEITA FEDERAL DO BRASIL
RECIBO DE ENTREGA - DECLARACAO DE AJUSTE ANUAL (EXERCICIO 2024 / ANO-CALENDARIO 2023)
Contribuinte: Gabriel Nogueira Teles   CPF: 000.111.222-33
Numero do Recibo: 38.11.704219-10   Transmitido em: 19/04/2024
Rendimentos Tributaveis: R$ 134.200,00   Imposto a Restituir: R$ 892,10""",
        "2024-04-19T18:00:00Z",
    )

    add(
        "doc-tax-009",
        "tax_prop_2025.txt",
        "Property Assessment 2025",
        "en-US",
        "tax_doc",
        """KING COUNTY TREASURY OPERATIONS
ANNUAL REAL PROPERTY TAX STATEMENT - YEAR 2025
Parcel Number: 441920-0812   Assessed Value: $540,000
First Half Due 04/30/2025: $2,715.00
Second Half Due 10/31/2025: $2,715.00
Total Annual Levy: $5,430.00""",
        "2025-02-14T10:00:00Z",
    )

    add(
        "doc-tax-010",
        "inss_gps_0426.txt",
        "GPS 04/2026",
        "pt-BR",
        "tax_doc",
        """GUIA DA PREVIDENCIA SOCIAL - GPS
Codigo de Pagamento: 1007 (Contribuinte Individual Mensal)
Competencia: 04/2026   NIT/PIS: 120.00441.92-8
Valor do INSS: R$ 912,00   Vencimento: 15/05/2026""",
        "2026-05-04T11:00:00Z",
    )

    # ------------------------------------------------------------------
    # 6. Table-Only Documents (10 docs: CSV & flattened tables)
    # ------------------------------------------------------------------
    add(
        "doc-tbl-001",
        "export_05_2026.csv",
        "Extrato 05/2026",
        "pt-BR",
        "table_only",
        """Data,Estabelecimento,Categoria,Parcela,Valor_BRL
02/05/2026,SUPERMERCADO VERDE VALE,Alimentacao,1/1,342.80
05/05/2026,POSTO RODOVIA SUL,Combustivel,1/1,245.00
09/05/2026,LIVRARIA HORIZONTE,Educacao,1/2,129.50
14/05/2026,COMPANHIA AEREA AZULADA,Viagem,1/4,480.00
19/05/2026,DROGARIA CENTRAL,Saude,1/1,87.40
24/05/2026,RESTAURANTE CANTINA BELLA,Alimentacao,1/1,196.00
28/05/2026,NUVEM CLOUD SERVICES,Assinatura,1/1,59.90""",
        "2026-06-01T08:00:00Z",
    )

    add(
        "doc-tbl-002",
        "lab_2026_03.txt",
        "Laudo 18/03/2026",
        "pt-BR",
        "table_only",
        """LABORATORIO DIAGNOSTICO VIDAPLENA - COLETA: 18/03/2026
Paciente: Gabriel Nogueira Teles   Protocolo: LAB-2026-88412

EXAME | RESULTADO | UNIDADE | REFERENCIA
Hemoglobina | 14.8 | g/dL | 13.5 a 17.5
Hematocrito | 44.1 | % | 40.0 a 50.0
Leucocitos | 6200 | /mm3 | 4000 a 11000
Glicemia de Jejum | 91 | mg/dL | 70 a 99
Hemoglobina Glicada HbA1c | 5.3 | % | < 5.7
Colesterol Total | 198 | mg/dL | < 190
Colesterol LDL | 124 | mg/dL | < 130
Colesterol HDL | 52 | mg/dL | > 40
Triglicerideos | 110 | mg/dL | < 150
TSH Ultrassensivel | 2.14 | uUI/mL | 0.45 a 4.50""",
        "2026-03-19T14:00:00Z",
    )

    add(
        "doc-tbl-003",
        "budget_q2_2026.csv",
        "Budget Q2 2026",
        "en-US",
        "table_only",
        """Department,Line_Item,Q2_Planned_USD,Q2_Actual_USD,Variance_USD
Engineering,Cloud Compute Cluster,18500,19240,-740
Engineering,CI Build Runners,4200,3980,220
Security,Penetration Audit,12000,12000,0
Operations,Support Tooling,3600,3450,150
Product,Usability Lab Sessions,5000,4100,900
Legal,Patent Filing Fees,8500,9100,-600""",
        "2026-06-30T17:00:00Z",
    )

    add(
        "doc-tbl-004",
        "condo_balancete_0426.txt",
        "Demonstrativo 04/2026",
        "pt-BR",
        "table_only",
        """CONDOMINIO PARQUE DAS FLORES - RATEIO 04/2026
RUBRICA | TOTAL_CONDOMINIO | FRACAO_APTO_402
Folha de Pagamento Portaria | 18400.00 | 368.00
Energia Areas Comuns | 3200.00 | 64.00
Manutencao Elevadores | 2900.00 | 58.00
Agua e Esgoto Coletivo | 4100.00 | 82.00
Fundo de Reserva 10% | 2860.00 | 57.20
Seguro Predial Parcela | 1550.00 | 31.00
Limpeza e Jardinagem | 6240.00 | 124.80""",
        "2026-05-02T09:00:00Z",
    )

    add(
        "doc-tbl-005",
        "timesheet_2026_04.csv",
        "Hours Log 04/2026",
        "en-US",
        "table_only",
        """Date,Client,Task_Code,Hours,Rate_USD,Total_USD
04/03/2026,Northstar Labs,ARCH-01,6.5,140,910.00
04/08/2026,Northstar Labs,PERF-04,8.0,140,1120.00
04/14/2026,Cascade Advisory,REV-02,5.0,150,750.00
04/21/2026,Northstar Labs,BENCH-09,7.5,140,1050.00
04/28/2026,Cascade Advisory,DOC-03,4.0,150,600.00""",
        "2026-04-30T18:00:00Z",
    )

    add(
        "doc-tbl-006",
        "manut_carro.csv",
        "Historico Veiculo",
        "pt-BR",
        "table_only",
        """Data,Km,Servico,Oficina,Custo_BRL
14/02/2024,20100,Troca de oleo 5W30 e filtro,Oficina Bela Vista,420.00
08/11/2024,30450,Troca filtro ar cabine e velas,Oficina Bela Vista,690.00
11/03/2026,40120,4 pneus 205/55R16 + alinhamento,Auto Center Rodovia,2140.00
12/03/2026,40140,Pastilhas de freio e revisao 40k,Oficina Bela Vista,1480.00""",
        "2026-03-13T10:00:00Z",
    )

    add(
        "doc-tbl-007",
        "card_stmt_2026_05.csv",
        "Card Activity 05/2026",
        "en-US",
        "table_only",
        """Post_Date,Merchant,Category,Amount_USD
05/04/2026,WHOLE HARVEST MARKET,Groceries,164.22
05/09/2026,PACIFIC RAIL TRANSIT,Transit,48.00
05/15/2026,CLOUDHOSTING INFRA,Software,89.00
05/20/2026,HARBOR DENTAL GROUP,Medical,215.00
05/27/2026,SUMMIT HARDWARE SUPPLY,Home,132.45""",
        "2026-06-01T10:00:00Z",
    )

    add(
        "doc-tbl-008",
        "blood_panel_2025.txt",
        "Lab Report 11/10/2025",
        "en-US",
        "table_only",
        """NORTHWEST CLINICAL LABS - COLLECTION DATE: 11/10/2025
Patient: Daniel Brooks   Order #: NWL-559102

ANALYTE | VALUE | UNITS | REFERENCE_RANGE
Fasting Glucose | 94 | mg/dL | 70-99
Total Cholesterol | 186 | mg/dL | <200
LDL Cholesterol | 112 | mg/dL | <130
HDL Cholesterol | 56 | mg/dL | >40
Triglycerides | 92 | mg/dL | <150
Vitamin D 25-OH | 38 | ng/mL | 30-100""",
        "2025-11-12T09:00:00Z",
    )

    add(
        "doc-tbl-009",
        "inventario_ti.csv",
        "Asset Register 2026",
        "pt-BR",
        "table_only",
        """Patrimonio,Equipamento,Numero_Serie,Aquisicao,Local
TI-001,Notebook UltraSlim 14,SN-NB14-8821,19/02/2026,Escritorio Casa
TI-002,Monitor ProColor 27 4K,PC27-449102,11/01/2026,Escritorio Casa
TI-003,Roteador Wi-Fi 6 Dual,RT6-991042,15/08/2025,Sala
TI-004,NAS 2-Bay 8TB RAID1,NAS-441029,02/04/2024,Escritorio Casa""",
        "2026-03-01T10:00:00Z",
    )

    add(
        "doc-tbl-010",
        "portfolio_2025_12.csv",
        "Holdings 12/2025",
        "en-US",
        "table_only",
        """Ticker,Asset_Class,Shares,Avg_Cost_USD,Market_Value_USD
VTI,US Equity ETF,120,235.40,33120.00
VXUS,Intl Equity ETF,200,58.10,12640.00
BND,Total Bond ETF,150,72.80,11025.00
SGOV,Short Treasury ETF,100,100.30,10045.00""",
        "2025-12-31T21:00:00Z",
    )

    # ------------------------------------------------------------------
    # 7. Contracts & Legal Agreements (6 docs)
    # ------------------------------------------------------------------
    add(
        "doc-ctr-001",
        "termo_vr_0626.txt",
        "Termo 03/06/2026",
        "pt-BR",
        "contract",
        """LOCADORA VIARAPIDA FROTA S.A. - CNPJ 00.612.713/0001-50
TERMO DE LOCACAO DE VEICULO AUTOMOTOR No. VR-2026-44102
Locatario: Gabriel Nogueira Teles   CNH: 00441928371
Retirada: 03/06/2026 10:00 (Aeroporto Viracopos)
Devolucao Prevista: 10/06/2026 10:00   Diarias: 7

Objeto: Veiculo Grupo C Seda Compacto Automatico, Placa XYZ-9E88, Quilometragem Livre.
Protecao Parcial (LDW) incluida com coparticipacao de R$ 2.500,00.
Clausula 4: O locatario compromete-se a devolver o automovel com o tanque cheio no mesmo nivel de combustivel da retirada.
Valor Estimado Total: R$ 1.295,00.""",
        "2026-06-03T10:05:00Z",
    )

    add(
        "doc-ctr-002",
        "contrato_imovel_402.txt",
        "Instrumento Particular 01/2022",
        "pt-BR",
        "contract",
        """INSTRUMENTO PARTICULAR DE LOCACAO RESIDENCIAL URBANA
Locador: Helena Duarte Imoveis Administradora Ltda (Procuradora)
Locatario: Gabriel Nogueira Teles
Imovel: Apartamento 402, Rua das Acacias 140, Campinas - SP.

Prazo: 30 meses com inicio em 01/01/2022 e prorrogacao automatica por prazo indeterminado.
Aluguel Mensal Reajustado (IGPM/IPCA): R$ 2.850,00, vencimento todo dia 05.
Garantia Locaticia: Caucao de 3 meses depositada em poupanca vinculada.
Encargos de condominio, IPTU e consumo de agua/energia sao de responsabilidade do locatario.""",
        "2022-01-02T14:00:00Z",
    )

    add(
        "doc-ctr-003",
        "agreement_fleet_en.txt",
        "Agreement 07/14/2025",
        "en-US",
        "contract",
        """HORIZON MOBILITY RENTALS INC.
SHORT-TERM VEHICLE LEASE AGREEMENT #HM-774102
Renter: Daniel Brooks   Pickup: 07/14/2025 (Seattle Airport)   Return: 07/19/2025
Assigned Vehicle: Midsize Hybrid SUV, License Plate WA-882KPL, Unlimited Mileage.
Daily Rate: $64.00 x 5 days + Airport Concession Recovery Fee + Loss Damage Waiver = $412.80.
Fuel Policy: Return full to avoid refueling surcharge of $8.50 per gallon.""",
        "2025-07-14T09:00:00Z",
    )

    add(
        "doc-ctr-004",
        "msa_software_2026.txt",
        "Contrato Servicos 02/2026",
        "pt-BR",
        "contract",
        """CONTRATO DE PRESTACAO DE SERVICOS DE ENGENHARIA DE SOFTWARE
Contratante: Solucoes Digitais Cerrado Ltda
Contratado: Nogueira Consultoria Tecnologica ME
Vigencia: 01/02/2026 a 31/01/2027   Valor Hora Tecnica: R$ 220,00
Propriedade Intelectual: Todo codigo-fonte desenvolvido sob ordens de servico e cedido integralmente a Contratante apos quitacao.""",
        "2026-02-01T10:00:00Z",
    )

    add(
        "doc-ctr-005",
        "nda_northstar.txt",
        "Confidentiality Agreement 2025",
        "en-US",
        "contract",
        """MUTUAL NON-DISCLOSURE AGREEMENT (NDA)
Effective Date: 03/01/2025
Parties: Northstar Labs Inc. and Daniel Brooks Consulting.
Confidential Information includes source code, benchmark datasets, hardware schematics, and unreleased product roadmaps.
Obligation Term: Three (3) years from disclosure date.""",
        "2025-03-01T10:00:00Z",
    )

    add(
        "doc-ctr-006",
        "policy_home_2026.txt",
        "Apolice 2026",
        "pt-BR",
        "contract",
        """PROTEGE SEGUROS RESIDENCIAIS S.A.
APOLICE DE SEGURO RESIDENCIAL No. RES-2026-55190
Vigencia: 01/03/2026 a 01/03/2027   Imovel Segurado: Rua das Acacias 140 Apto 402
Coberturas: Incendio/Raio/Explosao (R$ 350.000), Danos Eletricos (R$ 15.000), Responsabilidade Civil Familiar (R$ 50.000).
Premio Anual Total: R$ 488,00.""",
        "2026-03-01T11:00:00Z",
    )

    # ------------------------------------------------------------------
    # 8. Long Multi-Page Documents (8 docs: thesis, dissertation, manuals, reports)
    # ------------------------------------------------------------------
    add(
        "doc-long-001",
        "arquivo_final_v3.md",
        "Consenso Distribuido em Redes de Borda",
        "pt-BR",
        "long_doc",
        make_long_doc(
            """UNIVERSIDADE ESTADUAL DO LESTE - PROGRAMA DE POS-GRADUACAO EM CIENCIA DA COMPUTACAO
TESE DE DOUTORADO
Autor: Rafael Monteiro   Orientadora: Profa. Dra. Beatriz Lacerda   Ano: 2025
Titulo: Protocolos de Consenso Tolerantes a Falhas Bizantinas em Redes de Borda com Baixa Potencia""",
            [
                (
                    "1. Introducao",
                    "Sistemas embarcados distribuidos operam sob restricoes severas de energia, largura de banda e latencia intermitente. "
                    "Esta pesquisa investiga algoritmos de replicacao de estado capazes de manter consistencia forte quando ate um terco dos nos apresenta comportamento arbitrario. "
                    "Ao contrario de clusters em datacenters, nos de borda sofrem particoes frequentes e variacao termica.",
                ),
                (
                    "2. Modelo de Sistema e Premissas",
                    "Assumimos uma rede parcialmente sincrona com N = 3f + 1 processos, onde f representa o limite superior de falhas simultaneas. "
                    "Cada processo possui identificacao criptografica baseada em assinaturas Ed25519 e armazenamento persistente em memoria flash de baixa escrita. "
                    "O relogio logico local avanca em rodadas de visao coordenadas por um lider rotativo.",
                ),
                (
                    "3. Arquitetura do Protocolo Adaptativo",
                    "O protocolo reduz o numero de mensagens de O(N^2) para O(N) no caminho otimista por meio de agregacao de assinaturas por limiar. "
                    "Quando um timeout de visao dispara, os nos executam uma troca de lider deterministica que preserva qualquer bloco ja preparado em quorum de 2f + 1 replicas. "
                    "Um mecanismo de compactacao de log descarta entradas anteriores ao ultimo checkpoint estavel.",
                ),
                (
                    "4. Metodologia de Injecao de Falhas",
                    "Para avaliar a resiliencia operacional, construimos um banco de testes com 16 placas ARM de baixo consumo conectadas por enlaces emulados com perda de pacotes entre 1% e 8%. "
                    "Foram injetados tres cenarios de degradacao: queda abrupta do lider, atraso assimetrico de mensagens de preparo e envio de votos duplicados com assinaturas conflitantes. "
                    "Em cada execucao coletamos latencia p50, p95 e p99 de confirmacao, alem do consumo energetico medio em watts.",
                ),
                (
                    "5. Resultados Experimentais de Latencia",
                    "No cenario nominal sem falhas, a latencia mediana de confirmacao ficou em 14,2 ms com vazao sustentada de 1.840 operacoes por segundo. "
                    "Sob injecao de falha silenciosa do lider, o tempo medio de recuperacao de visao foi de 82 ms, mantendo zero perda de operacoes ja confirmadas. "
                    "A sobrecarga de CPU para verificacao em lote de assinaturas permaneceu abaixo de 19% em nucleos Cortex-A55.",
                ),
                (
                    "6. Conclusao e Trabalhos Futuros",
                    "Os resultados demonstram que e viavel executar replicacao tolerante a falhas bizantinas em hardware de borda sem aceleracao dedicada. "
                    "Trabalhos futuros incluem integracao com canais de radio LoRaWAN de alta latencia e prova formal automatizada de seguranca em TLA+.",
                ),
            ],
        ),
        "2025-11-15T10:00:00Z",
    )

    add(
        "doc-long-002",
        "final_submission_2024.md",
        "Microgrid Battery Dispatch Optimization",
        "en-US",
        "long_doc",
        make_long_doc(
            """PACIFIC INSTITUTE OF TECHNOLOGY - DEPARTMENT OF ELECTRICAL ENGINEERING
MASTER OF SCIENCE DISSERTATION
Author: Claire Bennett   Advisor: Prof. Arthur Lin   Date: 06/2024
Title: Predictive Battery Dispatch and Degradation-Aware Control in Islanded Solar Microgrids""",
            [
                (
                    "1. Problem Statement",
                    "Remote islanded microgrids rely heavily on photovoltaic arrays paired with lithium-iron-phosphate (LFP) battery banks. "
                    "Naive greedy charging accelerates calendar and cyclic cell degradation during high-irradiance summer afternoons. "
                    "This work formulates a rolling-horizon mixed-integer convex controller that balances diesel backup avoidance against state-of-health preservation.",
                ),
                (
                    "2. Cell Aging Model",
                    "Capacity fade is modeled as a separable function of depth-of-discharge, average state-of-charge, and cell temperature measured at the rack manifold. "
                    "Operating above 85% state-of-charge at 38 degrees Celsius doubles the yearly SEI layer growth rate compared to a 20% to 75% cycling window.",
                ),
                (
                    "3. Irradiance Forecasting Pipeline",
                    "Short-term cloud transients are predicted 15 to 120 minutes ahead using sky-imager optical flow vectors combined with local pyranometer telemetry. "
                    "Quantile regression outputs P10, P50, and P90 solar generation envelopes that feed directly into the chance-constrained optimizer.",
                ),
                (
                    "4. Field Trial Results",
                    "Over a 9-month deployment on a 250 kWh community microgrid, the degradation-aware controller cut diesel generator runtime by 31% while reducing estimated annual capacity loss from 4.8% to 2.9%. "
                    "Inverter round-trip efficiency averaged 91.4% across 180 full-equivalent cycles.",
                ),
                (
                    "5. Discussion",
                    "The controller requires less than 40 milliseconds per 5-minute dispatch step on a fanless industrial gateway, making it practical for off-grid deployments without cloud connectivity.",
                ),
            ],
        ),
        "2024-06-18T14:00:00Z",
    )

    add(
        "doc-long-003",
        "manual_x400_rev2.md",
        "AeroMill X400 Operator Manual",
        "en-US",
        "long_doc",
        make_long_doc(
            """PRECISION MOTION SYSTEMS - OPERATOR AND MAINTENANCE MANUAL
Model: AeroMill X400 Desktop 3-Axis CNC Router   Revision 2.4   Date: 09/2025""",
            [
                (
                    "1. Safety and Electrical Requirements",
                    "Operate the spindle only with the polycarbonate enclosure doors closed and interlock switches verified. "
                    "Connect the controller cabinet to a grounded 110V/220V 15A circuit; never run dust extraction on the same breaker as the VFD spindle drive.",
                ),
                (
                    "2. Homing and Work Coordinate Setup",
                    "Power on the controller and run the G28 homing cycle so all three inductive proximity sensors establish machine zero. "
                    "Use the brass touch-off puck on corner G54 to zero the X, Y, and Z axes before loading a toolpath.",
                ),
                (
                    "3. Spindle Collet and Tool Changes",
                    "The X400 uses ER-16 precision collets supporting shanks from 1 mm to 10 mm. "
                    "Always snap the collet into the clamping nut before threading onto the spindle nose; tightening an unseated collet damages taper runout.",
                ),
                (
                    "4. Troubleshooting Alarm Codes",
                    "Alarm E-14 indicates X-axis stepper driver overcurrent caused by debris on the ballscrew nut or insufficient linear rail lubrication. "
                    "Alarm E-22 signals VFD overtemperature; clean the rear intake mesh and verify coolant flow rate exceeds 1.5 liters per minute.",
                ),
                (
                    "5. Preventive Maintenance Schedule",
                    "Every 40 spindle hours, wipe the HGR15 linear rails with lint-free cloth and inject ISO VG 68 way oil into each carriage zerk fitting. "
                    "Inspect drive belts quarterly for fraying and verify backlash remains below 0.02 mm with a dial indicator.",
                ),
            ],
        ),
        "2025-09-10T10:00:00Z",
    )

    add(
        "doc-long-004",
        "regimento_bloco_a.md",
        "Regimento Interno Condominio",
        "pt-BR",
        "long_doc",
        make_long_doc(
            """CONDOMINIO RESIDENCIAL PARQUE DAS FLORES
REGIMENTO INTERNO APROVADO EM ASSEMBLEIA GERAL EXTRAORDINARIA - 11/2024""",
            [
                (
                    "Capitulo I - Horario de Silencio e Obras",
                    "Reformas e servicos com ruido mecanico sao permitidos exclusivamente de segunda a sexta-feira das 08:00 as 17:00, e aos sabados das 09:00 as 13:00 apenas para servicos silenciosos. "
                    "Entre 22:00 e 07:00 aplica-se silencio absoluto nas unidades e areas comuns.",
                ),
                (
                    "Capitulo II - Uso da Garagem e Vagas",
                    "Cada unidade possui direito a duas vagas demarcadas no subsolo. "
                    "E vedado utilizar as vagas de garagem como deposito de moveis, pneus ou materiais inflamaveis, bem como lavar veiculos fora da baia tecnica.",
                ),
                (
                    "Capitulo III - Salao de Festas e Churrasqueira",
                    "A reserva do salao de festas deve ser solicitada pelo aplicativo do condominio com antecedencia minima de 7 dias. "
                    "A taxa de limpeza pos-evento e lancada no boleto mensal seguinte, e a lista de convidados deve ser entregue a portaria ate 24 horas antes.",
                ),
                (
                    "Capitulo IV - Animais Domesticos",
                    "Animais de estimacao sao bem-vindos desde que conduzidos com guia curta nas areas comuns e pelo elevador de servico. "
                    "Os tutores sao responsaveis pela higienizacao imediata em caso de dejetos nos jardins.",
                ),
            ],
        ),
        "2024-11-20T16:00:00Z",
    )

    add(
        "doc-long-005",
        "relatorio_esg_2025.md",
        "Relatorio Anual de Sustentabilidade 2025",
        "pt-BR",
        "long_doc",
        make_long_doc(
            """GRUPO INDUSTRIAL VERDE CAMPO S.A.
RELATORIO ANUAL DE SUSTENTABILIDADE E EMISSOES - ANO BASE 2025""",
            [
                (
                    "1. Inventario de Emissoes Escopo 1 e 2",
                    "Em 2025 as emissoes diretas de gases de efeito estufa cairam 18,4% em relacao a 2023 devido a substituicao de caldeiras a oleo combustivel por biomassa certificada. "
                    "No Escopo 2, 92% da eletricidade consumida nas tres plantas industriais proveio de contratos incentivados de energia eolica e solar.",
                ),
                (
                    "2. Gestao Hidrica e Efluentes",
                    "O indice de reuso de agua industrial atingiu 64% apos a entrada em operacao da estacao de ultrafiltracao na unidade de Sorocaba. "
                    "Todos os efluentes descartados atenderam integralmente aos limites da Resolucao CONAMA 430.",
                ),
                (
                    "3. Economia Circular e Residuos Solidos",
                    "Mais de 89% das aparas plasticas e embalagens de papelao foram redirecionadas para cooperativas locais de reciclagem, evitando 1.420 toneladas em aterro sanitario.",
                ),
                (
                    "4. Metas 2026-2030",
                    "A companhia compromete-se a alcancar neutralidade de carbono nos Escopos 1 e 2 ate 2030 e auditar 100% dos fornecedores criticos de transporte rodoviario.",
                ),
            ],
        ),
        "2026-03-15T10:00:00Z",
    )

    add(
        "doc-long-006",
        "db_migration_guide.md",
        "Zero-Downtime Storage Migration Guide",
        "en-US",
        "long_doc",
        make_long_doc(
            """ENGINEERING ARCHITECTURE HANDBOOK - STORAGE PLATFORM TEAM
ZERO-DOWNTIME SQLITE TO SEGMENTED INDEX MIGRATION GUIDE (v2.1, 04/2026)""",
            [
                (
                    "1. Dual-Write and Shadow Verification",
                    "Never cut over read traffic before running shadow reads against the target generation for at least 24 hours. "
                    "Log rank divergence and checksum mismatches without exposing errors to interactive callers.",
                ),
                (
                    "2. Atomic Pointer Swap and Crash Recovery",
                    "Write the new generation manifest to a temporary file, call fsync on both file and parent directory, and atomically rename over the active pointer. "
                    "On startup, any orphan generation directory older than the grace window is quarantined and reclaimed.",
                ),
                (
                    "3. Rollback Playbook",
                    "Keep the previous generation intact until two consecutive compaction cycles pass parity checks. "
                    "If p95 query latency regresses by more than 20%, flip the active generation pointer back to the prior revision without re-indexing.",
                ),
            ],
        ),
        "2026-04-12T10:00:00Z",
    )

    add(
        "doc-long-007",
        "plano_mobilidade_2025.md",
        "Plano Municipal de Mobilidade",
        "pt-BR",
        "long_doc",
        make_long_doc(
            """SECRETARIA DE TRANSPORTES URBANOS
PLANO DIRETOR DE MOBILIDADE E CICLOVIAS - REVISAO 2025""",
            [
                (
                    "1. Diagnostico Viario",
                    "O levantamento origem-destino identificou que 44% dos deslocamentos diarios no eixo leste-oeste tem extensao inferior a 6 quilometros. "
                    "A integracao entre corredores exclusivos de onibus e estacoes de bicicletas compartilhadas reduz o tempo medio de viagem em 22%.",
                ),
                (
                    "2. Expansao da Malha Cicloviaria",
                    "Estao previstos 38 quilometros de novas ciclovias segregadas com sinalizacao semaforica dedicada nos cruzamentos arteriais e bicicletarios cobertos nos terminais.",
                ),
                (
                    "3. Acessibilidade Universal",
                    "Todas as calcadas nos raios de 400 metros das escolas e unidades basicas de saude receberao piso tatil direcional e rampas com inclinacao maxima de 8,33%.",
                ),
            ],
        ),
        "2025-08-10T10:00:00Z",
    )

    add(
        "doc-long-008",
        "clinical_triage_manual.md",
        "Outpatient Triage Protocol Manual",
        "en-US",
        "long_doc",
        make_long_doc(
            """RIVERSIDE COMMUNITY HEALTH NETWORK
OUTPATIENT NURSING TRIAGE PROTOCOL MANUAL - EDITION 2026""",
            [
                (
                    "1. Vital Sign Red Flags",
                    "Immediate escalation to emergency care is mandatory for resting oxygen saturation below 92%, systolic blood pressure above 180 mmHg with neurological symptoms, or acute chest pain radiating to the jaw.",
                ),
                (
                    "2. Pediatric Fever Assessment",
                    "Infants under 90 days with rectal temperature at or above 38.0 C require same-day emergency evaluation regardless of general appearance. "
                    "For older children, document hydration status, capillary refill, and antipyretic dosing weight in kilograms.",
                ),
                (
                    "3. Documentation and Handoff",
                    "Record chief complaint, symptom onset timestamp, medication allergies, and callback verification in the structured intake note before closing the triage encounter.",
                ),
            ],
        ),
        "2026-01-20T10:00:00Z",
    )

    return docs


def build_queries(doc_map: dict[str, DocSpec], passage_map: dict[str, list[dict[str, Any]]]) -> tuple[list[dict[str, Any]], list[dict[str, Any]], list[dict[str, Any]], list[dict[str, Any]]]:
    """Return (positive_queries, doc_qrels, passage_qrels, negative_queries)."""
    # Each tuple: (qid, category, language, language_slice, target_langs, text, rel_docs_with_grade, hard_neg_docs)
    specs: list[tuple[str, str, str, str, list[str], str, list[tuple[str, int]], list[str]]] = [
        # --- PT queries (16) ---
        ("q-ctx-001", "known_item", "pt-BR", "pt", ["pt-BR"], "conta de luz julho 2019", [("doc-util-001", 3)], ["doc-util-002", "doc-util-003", "doc-util-010"]),
        ("q-ctx-002", "known_item", "pt-BR", "pt", ["pt-BR"], "conta de energia março 2026", [("doc-util-002", 3)], ["doc-util-001", "doc-util-003", "doc-util-004"]),
        ("q-ctx-003", "known_item", "pt-BR", "pt", ["pt-BR"], "conta de energia elétrica outubro 2026", [("doc-util-003", 3)], ["doc-util-001", "doc-util-002", "doc-util-010"]),
        ("q-ctx-004", "known_item", "pt-BR", "pt", ["pt-BR"], "conta de água março 2026", [("doc-util-004", 3)], ["doc-util-002", "doc-util-006", "doc-util-008"]),
        ("q-ctx-005", "known_item", "pt-BR", "pt", ["pt-BR"], "fatura internet fibra agosto 2025", [("doc-util-005", 3)], ["doc-util-009", "doc-util-011", "doc-util-002"]),
        ("q-ctx-006", "known_item", "pt-BR", "pt", ["pt-BR"], "comprovante pix oficina mecânica freio", [("doc-pay-001", 3)], ["doc-pay-002", "doc-tbl-006", "doc-inv-007"]),
        ("q-ctx-007", "known_item", "pt-BR", "pt", ["pt-BR"], "comprovante pagamento dentista agosto 2025", [("doc-pay-002", 3), ("doc-inv-005", 2)], ["doc-pay-001", "doc-pay-005", "doc-pay-008"]),
        ("q-ctx-008", "known_item", "pt-BR", "pt", ["pt-BR"], "transferência bancária aluguel maio 2026", [("doc-pay-003", 3)], ["doc-pay-004", "doc-pay-009", "doc-ctr-002"]),
        ("q-ctx-009", "known_item", "pt-BR", "pt", ["pt-BR"], "certidão de nascimento julho 2008", [("doc-cert-001", 3)], ["doc-cert-002", "doc-cert-003", "doc-cert-006"]),
        ("q-ctx-010", "known_item", "pt-BR", "pt", ["pt-BR"], "declaração imposto de renda 2025", [("doc-tax-001", 3)], ["doc-tax-008", "doc-tax-002", "doc-tax-003"]),
        ("q-ctx-011", "known_item", "pt-BR", "pt", ["pt-BR"], "guia darf carnê leão fevereiro 2026", [("doc-tax-002", 3)], ["doc-tax-001", "doc-tax-006", "doc-tax-010"]),
        ("q-ctx-012", "known_item", "pt-BR", "pt", ["pt-BR"], "exame de sangue colesterol março 2026", [("doc-tbl-002", 3)], ["doc-tbl-008", "doc-tbl-001", "doc-tbl-004"]),
        ("q-ctx-013", "known_item", "pt-BR", "pt", ["pt-BR"], "extrato cartão de crédito maio 2026", [("doc-tbl-001", 3)], ["doc-tbl-007", "doc-tbl-004", "doc-tax-003"]),
        ("q-ctx-014", "known_item", "pt-BR", "pt", ["pt-BR"], "contrato aluguel de carro junho 2026", [("doc-ctr-001", 3)], ["doc-ctr-002", "doc-ctr-003", "doc-ctr-004"]),
        ("q-ctx-015", "conceptual", "pt-BR", "pt", ["pt-BR"], "tese de doutorado latência injeção de falhas", [("doc-long-001", 3)], ["doc-long-002", "doc-long-005", "doc-long-007"]),
        ("q-ctx-016", "conceptual", "pt-BR", "pt", ["pt-BR"], "regras horário de silêncio obras condomínio", [("doc-long-004", 3)], ["doc-tbl-004", "doc-ctr-002", "doc-pay-004"]),

        # --- EN queries (16) ---
        ("q-ctx-017", "known_item", "en-US", "en", ["en-US"], "electricity bill march 2026", [("doc-util-007", 3)], ["doc-util-008", "doc-util-009", "doc-util-012"]),
        ("q-ctx-018", "known_item", "en-US", "en", ["en-US"], "water bill november 2025", [("doc-util-008", 3)], ["doc-util-007", "doc-util-012", "doc-util-004"]),
        ("q-ctx-019", "known_item", "en-US", "en", ["en-US"], "natural gas heating bill december 2025", [("doc-util-012", 3)], ["doc-util-007", "doc-util-008", "doc-util-006"]),
        ("q-ctx-020", "known_item", "en-US", "en", ["en-US"], "bank wire transfer proof of payment march 2026", [("doc-pay-006", 3)], ["doc-pay-007", "doc-pay-010", "doc-pay-012"]),
        ("q-ctx-021", "known_item", "en-US", "en", ["en-US"], "childcare tuition payment receipt october 2025", [("doc-pay-007", 3)], ["doc-pay-012", "doc-pay-006", "doc-pay-005"]),
        ("q-ctx-022", "known_item", "en-US", "en", ["en-US"], "camera purchase receipt december 2011", [("doc-inv-001", 3)], ["doc-inv-004", "doc-inv-006", "doc-inv-008"]),
        ("q-ctx-023", "known_item", "en-US", "en", ["en-US"], "bicycle purchase invoice may 2025", [("doc-inv-004", 3)], ["doc-inv-001", "doc-inv-006", "doc-inv-008"]),
        ("q-ctx-024", "known_item", "en-US", "en", ["en-US"], "yellow fever vaccination certificate april 2024", [("doc-cert-004", 3)], ["doc-cert-001", "doc-tbl-008", "doc-long-008"]),
        ("q-ctx-025", "known_item", "en-US", "en", ["en-US"], "income tax wage statement 2025", [("doc-tax-004", 3)], ["doc-tax-005", "doc-tax-009", "doc-tax-001"]),
        ("q-ctx-026", "known_item", "en-US", "en", ["en-US"], "freelance contractor tax form 2025", [("doc-tax-005", 3)], ["doc-tax-004", "doc-tbl-005", "doc-tax-009"]),
        ("q-ctx-027", "known_item", "en-US", "en", ["en-US"], "quarterly department budget table 2026", [("doc-tbl-003", 3)], ["doc-tbl-005", "doc-tbl-007", "doc-tbl-010"]),
        ("q-ctx-028", "known_item", "en-US", "en", ["en-US"], "credit card statement may 2026", [("doc-tbl-007", 3)], ["doc-tbl-001", "doc-tbl-003", "doc-tbl-010"]),
        ("q-ctx-029", "known_item", "en-US", "en", ["en-US"], "blood test cholesterol results november 2025", [("doc-tbl-008", 3)], ["doc-tbl-002", "doc-cert-004", "doc-long-008"]),
        ("q-ctx-030", "known_item", "en-US", "en", ["en-US"], "car rental contract july 2025", [("doc-ctr-003", 3)], ["doc-ctr-001", "doc-ctr-005", "doc-ctr-002"]),
        ("q-ctx-031", "conceptual", "en-US", "en", ["en-US"], "master dissertation battery degradation solar microgrid", [("doc-long-002", 3)], ["doc-long-001", "doc-long-003", "doc-long-006"]),
        ("q-ctx-032", "needle_in_haystack", "en-US", "en", ["en-US"], "CNC router alarm E-14 troubleshooting manual", [("doc-long-003", 3)], ["doc-long-006", "doc-long-002", "doc-long-008"]),

        # --- Cross-lingual queries (16: EN->PT and PT->EN) ---
        ("q-ctx-033", "cross_language", "en-US", "cross_lingual", ["pt-BR"], "energy bill october 2026", [("doc-util-003", 3)], ["doc-util-001", "doc-util-002", "doc-util-007"]),
        ("q-ctx-034", "cross_language", "en-US", "cross_lingual", ["pt-BR"], "electricity bill july 2019", [("doc-util-001", 3)], ["doc-util-002", "doc-util-003", "doc-util-010"]),
        ("q-ctx-035", "cross_language", "en-US", "cross_lingual", ["pt-BR"], "gas utility bill may 2026", [("doc-util-006", 3)], ["doc-util-012", "doc-util-004", "doc-util-002"]),
        ("q-ctx-036", "cross_language", "en-US", "cross_lingual", ["pt-BR"], "proof of payment dentist clinic", [("doc-pay-002", 3), ("doc-inv-005", 2)], ["doc-pay-001", "doc-pay-008", "doc-pay-007"]),
        ("q-ctx-037", "cross_language", "en-US", "cross_lingual", ["pt-BR"], "bank transfer auto repair shop march 2026", [("doc-pay-001", 3)], ["doc-pay-006", "doc-pay-003", "doc-inv-007"]),
        ("q-ctx-038", "cross_language", "en-US", "cross_lingual", ["pt-BR"], "birth certificate july 2008", [("doc-cert-001", 3)], ["doc-cert-002", "doc-cert-004", "doc-cert-003"]),
        ("q-ctx-039", "cross_language", "en-US", "cross_lingual", ["pt-BR"], "marriage certificate october 2005", [("doc-cert-002", 3)], ["doc-cert-001", "doc-cert-006", "doc-ctr-002"]),
        ("q-ctx-040", "cross_language", "en-US", "cross_lingual", ["pt-BR"], "car rental contract june 2026", [("doc-ctr-001", 3)], ["doc-ctr-003", "doc-ctr-002", "doc-ctr-004"]),
        ("q-ctx-041", "cross_language", "en-US", "cross_lingual", ["pt-BR"], "PhD thesis Byzantine fault injection latency", [("doc-long-001", 3)], ["doc-long-002", "doc-long-006", "doc-long-005"]),
        ("q-ctx-042", "cross_language", "en-US", "cross_lingual", ["pt-BR"], "vehicle property tax slip 2026", [("doc-tax-007", 3)], ["doc-tax-006", "doc-tax-002", "doc-tax-009"]),
        ("q-ctx-043", "cross_language", "pt-BR", "cross_lingual", ["en-US"], "nota fiscal recibo compra câmera fotográfica dezembro 2011", [("doc-inv-001", 3)], ["doc-inv-002", "doc-inv-004", "doc-inv-006"]),
        ("q-ctx-044", "cross_language", "pt-BR", "cross_lingual", ["en-US"], "comprovante transferência bancária reforma cozinha março 2026", [("doc-pay-006", 3)], ["doc-pay-001", "doc-pay-003", "doc-pay-007"]),
        ("q-ctx-045", "cross_language", "pt-BR", "cross_lingual", ["en-US"], "informe imposto de renda salário 2025", [("doc-tax-004", 3)], ["doc-tax-001", "doc-tax-003", "doc-tax-005"]),
        ("q-ctx-046", "cross_language", "pt-BR", "cross_lingual", ["en-US"], "contrato de confidencialidade NDA 2025", [("doc-ctr-005", 3)], ["doc-ctr-004", "doc-ctr-001", "doc-ctr-002"]),
        ("q-ctx-047", "cross_language", "pt-BR", "cross_lingual", ["en-US"], "tabela de horas trabalhadas consultoria abril 2026", [("doc-tbl-005", 3)], ["doc-tbl-003", "doc-tbl-001", "doc-tbl-004"]),
        ("q-ctx-048", "cross_language", "pt-BR", "cross_lingual", ["en-US"], "guia migração banco de dados sem tempo de inatividade", [("doc-long-006", 3)], ["doc-long-001", "doc-long-003", "doc-long-005"]),
    ]

    queries: list[dict[str, Any]] = []
    doc_qrels: list[dict[str, Any]] = []
    passage_qrels: list[dict[str, Any]] = []
    tool_cfg_sha = sha256_text(f"{GENERATOR_VERSION}:{SEED}")

    # Explicit answer-bearing passage indices (1-based block_id) for long_doc queries,
    # verified during the S1.3 ADR-0026 independent qrel audit.
    long_doc_evidence: dict[tuple[str, str], list[int]] = {
        ("q-ctx-015", "doc-long-001"): [5, 6],
        ("q-ctx-016", "doc-long-004"): [2],
        ("q-ctx-031", "doc-long-002"): [2, 5],
        ("q-ctx-032", "doc-long-003"): [5],
        ("q-ctx-041", "doc-long-001"): [5, 6],
        ("q-ctx-048", "doc-long-006"): [2, 3],
    }

    all_doc_ids = sorted(doc_map.keys())
    for qid, cat, lang, lslice, tlangs, text, rels, _negs in specs:
        prov = {
            "adjudicated_by": None,
            "drafted_by": DRAFTED_BY,
            "state": "verified",
            "tool_config_sha256": tool_cfg_sha,
            "verified_by": VERIFIED_BY,
        }
        queries.append(
            {
                "_id": qid,
                "category": cat,
                "configuration": "default",
                "filters": None,
                "language": lang,
                "language_slice": lslice,
                "provenance": prov,
                "split": "dev",
                "target_languages": tlangs,
                "text": text,
            }
        )
        rel_ids = {did for did, _ in rels}
        for did, grade in rels:
            doc = doc_map[did]
            p_list = passage_map[did]
            if (qid, did) in long_doc_evidence:
                ev_pids = [f"{did}:p:b-{idx:04d}" for idx in long_doc_evidence[(qid, did)]]
            else:
                ev_pids = [p_list[0]["_id"]]
            doc_qrels.append(
                {
                    "document_id": did,
                    "document_text_sha256": sha256_text(doc.text),
                    "evidence_passage_ids": ev_pids,
                    "grade": grade,
                    "judgment_set_id": JUDGMENT_SET_ID,
                    "provenance": prov,
                    "query_id": qid,
                    "subtopic_labels": [],
                }
            )
            for pid in ev_pids:
                p_obj = next(p for p in p_list if p["_id"] == pid)
                passage_qrels.append(
                    {
                        "document_id": did,
                        "evidence_spans": [],
                        "grade": grade,
                        "judgment_set_id": JUDGMENT_SET_ID,
                        "passage_id": pid,
                        "passage_text_sha256": p_obj["text_sha256"],
                        "provenance": prov,
                        "query_id": qid,
                    }
                )
        # Exhaustively judge all non-relevant documents in the 72-doc synthetic corpus
        # as grade 0 so unjudged_rate_10 == 0.0 (zero pooling bias for every future arm).
        for did in all_doc_ids:
            if did in rel_ids:
                continue
            doc = doc_map[did]
            p0 = passage_map[did][0]
            doc_qrels.append(
                {
                    "document_id": did,
                    "document_text_sha256": sha256_text(doc.text),
                    "evidence_passage_ids": [],
                    "grade": 0,
                    "judgment_set_id": JUDGMENT_SET_ID,
                    "provenance": prov,
                    "query_id": qid,
                    "subtopic_labels": [],
                }
            )
            passage_qrels.append(
                {
                    "document_id": did,
                    "evidence_spans": [],
                    "grade": 0,
                    "judgment_set_id": JUDGMENT_SET_ID,
                    "passage_id": p0["_id"],
                    "passage_text_sha256": p0["text_sha256"],
                    "provenance": prov,
                    "query_id": qid,
                }
            )

    # 18 hard-negative / distractor queries (0 relevant documents in corpus!)
    # Used by tools/context-bakeoff/ to measure hallucination & false-positive date/category pollution.
    neg_specs = [
        ("q-neg-001", "pt-BR", "wrong_month_bill", "conta de energia abril 2026", ["doc-util-002", "doc-util-003"]),
        ("q-neg-002", "en-US", "wrong_month_bill", "electricity bill april 2026", ["doc-util-007", "doc-util-002"]),
        ("q-neg-003", "pt-BR", "wrong_year_bill", "conta de luz janeiro 2023", ["doc-util-001", "doc-util-010"]),
        ("q-neg-004", "en-US", "wrong_month_statement", "credit card statement january 2026", ["doc-tbl-007", "doc-tbl-001"]),
        ("q-neg-005", "pt-BR", "wrong_contract_type", "contrato de compra e venda de imóvel", ["doc-ctr-002", "doc-ctr-006"]),
        ("q-neg-006", "en-US", "wrong_contract_type", "boat rental agreement", ["doc-ctr-001", "doc-ctr-003"]),
        ("q-neg-007", "pt-BR", "missing_receipt", "passagem aérea Paris 2025", ["doc-tbl-001", "doc-pay-010"]),
        ("q-neg-008", "en-US", "missing_receipt", "flight ticket to Tokyo 2026", ["doc-tbl-007", "doc-pay-006"]),
        ("q-neg-009", "pt-BR", "missing_payment", "comprovante pix farmácia março 2026", ["doc-pay-001", "doc-tbl-001"]),
        ("q-neg-010", "en-US", "missing_certificate", "passport renewal receipt 2025", ["doc-cert-004", "doc-cert-005"]),
        ("q-neg-011", "pt-BR", "wrong_tax_year", "declaração imposto de renda 2021", ["doc-tax-001", "doc-tax-008"]),
        ("q-neg-012", "en-US", "wrong_tax_form", "Form 1099-DIV dividend statement 2025", ["doc-tax-005", "doc-tbl-010"]),
        ("q-neg-013", "pt-BR", "date_swap_trap", "conta de luz dezembro 2025", ["doc-util-012", "doc-util-003"]),
        ("q-neg-014", "en-US", "wrong_month_water_bill", "water bill august 2026", ["doc-util-004", "doc-util-008"]),
        ("q-neg-015", "pt-BR", "missing_medical", "ressonância magnética joelho 2026", ["doc-tbl-002", "doc-long-008"]),
        ("q-neg-016", "en-US", "missing_academic", "chemistry PhD thesis polymer synthesis", ["doc-long-001", "doc-long-002"]),
        ("q-neg-017", "pt-BR", "missing_invoice", "nota fiscal televisão OLED 2025", ["doc-inv-003", "doc-inv-006"]),
        ("q-neg-018", "en-US", "missing_insurance", "health insurance dental claim 2026", ["doc-ctr-006", "doc-pay-002"]),
    ]
    negative_queries = [
        {
            "_id": qid,
            "language": lang,
            "trap_kind": kind,
            "text": text,
            "expected_relevant_count": 0,
            "watch_distractors": watch,
        }
        for qid, lang, kind, text, watch in neg_specs
    ]
    return queries, doc_qrels, passage_qrels, negative_queries


def generate() -> dict[str, Any]:
    docs = build_documents()
    docs_root = CORPUS_DIR / "files" / "documents"
    code_root = CORPUS_DIR / "files" / "code"
    docs_root.mkdir(parents=True, exist_ok=True)
    code_root.mkdir(parents=True, exist_ok=True)
    QRELS_DIR.mkdir(parents=True, exist_ok=True)

    # Remove stale files in files/documents
    expected_paths = {d.rel_path for d in docs}
    for existing in docs_root.rglob("*"):
        if existing.is_file():
            rel = existing.relative_to(CORPUS_DIR).as_posix()
            if rel not in expected_paths:
                existing.unlink()

    corpus_rows: list[dict[str, Any]] = []
    all_passages: list[dict[str, Any]] = []
    extraction_rows: list[dict[str, Any]] = []
    manifest_files: list[dict[str, Any]] = []
    doc_map: dict[str, DocSpec] = {}
    passage_map: dict[str, list[dict[str, Any]]] = {}

    source_sha = sha256_text(f"{GENERATOR_VERSION}:{SEED}:source-v1")

    for doc in sorted(docs, key=lambda d: d.doc_id):
        doc_map[doc.doc_id] = doc
        out_path = CORPUS_DIR / doc.rel_path
        out_path.parent.mkdir(parents=True, exist_ok=True)
        raw = doc.text.encode("utf-8")
        out_path.write_bytes(raw)
        file_sha = sha256_bytes(raw)
        manifest_files.append(
            {
                "byte_count": len(raw),
                "path": doc.rel_path,
                "sha256": file_sha,
            }
        )
        p_list = split_passages(doc.doc_id, doc.text)
        passage_map[doc.doc_id] = p_list
        all_passages.extend(p_list)

        corpus_rows.append(
            {
                "_id": doc.doc_id,
                "metadata": {
                    "boilerplate_family_ids": [],
                    "byte_count": len(raw),
                    "content_sha256": file_sha,
                    "duplicate_cluster_ids": [],
                    "family": doc.family,
                    "file_class": "document",
                    "format": doc.fmt,
                    "is_latest": None,
                    "languages": [doc.language],
                    "media_type": doc.media_type,
                    "modified_at": doc.modified_at,
                    "relative_path": doc.rel_path,
                    "render_recipe_id": "synthetic-utf8-v1",
                    "source_item_id": f"ctx-{doc.family}-v1",
                    "source_set_id": "synthetic-context-v1",
                    "source_sha256": source_sha,
                    "text_sha256": file_sha,
                    "version_group_id": None,
                    "version_number": None,
                },
                "text": doc.text,
                "title": doc.title,
            }
        )
        for p in p_list:
            extraction_rows.append(
                {
                    "document_id": doc.doc_id,
                    "locator": p["locator"],
                    "text": p["text"],
                    "text_sha256": p["text_sha256"],
                    "truth_origin": "generator-known",
                }
            )

    manifest_files.sort(key=lambda item: item["path"])

    sidecars = {
        "corpus.jsonl": write_jsonl(CORPUS_DIR / "corpus.jsonl", corpus_rows),
        "duplicate-clusters.jsonl": write_jsonl(CORPUS_DIR / "duplicate-clusters.jsonl", []),
        "extraction-truth.jsonl": write_jsonl(CORPUS_DIR / "extraction-truth.jsonl", extraction_rows),
        "passages.jsonl": write_jsonl(CORPUS_DIR / "passages.jsonl", all_passages),
        "versions.jsonl": write_jsonl(CORPUS_DIR / "versions.jsonl", []),
    }
    default_roots = ["files/documents"]
    code_enabled_roots = ["files/documents", "files/code"]

    corpus_hash = sha256_text(
        canonical_json(
            {
                "code_enabled_roots": code_enabled_roots,
                "default_roots": default_roots,
                "files": manifest_files,
                "sidecars": sidecars,
            }
        )
    )

    manifest = {
        "code_enabled_roots": code_enabled_roots,
        "corpus_hash": corpus_hash,
        "corpus_id": CORPUS_ID,
        "default_roots": default_roots,
        "document_count": len(corpus_rows),
        "files": manifest_files,
        "generator_version": GENERATOR_VERSION,
        "injection_counts": {
            "boilerplate_documents": 0,
            "exact_byte_copies": 0,
            "exact_text_copies": 0,
            "near_duplicate_documents": 0,
            "scanned_variants": 0,
            "version_groups": 0,
        },
        "passage_count": len(all_passages),
        "profile_sha256": sha256_text(f"{CORPUS_ID}:profile-v1"),
        "renderer_lock_sha256": sha256_text(f"{CORPUS_ID}:renderer-v1"),
        "schema_version": 1,
        "seed": SEED,
        "sidecars": sidecars,
        "source_set_sha256": source_sha,
    }
    (CORPUS_DIR / "manifest.json").write_text(
        json.dumps(manifest, indent=2, sort_keys=True, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )

    queries, doc_qrels, passage_qrels, negative_queries = build_queries(doc_map, passage_map)
    q_sha = write_jsonl(QRELS_DIR / "queries.dev.jsonl", queries)
    dq_sha = write_jsonl(QRELS_DIR / "qrels.dev.documents.jsonl", doc_qrels)
    pq_sha = write_jsonl(QRELS_DIR / "qrels.dev.passages.jsonl", passage_qrels)
    pool_sha = write_jsonl(QRELS_DIR / "pools.dev.jsonl", [])
    write_jsonl(QRELS_DIR / "negative_queries.dev.jsonl", negative_queries)

    judgment_set = {
        "compatible_corpus_hashes": [corpus_hash],
        "file_sha256": {
            "pools.dev.jsonl": pool_sha,
            "qrels.dev.documents.jsonl": dq_sha,
            "qrels.dev.passages.jsonl": pq_sha,
            "queries.dev.jsonl": q_sha,
        },
        "judgment_set_id": JUDGMENT_SET_ID,
        "query_counts": {
            "dev": len(queries),
            "test": 0,
        },
        "query_file_sha256": {
            "dev": q_sha,
        },
        "schema_version": 1,
        "split_seed": f"{JUDGMENT_SET_ID}-split-v1",
        "state": "frozen",
        "supersedes": None,
        "test_exposure": "not-applicable",
        "test_pool_system_ids": [],
    }
    (QRELS_DIR / "judgment-set.json").write_text(
        json.dumps(judgment_set, indent=2, sort_keys=True, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )

    return {
        "corpus_id": CORPUS_ID,
        "corpus_hash": corpus_hash,
        "document_count": len(corpus_rows),
        "passage_count": len(all_passages),
        "positive_queries": len(queries),
        "negative_queries": len(negative_queries),
        "doc_qrels": len(doc_qrels),
    }


if __name__ == "__main__":
    summary = generate()
    print(json.dumps(summary, indent=2))

# Auditoria Técnica Completa: Performance, Modo Auto (CPU+GPU), Tamanho da Base, Pipeline de Pesquisa e `seeky-bench`

> [!IMPORTANT]
> **Veredito executivo:** Sua percepção está **100% correta** — e tem causas concretas, verificadas linha por linha no código. Apesar dos últimos PRs (#180–#185 e commits diretos até `95befdd`), existem **falhas reais de performance, trabalho duplicado, regressões de roteamento CPU/GPU, espaço em disco não reclamado e pontos cegos graves no `seeky-bench`** que mascararam esses problemas. Além disso, **nenhum dos 5 últimos planos de performance passou por benchmark end-to-end em hardware real** (todos ficaram na [`maintainer-queue.md`](file:///c:/Users/bernh/Documents/GitHub/seeky/docs/plans/maintainer-queue.md#L24-L31)).

---

## 1. O modo `Auto` realmente mistura CPU + GPU (melhor dos mundos)?

**Resposta curta: Arquiteturalmente sim, mas na prática hoje existem 6 bloqueios/bugs que impedem o `Auto` de entregar o "melhor dos mundos" — especialmente em OCR, indexação e após updates.**

### Como o `Auto` funciona hoje
1. **Roteamento híbrido existe por componente E por workload** ([`crates/seeky-engine/src/provider.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-engine/src/provider.rs#L248-L258), [`crates/seeky-engine/src/engine.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-engine/src/engine.rs#L1279-L1307)):
   - **Embedder de consulta (`Workload::Query`)** e **Embedder de indexação (`Workload::Indexing`)** são decididos separadamente — se divergirem (ex.: `Query = CPU` + `Indexing = WebGPU`), o motor cria um embedder híbrido em [`load_split_text_embedder`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-infer/src/runtime.rs#L366-L516).
   - **Cross-encoder Reranker (`Workload::Query`)** é avaliado separadamente (sem restrição de bateria).
   - **OCR (`det` + `rec`, `Workload::Indexing`)** é avaliado separadamente, mas **`det` e `rec` compartilham o mesmo provider** (não separa `det` na GPU e `rec` na CPU).
   - A única aceleração GPU em 1.0 é **WebGPU** (Dawn/D3D12 no Windows, pack opcional); não há CUDA/DirectML/NPU em 1.0 ([`session.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-infer/src/session.rs#L295-L311)).
   - Regra de promoção ([`crates/seeky-core/src/provider.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-core/src/provider.rs#L640-L656)): WebGPU só vence CPU se for **≥ 10% mais rápido** E **sem sobreposição de IQR**.

### Por que o `Auto` falha na prática hoje

| # | Severidade | Problema verificado no código | Onde está |
|---|---|---|---|
| **A1** | **Crítico** | **`Auto` NUNCA mede sozinho no primeiro uso.** `measure_on_first_use = true` existe nas configs, mas `ProviderLayer::ensure_measured` é **código morto** (`#![allow(dead_code)]`). Até o usuário clicar manualmente em *"Test speed (CPU vs GPU)"*, **100% dos componentes ficam presos na CPU** (`ProviderRefusal::NotMeasured`). | [`provider/mod.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-infer/src/provider/mod.rs#L379-L414), [`engine.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-engine/src/engine.rs#L2932-L2999) |
| **A2** | **Crítico** | **OCR `rec` roda estritamente 1 linha por dispatch (zero batching)!** `recognize_page_detailed` faz loop `for quad in &quads { self.recognize_line(...) }` chamando `session.run` com shape `[1, 3, 48, padded_width]` (24–80 round-trips GPU sequenciais + shader/buffer churn de largura dinâmica por página). Isso destrói o ganho da GPU no OCR e faz a WebGPU empatar ou perder da CPU no speed test! | [`ocr_detrec/mod.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-infer/src/ocr_detrec/mod.rs#L175-L214), [L260-L274](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-infer/src/ocr_detrec/mod.rs#L260-L274) |
| **A3** | **Crítico** | **Retomar `Paused → Default` NUNCA reconstrói a sessão de indexação (fica preso na CPU).** Se o embedder carregou enquanto pausado, `session_policies(true)` construiu a sessão de indexação em CPU. O commit S4.3 restringiu o rebuild em `IndexControl::set_mode` apenas a transições envolvendo `FullSpeed` — logo `Paused → Default` nunca reconstrói o embedder para WebGPU! | [`control.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-engine/src/indexing/control.rs#L76-L88), [`provider.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-engine/src/provider.rs#L294-L303) |
| **A4** | **Crítico** | **`MeasurementTable::record` ignora versão do ORT/driver/GPU e retorna medições obsoletas para sempre.** `upsert` dá push no final do vetor quando muda `ort_version`/`driver_version`, mas `record()` faz `.iter().find(...)` ignorando esses campos — retornando sempre o **primeiro registro antigo**! | [`seeky-core/src/provider.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-core/src/provider.rs#L452-L466), [`measurement.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-infer/src/provider/measurement.rs#L110-L125) |
| **A5** | **Alto** | **Commit `3ed9259` (arena shrinkage) pode derrubar WebGPU → CPU permanentemente.** Sob pressão de memória, `session.rs` envia `memory.enable_memory_arena_shrinkage = "cpu:0;gpu:0"` para WebGPU; o fail-open só envolve `opts.set()`, **não** `session.run_with_options()`. Se o WebGPU EP rejeitar `"gpu:0"`, `ResilientRunner` trata como erro fatal de acelerador e cai para CPU até reiniciar o app. | [`session.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-infer/src/session.rs#L376-L401), [`router.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-infer/src/provider/router.rs#L70-L79) |
| **A6** | **Alto** | **Clonagem integral de tensores em toda inferência GPU + batch limitado a 32 até em `FullSpeed`/WebGPU.** `ResilientRunner::run` faz `inputs.clone()` a cada chamada (copiando até ~33,5 MB de tensor `f32` em cada página do OCR `det`!). E `recommended_indexing_batch()` crava o teto em **32 passagens / 8.192 tokens** mesmo para `FullSpeed` (que pede 512/65k) e WebGPU. | [`router.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-infer/src/provider/router.rs#L70), [`embedder.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-infer/src/embedder.rs#L34-L36), [L549-L563](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-infer/src/embedder.rs#L549-L563) |

**Outros gargalos relevantes encontrados em inferência/OCR:**
- **`PdfiumRasterizer::render` reabre e re-parseia o PDF inteiro do disco a cada página** (PDF de 100 páginas = 101 aberturas completas): [`pdfium.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-extract/src/ocr/pdfium.rs#L32-L47).
- **`with_optimized_model_path` é write-only no ORT**: toda carga re-otimiza o grafo e sobrescreve `optimized.onnx` no disco (com `query` e `indexing` sobrescrevendo o mesmo caminho): [`session.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-infer/src/session.rs#L287-L294), [`runtime.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-infer/src/runtime.rs#L1151-L1165).
- **`PowerState::Unknown` bloqueia GPU discreta no Linux** (e sempre que `GetSystemPowerStatus` retorna unknown): [`seeky-core/src/provider.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-core/src/provider.rs#L530-L537).
- **`component_routing()` esconde fallbacks WebGPU→CPU de Reranker e OCR** (lê apenas o `descriptor().provider` de carga inicial): [`engine.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-engine/src/engine.rs#L2740-L2741), [L2813-L2814](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-engine/src/engine.rs#L2813-L2814).

---

## 2. Por que a base de dados ainda é grande comparada ao DigUp?

O plano [`2026-12-05-sota-vector-and-storage-engine`](file:///c:/Users/bernh/Documents/GitHub/seeky/docs/plans/2026-12-05-sota-vector-and-storage-engine/plan.md) (**20/25 passos**, ainda em andamento) reduziu bastante o pior caso antigo (1.447 MB), removendo `file_contents`, comprimindo `passages.text_zstd` (zstd nível 3), deixando FTS5 `content=''` (sem duplicar texto) e mudando `embedding_cache` para `f16le` + páginas de 8 KiB. **Porém, 5 motivos objetivos explicam por que o espaço em disco ainda está igual ou pior que o esperado (~470–550 MB no corpus de 6.490 arquivos, e até ~1,95 GB se veio de upgrade):**

1. **O chunker compacto (`structure-384-48`) foi REVERTIDO no commit `255d3a6` (ADR-0069).**
   - A projeção de `~300–350 MB` do plano **assumia `structure-384-48`** (~115k–125k passagens).
   - Como o gate léxico sofreu queda de −2,33 pts em nDCG@10 (`filename_partial` caiu de 0,274 para 0,041), o default continuou sendo **`poc-v1` (1.200 chars / 200 overlap)** → **~60% mais passagens/vetores** (190.771 passagens) e **16,7% de texto duplicado por overlap** tanto no `passages.text_zstd` quanto no FTS5 ([`indexer.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-engine/src/indexer.rs#L178-L205), [`report.md`](file:///c:/Users/bernh/Documents/GitHub/seeky/docs/benchmarks/results/2026-12-05-sota-storage-vector/report.md#L105-L127)).
2. **Os vetores continuam armazenados EM DUPLICIDADE (~1.380 B/passagem no total):**
   - Cópia 1: `embedding_cache` (`f16le`, 768 B/vetor + ~200 B B-tree/índice + ~120 B em `vector_entries`) dentro do `seeky.db`.
   - Cópia 2: sidecar `flat-int8-mmap` (`v<seq>.codes` 384 B + `v<seq>.rows` 28 B = 412 B/vetor).
   - O `f16le` não foi removido porque a busca `int8`-only nunca foi validada em corpus real (`Q5` pendente na maintainer queue).
3. **`<data_dir>/quarantine/` NUNCA é limpo.**
   - Na migração para schema v11, o banco antigo inteiro (`seeky.db*`, ex.: 1,45 GB) é movido para `quarantine/` e **jamais deletado** ([`schema.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-store/src/schema.rs#L397-L439)). O disco total ocupado na máquina **aumenta** após o upgrade até exclusão manual.
   - Adicionalmente, `Store::quarantine_and_recreate` ([`lib.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-store/src/lib.rs#L1204-L1224)) esquece de deletar `index/` e `.clean-shutdown`, deixando componentes vetoriais órfãos.
4. **Espaço liberado quase nunca encolhe o arquivo `seeky.db` — e o `incremental_vacuum` tem bug:**
   - `RemoveRoot` e `CollectGarbage` **não** disparam `IncrementalVacuum`.
   - Apenas o sweep ocioso chama `IncrementalVacuum`, limitado a **256 páginas = 2 MiB por hora** (`cache_sweep_interval_ms = 3_600_000`, sem re-armar quando sobra freelist: [`scheduler.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-engine/src/indexing/scheduler.rs#L80-L83), [L1981-L2024](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-engine/src/indexing/scheduler.rs#L1981-L2024)). Recuperar 200 MB leva ~100 horas ociosas!
   - Em [`writer.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-store/src/writer.rs#L1250-L1271), `incremental_vacuum(budget)` executa `PRAGMA incremental_vacuum(budget)` e **depois roda um loop de `1..budget` executando `PRAGMA incremental_vacuum(1)`** (até 99.999 statements extras desnecessários).
5. **Bugs graves no `flat-int8-mmap` e diagnóstico de disco:**
   - **Vazamento de arquivos e falha de GC no Windows:** `snapshot_cache()` mantém `memmap2::Mmap` abertos em cache global e **nunca é invalidado** em `FlatInt8MmapWriter::commit_inner()` nem em `generations::collect_garbage()` ([`flat_vector.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-store/src/flat_vector.rs#L423-L444), [L1254-L1261](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-store/src/flat_vector.rs#L1254-L1261), [`generations.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-store/src/generations.rs#L1032-L1074)). No Windows, segmentos antigos ficam presos em disco e `collect_garbage()` falha com `PermissionDenied`!
   - **Amplificação de escrita $O(N^2)$ na compactação:** `MAX_SEGMENTS = 16` ([`flat_vector.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-store/src/flat_vector.rs#L50), [L1276-L1361](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-store/src/flat_vector.rs#L1276-L1361)) reescreve **o componente inteiro** a cada 17 batches semânticos — reescrevendo ~1,4 GB+ para gerar um índice de 79 MB (ou 15–30 GB em 1M passagens). Além disso, `FlatInt8MmapApplier::apply` abre e fecha uma **nova conexão SQLite do zero a cada batch** ([`flat_vector.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-store/src/flat_vector.rs#L1473-L1481), [L1719](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-store/src/flat_vector.rs#L1719)).
   - **Contagem dupla em `StorageReport::total_bytes()`:** soma `database_bytes + cache_bytes`, mas `embedding_cache` já está dentro de `seeky.db` — inflando o diagnóstico em +146 MB a 190k passagens ([`report.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-store/src/report.rs#L82-L93)).

---

## 3. Pipeline de Pesquisa, Live Search e Pressão de Memória: repetições, trabalho desperdiçado e bugs

Encontramos **falhas graves de trabalho duplicado e regressões nos últimos commits (`00574bb`, `95befdd`, `eeb5030`, `4a34a32`, `426c7e6`, `3ed9259`)**:

### S1. Adaptive Live Search (`00574bb`) executa a pesquisa INTEIRA DUAS VEZES (e causa flicker na UI!) quando reranking está ligado
- **Onde:** [`controller.ts`](file:///c:/Users/bernh/Documents/GitHub/seeky/apps/desktop/src/search/controller.ts#L406-L436), [`liveSubmit.ts`](file:///c:/Users/bernh/Documents/GitHub/seeky/apps/desktop/src/search/liveSubmit.ts#L43), [`store.ts`](file:///c:/Users/bernh/Documents/GitHub/seeky/apps/desktop/src/search/store.ts#L208-L254).
- **O que acontece a cada consulta digitada com rerank ativo:**
  1. `dispatchLive` dispara Tier 1: `startSearch(query, filters, "auto", "refined")` → executa `Instant` + `Hybrid` + `Refined`.
  2. Apenas **220 ms** depois do *disparo* (não do término!) de Tier 1, `cancelUpgradeTimer` dispara `startSearch(latestQuery, ..., "auto", null)`.
  3. **Se Tier 1 levou > 220 ms:** Tier 2 **cancela Tier 1 no meio** (`CancelActiveInteractive`) antes mesmo de terminar!
  4. **Se Tier 1 terminou em < 220 ms:** Tier 2 **joga fora todo o estado de Tier 1** e inicia uma sessão **do zero**: refaz FTS5, refaz full-table-scan de filename, re-hidrata `Instant`, **sobrescreve a lista `Refined` da UI de volta para `Instant` léxico-apenas** (`store.ts:224-225` adota qualquer atualização com `hits.length > 0` → flicker visível!), refaz scan vetorial `flat-int8-mmap` + rescore `f16le`, re-hidrata 200 passagens com zstd, refaz dedupe + agregação + snippets, e só então roda o reranker!
  - Apenas o embedding da query acerta `query_cache`; **todo o restante do pipeline roda 2× por consulta**.

### S2. Repetições e desperdícios dentro de UMA única passagem de busca (`seeky-search` + `seeky-engine` + `seeky-store`)
1. **Hidratação e descompressão zstd duplicada em toda busca progressiva:**
   - `instant_emission()` ([`pipeline.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-search/src/pipeline.rs#L1995-L1998)) hidrata e descomprime zstd de todas as passagens de `filename + lexical` (até 120 passagens).
   - Segundos/milissegundos depois, no estágio `Hybrid`, [`pipeline.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-search/src/pipeline.rs#L611-L625) **descarta tudo e chama `hydration.hydrate()` de novo** para o pool fundido inteiro (re-lendo do SQLite e re-descomprimindo zstd das mesmas passagens + até 80 densas = até 200 passagens).
2. **Até 12–15 transações/snapshots SQLite separadas por busca + SQL dinâmico sem `prepare_cached`:**
   - `LeasedReader` ([`engine.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-engine/src/engine.rs#L4760-L4985)) abre e fecha um `read_leased` novo em **cada** chamada individual (`lexical`, `filename`, `ordinal_zero_passages`, `hydrate` Instant, `dense_available`, `vector.search`, `hydrate` Hybrid, `passage_digests`, `passage_document_frequencies`, `document_digests`).
   - `chunk_contexts` ([`db.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-store/src/db.rs#L1400-L1423)) monta SQL dinâmico com `WHERE p.id IN (?,?,...)`, chama `conn.prepare(&sql)` (sem cache de statement) e executa **2 subqueries correlacionadas `EXISTS(SELECT 1 FROM ocr_files ...)` por linha**.
3. **Recuperadores do estágio `Instant` rodam SEQUENCIALMENTE, não em paralelo:**
   - Apesar do comentário `filename ∥ lexical` em `pipeline.rs:331`, [`retrieve/mod.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-search/src/retrieve/mod.rs#L119-L151) executa `lexical::retrieve`, espera terminar, e só então executa `filename::retrieve` (que ainda faz full scan `instr(lower(f.title), ?)` em [`db.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-store/src/db.rs#L1196-L1229) sem índice B-tree).
4. **Reranker faz sorting por comprimento *depois* do chunking + nunca recebe `per_pair_ms`:**
   - [`rerank.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-search/src/rerank.rs#L501-L526) fatia `uncached` em blocos de `micro_batch` (4 na CPU, 10 na WebGPU) em ordem de rank, e só dentro de cada bloco o `OrtCrossEncoderReranker` ordena por tokens — destruindo o bucketing por comprimento na CPU (uma passagem curta pareada com uma longa paga padding máximo).
   - [`engine.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-engine/src/engine.rs#L5085-L5090) passa `per_pair_ms: None` fixo — o orçamento adaptativo preditivo do reranker antes do primeiro batch nunca atua.
   - E na busca `Reranked`, [`pipeline.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-search/src/pipeline.rs#L1514-L1527) reconstrói snippets de todos os resultados mesmo para hits cujo texto/ordem não mudou.

### S3. Bugs nos últimos PRs de memória e OCR (`#184`, `eeb5030`, `4a34a32`, `426c7e6`)
1. **Evicção ociosa do reranker (120 s, ADR-0071 / `eeb5030`) é código morto:** `reranker_last_used_ms` é gravado em `engine.rs:3187` e `5082`, mas **nunca é lido em lugar nenhum do workspace**; `on_idle` ([`lanes.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-engine/src/indexing/lanes.rs#L1403-L1409)) só chama `ocr.release_if_idle()`.
2. **`OcrLane::release_now()` / `release_if_idle()` / `release_on_pressure()` NUNCA liberam memória:** limpam `SlotState::Loaded`, mas `self.installed` ([`ocr_lane.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-engine/src/indexing/ocr_lane.rs#L137), [L203-L224](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-engine/src/indexing/ocr_lane.rs#L203-L224)) mantém outro `Arc<dyn OcrEngine>` vivo o tempo todo → **0 bytes liberados** em idle ou Estágio 1 de pressão! E `CeilingPressure` no `OcrPass` ainda lê o piso fixo de 1,75 GB (`engine.rs:2101-2104`) em vez do teto dinâmico por RAM do host.
3. **Rebuild lazy da sessão de indexação burla a política de bateria/GPU:** após Stage 1 chamar `release_indexing_session()`, o `refresh_indexing_power_permission()` vira no-op (porque `self.indexing` é `None`), e então `embed_passages` reconstrói o `ResilientRunner` com `accelerator_allowed: true` ([`embedder.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-infer/src/embedder.rs#L540-L547), [L641-L647](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-infer/src/embedder.rs#L641-L647), [`router.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-infer/src/provider/router.rs#L45)).
4. **High-DF pruning (`#183` + `#185`) está bem implementado (código limpo), mas `df_ratio = 0.50` tem ganho baixo em corpus bilíngue:** em um corpus ~50% PT / ~50% EN, palavras funcionais de um idioma (ex.: `"de"`, `"que"`, `"the"`) tendem a ficar abaixo de 50% do total de chunks e não são podadas — o ganho real medido no `sdc-s` foi apenas −1,5 ms no p50 e 0 ms no p95 ([`report.md`](file:///c:/Users/bernh/Documents/GitHub/seeky/docs/benchmarks/results/2026-12-05-lexical-query-pruning/report.md#L103-L115)).

---

## 4. O `seeky-bench` consegue mostrar essas diferenças (CPU vs GPU vs Auto, OCR, Rerank, BD)?

**Resposta curta: NÃO. Hoje o `seeky-bench` tem pontos cegos críticos que o tornam incapaz de medir e comparar CPU vs GPU vs Auto de forma fiel:**

| # | Ponto cego / bug no `seeky-bench` | Evidência no código | Impacto direto |
|---|---|---|---|
| **B1** | **`perf --suite search` mede 0 ms de query embedding quando `queries ≤ 256` (e thrasha 100% miss quando `> 256`)!** | [`suites.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/tools/seeky-bench/src/perf/suites.rs#L104-L130), [`session.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-core/src/session.rs#L136-L142) | O warm-up preenche o `QueryCache` (capacidade **256**). Nas 30 repetições idênticas, `sdc-smoke` (40) e `mldr-pt` (200) têm **100% cache hit** (latência de embedding = 0 ms!), mascarando completamente diferenças CPU vs WebGPU na busca! |
| **B2** | **`seeky-bench perf` PROÍBE medir reranking!** | [`perf.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/tools/seeky-bench/src/perf.rs#L103-L113), [L301-L306](file:///c:/Users/bernh/Documents/GitHub/seeky/tools/seeky-bench/src/perf.rs#L301-L306) | `parse_stage` rejeita `--stage reranked` e `perf::run` rejeita `--config ranking`. O padrão `--stage single` chama o legado `engine.search()` (sem estágios progressivos nem reranker!). É **impossível** medir S6 ou comparar reranker CPU vs GPU no `perf`. |
| **B3** | **`measured_auto` no `seeky-bench` NUNCA mede reranker nem OCR!** | [`tools/seeky-bench/src/engine.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/tools/seeky-bench/src/engine.rs#L134-L161) | `engine.benchmark_providers()` roda na linha **136**, **antes** de `set_ranking_config` (L149) e **antes** de `set_reranker_pack_for_test` (L160) — e sem OCR. Logo o modo `measured_auto` deixa reranker e OCR sem medição e cai para CPU! |
| **B4** | **`seeky-bench ocr` é hardcoded CPU-only!** | [`tools/seeky-bench/src/ocr.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/tools/seeky-bench/src/ocr.rs#L200-L209), [`perf.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/tools/seeky-bench/src/perf.rs#L479) | Chama `load_cpu_ocr(...)` fixo, sem opção `--backend`/WebGPU/Auto. E `seeky-bench perf` ignora OCR com aviso fixo `"no OCR pack is installed"`. |
| **B5** | **Sem breakdown por estágio nem telemetria de roteamento híbrido** | [`perf.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/tools/seeky-bench/src/perf.rs#L219-L225), [`config_snapshot.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/crates/seeky-engine/src/config_snapshot.rs#L52-L56) | `perf` roda com `telemetry: false` (só mede 1 número total por query; não separa lexical vs filename vs embed vs dense vs rescore vs hidratação vs rerank). E `EngineConfigSnapshot` imprime `Backend::Auto` como `"cpu"` escalar, sem reportar o roteamento real por componente (`query`, `indexing`, `rerank`, `ocr`). |
| **B6** | **Sem separação de cache frio vs quente do SO / banco grande real** | [`perf.rs`](file:///c:/Users/bernh/Documents/GitHub/seeky/tools/seeky-bench/src/perf.rs#L462-L464), [`2026-12-05-sota-storage-vector/report.md`](file:///c:/Users/bernh/Documents/GitHub/seeky/docs/benchmarks/results/2026-12-05-sota-storage-vector/report.md#L10) | As métricas de vetor/armazenamento recentes foram apenas microbenchmarks sintéticos em memória aquecida; os 5 planos recentes seguem sem medição end-to-end em hardware/corpus real na [`maintainer-queue.md`](file:///c:/Users/bernh/Documents/GitHub/seeky/docs/plans/maintainer-queue.md#L24-L31). |

---

## 5. Plano Recomendado de Correção (ordenado por impacto real)

### Prioridade 1 — Corrigir o `seeky-bench` primeiro (para enxergar a verdade antes de otimizar)
1. **Consertar `measured_auto` e visibilidade de roteamento híbrido**: registrar packs de reranker e OCR *antes* de `benchmark_providers()`, e registrar o mapa real `{query, indexing, rerank, ocr} -> provider` no `config.snapshot.json` e nos relatórios.
2. **Habilitar `--stage reranked`, `--config ranking` e `--cold-query-cache` no `seeky-bench perf`**, além de capturar `telemetry: true` para imprimir p50/p95 por sub-estágio (`lexical`, `filename`, `query_embed`, `dense_scan`, `hydrate`, `dedupe`, `snippets`, `rerank`).
3. **Adicionar `--backend cpu|webgpu|auto` ao `seeky-bench ocr`** (e incluir tempo de PDFium + `det` + `rec` separados).

### Prioridade 2 — Eliminar trabalho duplicado e bugs de latência na pesquisa
1. **Corrigir o Two-Tier Live Search (`00574bb`)**: em vez de disparar uma segunda `startSearch` do zero após 220 ms (que cancela Tier 1 ou refaz FTS5+vector+hidratação e dá flicker de volta para `Instant`), ou:
   - manter **uma única sessão** no engine com pausa/gate de rerank configurável (ou comando `continue_rerank` / cache do resultado `Refined` no backend), **ou** no mínimo só disparar o timer *após* o `Refined` de Tier 1 concluir e impedir que Tier 2 regrida a UI para `Instant`/`Hybrid`.
2. **Eliminar hidratação/descompressão zstd duplicada + unificar snapshots na busca**:
   - Reaproveitar os `ChunkContext` já hidratados no `Instant` dentro do `Hybrid` (hidratar apenas o delta de passagens novas do canal `dense`).
   - Executar `lexical` e `filename` em paralelo no estágio `Instant` (com `std::thread::scope` sobre duas conexões do pool) e usar `prepare_cached` / join único sem subqueries correlacionadas `EXISTS(ocr_files)` por linha em `chunk_contexts`.
3. **Reranker**: ordenar *todos* os pares não-cacheados por comprimento **antes** de dividir em micro-batches, e alimentar o `per_pair_ms` real (EWMA) no `RerankWiring`.

### Prioridade 3 — Fazer o `Auto` (CPU + GPU) realmente entregar velocidade
1. **Batching no OCR `rec`** (agrupar crops por buckets de largura, ex. batches de 8–16 linhas na WebGPU / 4–8 na CPU) + **manter o handle do PDF aberto** em `PdfiumRasterizer` durante todas as páginas do documento.
2. **Corrigir os bugs críticos do `Auto`**:
   - Auto-medição em background no primeiro uso quando `WebGPU` está provisionado e `measurements.json` está vazio (ou prompt explícito claro).
   - `MeasurementTable::record` respeitar `ort_version`, `driver_version` e `device_fingerprint` (ou filtrar registros obsoletos no `upsert`).
   - Corrigir `Paused → Default` em `control.rs` para reconstruir sessão de indexação quando o provider de indexação estava degradado em CPU.
   - Remover o `inputs.clone()` em `ResilientRunner::run` (emprestar slices ou só clonar em fallback) e desacoplar o limite de batch WebGPU/`FullSpeed` do teto fixo de 32 passagens.
   - Corrigir o fail-open de `memory.enable_memory_arena_shrinkage` envolvendo `run_with_options` (e usar apenas `"cpu:0"` ou validar o allocator real da WebGPU).
   - Corrigir `OcrLane::release_*` (limpar `self.installed` ou armazenar factory) e ligar o timer de 120 s de evicção ociosa do reranker (`reranker_last_used_ms`).

### Prioridade 4 — Tamanho do banco e I/O em disco
1. **Invalidar `snapshot_cache()`** em `FlatInt8MmapWriter::commit_inner` e `generations::collect_garbage` (corrige o bloqueio de deleção no Windows).
2. **Corrigir amplificação $O(N^2)$ do `flat-int8-mmap`**: compactação em níveis (ou adiar compactação durante bulk indexing) e reusar conexão SQLite em `FlatInt8MmapApplier`.
3. **Corrigir `incremental_vacuum`** (remover o loop redundante de `1..budget`, disparar após `RemoveRoot`/`CollectGarbage`, re-armar até esvaziar freelist) + adicionar limpeza/aviso de `quarantine/` e corrigir `StorageReport::total_bytes()`.
4. **Rodar o bake-off real de chunking (`S5.2`) e de `int8`-only (`Q5`)**: esses são os dois únicos grandes ganhos restantes para levar o disco de ~500 MB para **~200–300 MB** (abaixo do DigUp).

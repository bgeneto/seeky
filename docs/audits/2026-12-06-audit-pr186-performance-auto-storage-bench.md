# Auditoria Pós-Merge (PR #186): Performance, Modo Auto, Armazenamento, Diagnósticos e `seeky-bench`

> [!IMPORTANT]
> **Veredito executivo:** O PR #186 (`b04b8c9`) avançou de forma substancial o plano [`2026-12-06-performance-auto-storage-and-bench-hardening`](../plans/2026-12-06-performance-auto-storage-and-bench-hardening/plan.md) (19/20 passos marcados como concluídos, suíte hardware-free verde em CI), mas **não fecha de forma segura vários dos problemas críticos da auditoria original** e **introduziu regressões funcionais e de performance de alta severidade** — incluindo um **busy-loop de 20 Hz no scheduler**, um **ratchet irreversível que derruba o batch da WebGPU para 1 passagem**, um **vazamento de handle de arquivo PDF no Windows**, **quebra total de navegação no onboarding (`Next` volta para `search`)**, **violações diretas do `ADR-0073`**, e **pontos cegos em builds `--release` no `seeky-bench`** que explicam os próprios bloqueios listados em `S6.4`.
>
> **Total de achados verificados no código (`main` em `b04b8c9`):** **5 Críticos**, **11 Altos**, **12 Médios** e **9 Baixos**. Não foram encontrados deadlocks clássicos (inversão de lock), mas há **4 condições de corrida / TOCTOU reais** e **1 busy-loop infinito**.

---

## 1. Matriz de Validação por Wave

| Wave | Escopo no Plano | Status Real | O que funcionou bem | Principais falhas / regressões encontradas |
|---|---|---|---|---|
| **Wave 1** | `ADR-0073` e emendas de 10 SPECs | **Parcial (descumprida na implementação)** | `ADR-0073` bem redigido; `spec_tests.py --check` e `plan_status.py --check` passam; D6 ajustou corretamente ADR-0016/0025/0057. | Implementação da Wave 6 viola diretamente as Decisões 3, 4, 6 e 8 do `ADR-0073` (itemização de bytes, `Skip` literal, estado de capacidade e resumo capability-level). `plan_status.py` reporta mismatch em `S6.4`. |
| **Wave 2** | `seeky-bench` (observabilidade, `measured_auto`, `reranked`, `ocr`) | **Com bugs críticos em `--release`** | Breakdown por estágio (`stage_latency_ms`), `QueryCache` frio, `ocr` com `raster_ms`/`det_ms`/`rec_ms`, `config_snapshot` com 4 roles e ordem de registro no adapter. | `SEEKY_OCR_DIR` ignorado em `--release` (**C1**); `set_reranker_pack_for_test` não popula `Inner.rerank_dir` (**C2**); `--query-cache cold` não limpa `rerank_cache` (**A1**); `ocr --backend auto` sempre roda CPU (**A2**). |
| **Wave 3** | Pipeline de busca e adaptive live-search | **Parcial com regressões** | Hidratação única no caminho padrão, `db::chunk_contexts` com `LEFT JOIN` + `prepare_cached` fixo, `lexical ∥ filename` sem deadlock, `ReadSnapshot` liberado antes de ONNX (SPEC-0002-R31). | `RefinedHandoffSlot` retém query em texto plano + até 6 MiB de passagens e quase nunca é limpo (**A3**); chave de handoff ignora disponibilidade semântica e `telemetry` (**A4**); reúso de snippets viola `max_results`/R37 (**A5**); espaço no fim da query durante settle perde Tier-2 (**A6**); ordenação global no reranker inverte prioridade sob corte de orçamento e enviesa EWMA (**M3**). |
| **Wave 4** | Modo `Auto`, GPU, OCR batching, PDFium, alívio de memória | **Com regressões críticas de performance/OS** | `PowerState::Unknown` como AC, `ResilientRunner` sem clone no caminho feliz, `accelerator_allowed` preservado em rebuild lazy, batching de OCR `rec` com paridade CTC, `component_routing` com `active_provider()`. | `recommended_indexing_batch()` cria **ratchet irreversível até batch=1** na WebGPU (**A7**); `PdfiumRasterizer` vaza handle de arquivo em `thread_local!` bloqueando deleção no Windows (**A8**); `OcrLane::release_if_idle`/`release_on_pressure` não liberam `self.installed` quando slot já está `Unloaded` (**A9**); TOCTOU entre `ensure_engine` e `Paused→Default` (**M5**); `MeasurementTable::record` ignora `driver_version` antes do `max_by_key` (**M6**). |
| **Wave 5** | `flat-int8-mmap`, GC mmap no Windows, vacuum, `StorageReport` | **Com regressão de busy-loop e falhas de contrato** | Compactação tiered matematicamente correta (sem sobrescrita de live/tombstone), reúso de reader e evicção de writers no applier, `StorageReport::total_bytes()` corrigido, `estimate_build_bytes` inclui cache, remoção do backfill v9→v10 e leaks de órfãos corrigidos. | `vacuum_due()` ignora `vacuum_interval_ms` quando `retry == true` (**busy-loop de 20 Hz**, **A10**); `probe_multiplier`/`probe_floor` ignorados end-to-end no `Store` (**A11**); `Promote` + `CollectGarbage` no mesmo batch pode apagar geração ainda publicada (**A12**); TOCTOU no `snapshot_cache()` (**M8**); `quarantine/` não é podado em abertura v11 e `quarantine_and_recreate` ainda deixa `index/` (**M10**). |
| **Wave 6** | WebGPU no first-run, `calibrate` no onboarding, Advanced Diagnostics | **Com bugs críticos de UX e violação de ADR** | `Provisioner::plan` inclui apenas `webgpu` em hosts elegíveis; `select_default_set` preserva D2; `apply_first_run` faz fail-open para CPU; `en.json`/`pt.json` em paridade. | Conclusão do benchmark no step `calibrate` faz `Next` voltar para `search` (**C3**); `Skip (use CPU)` não cancela benchmark nem descarta medições (**C4**); step `download` não itemiza o pack WebGPU nem seus bytes (**C5**); `mergeProviderDiagnostics` descarta `measured_for_current_fingerprint` (**A13**); `set_provider_policy` deixa `self.inner.backend` obsoleto e `select_backend` não recarrega reranker/OCR (**A14**); corrida no toggle de política em `SettingsView` (**M11**). |

---

## 2. Achados Críticos (P0)

### C1. `seeky-bench` em `--release` ignora `SEEKY_OCR_DIR` completamente (causa direta do bloqueio de `S6.4`)
- **Onde:** [`tools/seeky-bench/src/engine.rs`](../../tools/seeky-bench/src/engine.rs#L128), [`L166-L175`](../../tools/seeky-bench/src/engine.rs#L166-L175); [`crates/seeky-infer/src/ocr_detrec/mod.rs`](../../crates/seeky-infer/src/ocr_detrec/mod.rs#L546-L555); [`crates/seeky-engine/src/engine.rs`](../../crates/seeky-engine/src/engine.rs#L983-L989), [`L1965-L1973`](../../crates/seeky-engine/src/engine.rs#L1965-L1973), [`L3372-L3381`](../../crates/seeky-engine/src/engine.rs#L3372-L3381)
- **Causa raiz:** `BenchInputs::register_ocr_pack()` chama `self.engine.load_installed_ocr()` sem passar `SEEKY_OCR_DIR`. Internamente, `build_installed_ocr_engine`, `installed_ocr_dir` e `benchmark_providers` dependem de `seeky_infer::dev_ocr_dir_override()`, que verifica `cfg!(debug_assertions)` e **sempre retorna `None` em builds `--release`** (SPEC-0013-R22). Como o `data_dir` do `seeky-bench` não possui `installed-assets.json` e `Engine` não tem `set_ocr_pack_for_test` / override explícito:
  1. `register_ocr_pack()` vira no-op silencioso (`Ok(false)`).
  2. `benchmark_providers()` vê `ocr_dir = None` — **`measured_auto` nunca mede OCR em `--release`**.
  3. `config_snapshot()` emite `{"role":"ocr","provider":null}`.
  4. `seeky-bench perf` emite `"ocr unavailable: no OCR pack is installed"` mesmo com `SEEKY_OCR_DIR` válido (exatamente o bloqueio relatado no relatório parcial de `S6.4`).
- **Por que os testes não pegaram:** Testes unitários rodam em debug (`cfg!(debug_assertions) == true`) e o teste da Wave 2 usou um mock `RecordingInputs`.
- **Correção:** Adicionar `Engine::set_ocr_pack_for_test(&self, dir: Option<PathBuf>)` (persistindo em `Inner.ocr_dir`, análogo a `model_dir`/`ort_lib`/`webgpu_lib`), e fazer `BenchInputs::register_ocr_pack()` passar `dev_path("SEEKY_OCR_DIR")`.

### C2. `set_reranker_pack_for_test` nunca grava `Inner.rerank_dir` — quebra `measured_auto` e `config_snapshot()` em `--release`
- **Onde:** [`crates/seeky-engine/src/engine.rs`](../../crates/seeky-engine/src/engine.rs#L368), [`L5021-L5032`](../../crates/seeky-engine/src/engine.rs#L5021-L5032), [`L3366-L3371`](../../crates/seeky-engine/src/engine.rs#L3366-L3371), [`L3085-L3087`](../../crates/seeky-engine/src/engine.rs#L3085-L3087), [`L1705-L1733`](../../crates/seeky-engine/src/engine.rs#L1705-L1733)
- **Causa raiz:** `EngineAdapter::open_with_events` registra `SEEKY_RERANK_DIR` chamando `engine.set_reranker_pack_for_test(dir)`. Esse método chama `install_reranker_pack(...)` (que carrega o modelo em `self.inner.reranker`), mas **nunca atualiza `self.inner.rerank_dir`** (que nasce `None` em `--release`).
- **Impacto em `--release`:**
  1. `benchmark_providers()` lê `self.inner.rerank_dir` (`None`) → **`measured_auto` continua sem medir o reranker**, derrotando a Wave 2 S2.1.
  2. `component_routing()` → `reranker_routing_entry()` sai cedo na L3085 (`installed_rerank_dir == None`) e retorna `NotInstalled` (`provider: null`) mesmo com o reranker residente e servindo `--stage reranked`.
  3. Após evicção ociosa (120 s), `spawn_lazy_reranker_warmup` não consegue recarregar o reranker porque `rerank_dir` é `None`.
- **Correção:** Tornar `Inner.rerank_dir` mutável sob `RwLock<Option<PathBuf>>` (ou `Mutex`) e gravar `dir` em `set_reranker_pack_for_test` antes de `install_reranker_pack`.

### C3. Onboarding `calibrate`: concluir a calibração quebra a navegação — clicar em `Next` volta para `search`
- **Onde:** [`apps/desktop/src/App.tsx`](../../apps/desktop/src/App.tsx#L213-L222); [`apps/desktop/src/onboarding/Onboarding.tsx`](../../apps/desktop/src/onboarding/Onboarding.tsx#L67-L69), [`L113-L131`](../../apps/desktop/src/onboarding/Onboarding.tsx#L113-L131)
- **Causa raiz:** `App.tsx:216` calcula `const calibrate = calibrateOffered({ ..., measured })` dinamicamente a cada render. Quando `benchmark_providers()` termina no passo `"calibrate"`, `settings.benchmarkReport` deixa de ser `null` (e o evento `provider_measured` chega), virando `measured = true` e `calibrate = false` **enquanto o usuário ainda está na tela `"calibrate"`**. Em `Onboarding.tsx:67-68`:
  ```ts
  const steps = onboardingSteps(calibrate); // encolhe para ["welcome", "search", "download", "folder"]
  const index = Math.max(0, steps.indexOf(step)); // indexOf("calibrate") === -1 → index = 0!
  ```
- **Impacto:** Assim que o benchmark termina na tela `calibrate`:
  - Clicar em **Next** (`setStep(steps[index + 1])`) joga o usuário **para trás** em `steps[1]` (`"search"`) em vez de avançar para `"folder"`.
  - Clicar em **Skip (use CPU)** também volta para `"search"`.
  - O botão **Back** desaparece (`index > 0` fica falso), o contador acessível anuncia `"Step 1 of 4"` e nenhum ponto do rodapé fica ativo.
- **Correção:** Fixar (`useState`/snapshot) `calibrate` na abertura da sessão do onboarding (ou incluir `"calibrate"` em `steps` sempre que `step === "calibrate"`).

### C4. `Skip (use CPU)` / `Back` / `Close` não interrompem a calibração nem descartam as medições (viola `ADR-0073` Decisão 6 e Plano D6)
- **Onde:** [`apps/desktop/src/onboarding/Onboarding.tsx`](../../apps/desktop/src/onboarding/Onboarding.tsx#L4), [`L81-L85`](../../apps/desktop/src/onboarding/Onboarding.tsx#L81-L85), [`L125-L131`](../../apps/desktop/src/onboarding/Onboarding.tsx#L125-L131), [`L341-L347`](../../apps/desktop/src/onboarding/Onboarding.tsx#L341-L347); [`crates/seeky-engine/src/engine.rs`](../../crates/seeky-engine/src/engine.rs#L3352-L3419)
- **Causa raiz:** `ADR-0073` Decisão 6 (e Decisão D6 do plano) estabelece explicitamente que clicar em **Skip (use CPU)** deve descartar os registros gravados pela calibração para que o rótulo seja literal. Porém `skipCalibration()` em `Onboarding.tsx:129-131` apenas chama `setStep(steps[index + 1])`. Não existe cancelamento do `benchmark_providers()`, nem snapshot/rollback de `measurements.json`, nem comando IPC para descartar medições ou fixar CPU. O benchmark iniciado automaticamente no `useEffect` continua rodando em background até terminar, grava `measurements.json` e ativa WebGPU sob `Auto`. O comentário na L126 (*"Nothing is written"*) é falso.
- **Correção:** Adicionar suporte a cancelamento/descarte da calibração no engine (ex.: comando IPC `cancel_or_discard_calibration` com token de cancelamento que restaura o snapshot anterior de `measurements.json` ou aplica `ProviderPolicy::Explicit(Cpu)`), e esconder o botão `Skip (use CPU)` quando `phase === "done"`.

### C5. Passo `download` do onboarding não itemiza o pack WebGPU nem seu tamanho em bytes (viola `ADR-0073` Decisão 3 e Plano D6)
- **Onde:** [`apps/desktop/src/onboarding/Onboarding.tsx`](../../apps/desktop/src/onboarding/Onboarding.tsx#L258-L291); [`apps/desktop/src/onboarding/onboarding.ts`](../../apps/desktop/src/onboarding/onboarding.ts#L91-L124); [`apps/desktop/src/i18n/locales/en.json`](../../apps/desktop/src/i18n/locales/en.json#L765-L768); [`pt.json`](../../apps/desktop/src/i18n/locales/pt.json#L765-L768)
- **Causa raiz:** A emenda do `ADR-0073` Decisão 3 sobre `ADR-0016` (decisão 3) e `ADR-0025` (item 5) é estritamente condicional: um runtime GPU só pode entrar no plano padrão se o passo de download **itemizar o pack WebGPU e sua contagem própria de bytes rotulada como aceleração de GPU antes do usuário iniciar o download**. Hoje `DownloadView` expõe apenas o total agregado (`download.total`) e a tela exibe apenas a string estática `"Search model, runtime, and text recognition"`, ocultando os 43,9 MB (Windows) / 17,7 MB (Linux) do pack WebGPU.
- **Correção:** Projetar as linhas itemizadas do `FirstRunPlanView` (incluindo linha separada para o pack WebGPU com rótulo de aceleração GPU e tamanho próprio em bytes quando presente no plano) no `DownloadView` e renderizá-las no step `download` em `en`/`pt`.

---

## 3. Achados Altos (P1)

### A1. `--query-cache cold` não limpa `Engine.rerank_cache` — `--stage reranked` mede hits de cache (~0 ms)
- **Onde:** [`crates/seeky-engine/src/engine.rs`](../../crates/seeky-engine/src/engine.rs#L529), [`L4919-L4923`](../../crates/seeky-engine/src/engine.rs#L4919-L4923), [`L5797`](../../crates/seeky-engine/src/engine.rs#L5797); [`tools/seeky-bench/src/perf.rs`](../../tools/seeky-bench/src/perf.rs#L318-L320)
- **Causa raiz:** `Engine::clear_query_cache()` limpa apenas `inner.query_cache`, deixando intacto `inner.rerank_cache` (LRU de 1.024 pares `(query, passage)`). Em um run `--stage reranked --query-cache cold` com 20 queries × top-20..50 (400–1.000 pares ≤ 1.024), o warm-up preenche `rerank_cache` e todas as repetições medidas acertam o cache a ~0 ms, mascarando completamente a latência do cross-encoder (CPU vs WebGPU).
- **Correção:** Limpar `inner.rerank_cache` junto com `inner.query_cache` em modo `cold` (ou expor `clear_search_caches()`).

### A2. `seeky-bench ocr --backend auto` sempre executa CPU (nunca consulta medições nem WebGPU)
- **Onde:** [`tools/seeky-bench/src/ocr.rs`](../../tools/seeky-bench/src/ocr.rs#L113-L119), [`L323`](../../tools/seeky-bench/src/ocr.rs#L323); [`crates/seeky-engine/src/indexing/ocr_benchmark.rs`](../../crates/seeky-engine/src/indexing/ocr_benchmark.rs#L24-L49); [`crates/seeky-infer/src/session.rs`](../../crates/seeky-infer/src/session.rs#L558-L565)
- **Causa raiz:** `load_ocr` repassa `ProviderPolicy::Auto` diretamente para `ModelRegistry::load_ocr_engine`. Em `seeky-infer`, `provider_candidates(ProviderPolicy::Auto)` retorna `vec![ProviderKind::Cpu]` — o roteamento `Auto` real vive em `seeky-engine` (`session_decision_for` + `MeasurementTable`), nunca invocado aqui.
- **Correção:** Resolver `ProviderPolicy::Auto` via `seeky-engine` (usando `MeasurementTable` do `--data-dir` ou executando `benchmark_ocr_providers` quando não medido) antes de carregar o `OcrEngine`.

### A3. `RefinedHandoffSlot` viola `SPEC-0002-R44` (retém query em texto plano + até 6 MiB de passagens) e quase nunca é limpo
- **Onde:** [`crates/seeky-search/src/pipeline.rs`](../../crates/seeky-search/src/pipeline.rs#L1386-L1416); [`crates/seeky-engine/src/engine.rs`](../../crates/seeky-engine/src/engine.rs#L5196-L5242), [`L5329-L5345`](../../crates/seeky-engine/src/engine.rs#L5329-L5345), [`L1686`](../../crates/seeky-engine/src/engine.rs#L1686)
- **Causa raiz:** Apesar de `RefinedHandoffKey` usar SHA-256 (com comentários afirmando *"the plaintext query is never stored"*), o valor armazenado (`RefinedState`) contém `analysis: QueryAnalysis` (com `normalized`, `semantic_text`, `lexical_keys`, `phrases`, `identifiers`) e `survivors: Vec<(ChunkContext, f64)>` (texto completo das passagens e caminhos de arquivos, até 6 MiB). Além disso, `clear_refined_handoff` só é chamado em `release_idle_reranker` (após 120 s ociosos!) e na rejeição por tamanho excessivo — **nunca** em `set_reranking_enabled(false)`, `set_ranking_config`, `select_backend`, `clear_query_cache`, `shutdown` ou escritas no store.
- **Correção:** Adicionar TTL curto (ex.: 5–10 s, adequado ao `rerankSettleMs = 220 ms`), chamar `clear_refined_handoff` em `clear_query_cache`, `set_ranking_config`, `set_reranking_enabled`, `select_backend`, `set_provider_policy`, alívio de memória (`relieve_memory_pressure`) e `shutdown`, e documentar com precisão a política de retenção efêmera no `SPEC-0002-R44`.

### A4. Chave do `RefinedHandoffSlot` ignora disponibilidade do embedder semântico e flag `telemetry`
- **Onde:** [`crates/seeky-engine/src/engine.rs`](../../crates/seeky-engine/src/engine.rs#L5199-L5218), [`L5703-L5714`](../../crates/seeky-engine/src/engine.rs#L5703-L5714)
- **Causa raiz:** `RefinedHandoffKey` considera apenas `(generations, commit_seq, digest)`. Faltam:
  1. **Disponibilidade semântica:** Se Tier 1 rodou durante o lazy-load do embedder (`semantic_ran: false`) e o embedder termina de carregar antes de Tier 2 (sem mudança em `commit_seq`/`generations`), Tier 2 acerta o cache e devolve resultados puramente léxicos reranqueados.
  2. **`telemetry`:** Se o passo 1 rodou com `telemetry: false` e o passo 2 pede `telemetry: true`, `RefinedState.stage_log` tem `enabled = false`, zerando toda a telemetria do passo 2.
  3. **Bucket temporal (`now`) / TTL:** Consultas com datas relativas (`after:today`) podem servir estado obsoleto através da virada de dia.
- **Correção:** Incluir `semantic_available: bool`, `telemetry: bool` e TTL curto na chave/validação do handoff.

### A5. Reúso de snippets em `build_hits` viola `max_results` / `max_results_cap` e quebra `SPEC-0002-R37`
- **Onde:** [`crates/seeky-search/src/outcome.rs`](../../crates/seeky-search/src/outcome.rs#L255-L308); [`crates/seeky-search/src/snippet/mod.rs`](../../crates/seeky-search/src/snippet/mod.rs#L262-L280)
- **Causa raiz:** Em `outcome.rs:262-280`, quando `rank >= budget`, `(rank < budget)` resulta em `earlier = None`, mas o item fora do orçamento ainda é inserido em `fresh` e `items`! Em seguida `snippet::extract_many(..., &items, top.len(), &options)` calcula seu próprio orçamento sobre `items` (que já excluiu os `k` hits reusados). Se `top.len() > budget` e `k` hits foram reusados, `extract_many` extrai snippets para `k` hits **além de `max_results`**, divergindo do passe bloqueante (SPEC-0002-R37).
- **Correção:** Só inserir em `fresh`/`items` quando `rank < budget` (ou passar `remaining_budget = budget - reused_count` para `extract_many`).

### A6. Live-search (frontend): digitar espaço no final da query durante os 220 ms cancela permanentemente o upgrade Tier-2
- **Onde:** [`apps/desktop/src/search/controller.ts`](../../apps/desktop/src/search/controller.ts#L628-L664); [`apps/desktop/src/search/liveSubmit.ts`](../../apps/desktop/src/search/liveSubmit.ts#L248-L255)
- **Causa raiz:** Após Tier 1 concluir `Refined`, `armUpgrade` agenda `cancelUpgradeTimer` (220 ms). Se o usuário digitar um espaço à direita (`"hello "`) antes dos 220 ms, `inputDraft` chama `clearLiveTimers()` incondicionalmente (L630 — cancelando `cancelUpgradeTimer`), e então `planLiveSubmit` vê `tierKey === state.lastDispatchedKey` e retorna `{ kind: "none" }`. O upgrade Tier-2 nunca é rearmado e a busca fica presa em `Refined` indefinidamente.
- **Correção:** Não chamar `clearLiveTimers()` antes de consultar `planLiveSubmit` quando `planned.intent.kind === "none"` (só cancelar timers quando o plano realmente alterar a consulta/intenção).

### A7. `recommended_indexing_batch()` gera um ratchet monotônico irreversível que trava a WebGPU em batch = 1 passagem
- **Onde:** [`crates/seeky-infer/src/embedder.rs`](../../crates/seeky-infer/src/embedder.rs#L581-L606), [`L736-L740`](../../crates/seeky-infer/src/embedder.rs#L736-L740); [`crates/seeky-engine/src/indexing/lanes.rs`](../../crates/seeky-engine/src/indexing/lanes.rs#L228-L259), [`L1295-L1331`](../../crates/seeky-engine/src/indexing/lanes.rs#L1295-L1331)
- **Causa raiz:** `OrtTextEmbedder::recommended_indexing_batch()` (L601-605) limita o retorno pelo campo mutável `self.caps`:
  ```rust
  let caps = self.caps.lock().map(|caps| *caps).unwrap_or_default();
  Some((
      max_passages.min(caps.max_batch_size.max(1)),
      ACCELERATOR_WINDOW_TOKENS.min(caps.max_batch_tokens.max(1)),
  ))
  ```
  Porém `FileLaneExecutor::sync_embedder_hint()` lê `recommended_indexing_batch()`, multiplica pelo fator de pressão `indexing_batch_scale()` (ou aplica `crawl_mode`), e chama `embedder.apply_governor_hint(hint)`, que **sobrescreve `self.caps`** (L738-739).
- **Impacto:**
  1. No primeiro ciclo com pressão de memória (`scale < 100%`), cada janela lê o `self.caps` já encolhido, multiplica de novo por `scale` e grava de volta — derrubando o batch da WebGPU para **`(1 passagem, 512 tokens)`** em ~7 janelas.
  2. Como `recommended_indexing_batch()` continua limitado por `self.caps`, **o batch nunca se recupera** mesmo após o fim da pressão, saída do `crawl_mode` ou ativação de `FullSpeed` (além de `SessionConfig::default()` iniciar `caps` em `(32, 8192)`, sabotando o próprio desbloqueio de 128 passagens/32.768 tokens da S4.2!).
- **Correção:** `recommended_indexing_batch()` deve retornar o teto estático de capacidade `(max_passages, ACCELERATOR_WINDOW_TOKENS)` sem cruzar com o `self.caps` mutável.

### A8. `PdfiumRasterizer` vaza handles abertos de PDF em `thread_local!` (bloqueia deleção/renomeação no Windows e serve PDF obsoleto)
- **Onde:** [`crates/seeky-extract/src/ocr/pdfium.rs`](../../crates/seeky-extract/src/ocr/pdfium.rs#L26-L58), [`L60-L97`](../../crates/seeky-extract/src/ocr/pdfium.rs#L60-L97)
- **Causa raiz:** `PdfiumRasterizer` guarda `PdfDocument<'static>` em `thread_local! static OPEN_DOCUMENT` sem implementar `Drop` e sem validar `mtime`/tamanho.
- **Impacto:**
  1. **No Windows:** após terminar o OCR de um arquivo, o handle OS do último PDF permanece aberto na thread semântica indefinidamente (até outro PDF ser processado ou o app fechar), **impedindo o usuário de deletar, renomear ou sobrescrever o próprio arquivo**.
  2. **Cache obsoleto:** Se o mesmo caminho for editado e re-processado na mesma thread (ex.: Linux/macOS), `cached == path` acerta e renderiza o PDF antigo em memória.
  3. **RSS retido:** Estruturas internas do PDFium ficam presas em RAM mesmo após término do OCR ou alívio de pressão.
- **Correção:** Implementar `Drop` em `PdfiumRasterizer` removendo a entrada de `OPEN_DOCUMENT` quando `cached == self.pdf`, garantindo fechamento determinístico do handle ao final da etapa do arquivo.

### A9. `OcrLane::release_if_idle()` e `release_on_pressure()` não liberam `self.installed` quando `OcrEngineSlot` já está `Unloaded`
- **Onde:** [`crates/seeky-engine/src/indexing/ocr_lane.rs`](../../crates/seeky-engine/src/indexing/ocr_lane.rs#L252-L268), [`L298-L305`](../../crates/seeky-engine/src/indexing/ocr_lane.rs#L298-L305); [`crates/seeky-engine/src/indexing/ocr.rs`](../../crates/seeky-engine/src/indexing/ocr.rs#L774)
- **Causa raiz:** `release_if_idle()` e `release_on_pressure()` só chamam `self.drop_installed()` se `self.pass.release_if_idle()` / `self.pass.release_on_pressure()` retornar `true` (transição `Loaded -> Unloaded` em `OcrEngineSlot`). Isso falha em dois cenários comuns:
  1. **Instalado no startup sem nenhum job de OCR:** `install()` guarda `Some(engine)` em `self.installed` com `OcrEngineSlot` em `Unloaded`; logo `release_if_idle()` e `release_on_pressure()` sempre recebem `false` e **nunca liberam as sessões ONNX do OCR**.
  2. **Pressão de memória no meio de uma página (`OcrPass::run_trusting` L774):** `OcrPass` chama `self.release_on_pressure()` diretamente (zerando `OcrEngineSlot` sem tocar em `OcrLane::installed` → 0 bytes liberados durante o passe). Depois, `OcrLane::release_on_pressure()` / `release_if_idle()` encontram o slot já `Unloaded` e nunca chamam `drop_installed()`.
- **Correção:** Avaliar o predicado de ociosidade/pressão independentemente de `OcrEngineSlot` já estar `Unloaded` (ou acionar callback `on_unload` a partir do slot) para que `drop_installed()` sempre solte a última `Arc<dyn OcrEngine>`.

### A10. Scheduler `vacuum_due()` ignora `vacuum_interval_ms` quando `retry == true` → **busy-loop de 20 Hz**
- **Onde:** [`crates/seeky-engine/src/indexing/scheduler.rs`](../../crates/seeky-engine/src/indexing/scheduler.rs#L2037-L2042), [`L2047-L2086`](../../crates/seeky-engine/src/indexing/scheduler.rs#L2047-L2086), [`L1956-L1967`](../../crates/seeky-engine/src/indexing/scheduler.rs#L1956-L1967)
- **Causa raiz:** `vacuum_due` faz `state.retry || state.last_ms.is_none_or(|last| now_ms.saturating_sub(last) >= interval_ms)`. Quando `remaining > 0`, `vacuum_tick` grava `state.retry = true`. Na iteração seguinte do `lane_loop` (**50 ms depois**), `state.retry` faz curto-circuito e **ignora totalmente `vacuum_interval_ms` (30.000 ms)**, submetendo `WriteCommand::IncrementalVacuum { pages: 1_024 }` + leitura de `freelist_pages()` **20 vezes por segundo**.
- **Impacto:** Se o freelist não zerar (ex.: leitor/WAL pinado ou páginas não-reclamáveis), `state.retry` fica `true` para sempre, gerando um **busy-loop infinito de 20 Hz** na thread semântica e no writer SQLite, queimando CPU/I/O em idle e contradizendo os próprios comentários de `scheduler.rs:2075-2076`.
- **Correção:** Exigir sempre o intervalo mínimo (`elapsed >= interval_ms` para `retry`, ou `elapsed >= hourly_interval_ms` quando `retry == false`), além de interromper `retry` se `remaining >= before` (sem progresso).

### A11. `probe_multiplier` / `probe_floor` configurados no manifesto são silenciosamente ignorados end-to-end no `Store`
- **Onde:** [`crates/seeky-store/src/generations.rs`](../../crates/seeky-store/src/generations.rs#L521-L525); [`crates/seeky-store/src/flat_vector.rs`](../../crates/seeky-store/src/flat_vector.rs#L1154-L1161), [`L1955`](../../crates/seeky-store/src/flat_vector.rs#L1955), [`L2131`](../../crates/seeky-store/src/flat_vector.rs#L2131)
- **Causa raiz:**
  1. `begin_generation()` inicializa componentes `flat-int8-mmap` chamando `FlatInt8MmapWriter::open(&directory, &vector_space)` (que usa `ProbeConfig::DEFAULT = (4, 64)`) e faz `writer.commit(...)`, gravando `MANIFEST.json` em disco com `(4, 64)` ignorando `choice.backend.config`.
  2. Quando `FlatInt8MmapApplier::apply_entries()` posteriormente chama `open_with_probe(&directory, &space, probe)`, `open_with_probe` vê o `MANIFEST.json` existente e o retorna intacto, **descartando `probe`**.
  3. `FlatInt8MmapApplier::rebuild()` (L1955) também chama `open()` em vez de `open_with_probe()`.
  4. O teste `flat_int8_mmap_honors_manifest_probe_config` só passou porque chamou `open_with_probe` diretamente em um diretório vazio, sem passar por `Store`/`begin_generation`.
- **Correção:** Passar `ProbeConfig` extraído de `choice.backend.config` em `begin_generation()` e `rebuild()`, e atualizar `probe_multiplier`/`probe_floor` no manifesto ao abrir com nova configuração se divergirem.

### A12. `Promote` + `CollectGarbage` no mesmo batch do writer pode apagar geração ainda publicada (corrida + `PermissionDenied` no Windows)
- **Onde:** [`crates/seeky-store/src/writer.rs`](../../crates/seeky-store/src/writer.rs#L462-L500), [`L591-L701`](../../crates/seeky-store/src/writer.rs#L591-L701); [`crates/seeky-store/src/generations.rs`](../../crates/seeky-store/src/generations.rs#L925-L971), [`L1047-L1056`](../../crates/seeky-store/src/generations.rs#L1047-L1056)
- **Causa raiz:** `next_batch` agrupa comandos consecutivos na mesma transação SQLite. Se `Promote(gen2)` e `CollectGarbage` caírem no mesmo batch (pipelined), `Promote` marca `gen1` como `retired` no SQLite, mas `crate::publish(...)` só troca `inner.published` na L694 (**depois** do commit). `CollectGarbage` roda dentro da mesma transação, vê `gen1` como `retired` e executa `std::fs::remove_dir_all` nos diretórios de `gen1` enquanto leitores concorrentes ainda recebem `gen1` de `inner.published` (podendo re-popular `snapshot_cache()` antes do `remove_dir_all` ou falhar com arquivo deletado; e se `commit_batch` falhar, os diretórios já foram destruídos).
- **Correção:** Tratar `Promote` e `CollectGarbage` como barreiras de batch (ou só executar deleções em disco de `CollectGarbage` *após* `commit_batch` e `crate::publish`).

### A13. `mergeProviderDiagnostics` descarta `measured_for_current_fingerprint` a cada evento do canal ou refresh
- **Onde:** [`apps/desktop/src/settings/diagnostics.ts`](../../apps/desktop/src/settings/diagnostics.ts#L718-L750); [`apps/desktop/src/App.tsx`](../../apps/desktop/src/App.tsx#L213-L215)
- **Causa raiz:** `mergeProviderDiagnostics` preserva `providers`, `gpus` e `routing` (`incoming.X ?? current.X`), mas **esqueceu de incluir `measured_for_current_fingerprint`** nos retornos schema-1 (L735-741) e schema-2 (L743-749). Após o primeiro evento push `provider-diagnostics`, o campo vira `undefined` e `App.tsx:213-215` cai silenciosamente no fallback `webgpuMeasured(...)` (que ignora validade de fingerprint ORT/driver).
- **Correção:** Preservar `measured_for_current_fingerprint: incoming.measured_for_current_fingerprint ?? current.measured_for_current_fingerprint` em ambos os ramos de `mergeProviderDiagnostics`.

### A14. `set_provider_policy` deixa `self.inner.backend` obsoleto; `select_backend` não recarrega/libera reranker nem OCR
- **Onde:** [`crates/seeky-engine/src/engine.rs`](../../crates/seeky-engine/src/engine.rs#L3303-L3341), [`L4175-L4207`](../../crates/seeky-engine/src/engine.rs#L4175-L4207), [`L2043`](../../crates/seeky-engine/src/engine.rs#L2043), [`L2982`](../../crates/seeky-engine/src/engine.rs#L2982)
- **Causa raiz:**
  - `set_provider_policy` sobrescreve `status.backend` apenas no valor retornado (L3337-3339), sem atualizar `self.inner.backend`. Qualquer `engine.status()` ou `component_routing()` subsequente continua lendo o `self.inner.backend` antigo (inclusive o teste unitário na L7840 valida o valor obsoleto `"Auto"`!).
  - `select_backend` atualiza `self.inner.backend` e limpa `engine` + `query_cache`, mas nunca chama `release_idle_reranker` nem `load_installed_ocr_inner(true)`, deixando reranker e OCR no provider antigo.
- **Correção:** Atualizar `self.inner.backend` dentro de `set_provider_policy` e alinhar `select_backend` para liberar/recarregar reranker e OCR como `set_provider_policy` faz.

---

## 4. Achados Médios (P2)

| # | Wave | Problema verificado | Onde | Correção recomendada |
|---|---|---|---|---|
| **M1** | W2 | `require_rerank_reachable` só checa `rerank.enabled` (não verifica se o modelo carregou); se `SEEKY_RERANK_DIR` faltar/falhar, `perf --stage reranked` roda todas as queries e termina com `"no results received"`. | [`tools/seeky-bench/src/perf.rs`](../../tools/seeky-bench/src/perf.rs#L140-L149) | Retornar erro tipado de `set_reranker_pack_for_test` ou verificar `engine.reranker_loaded()` em `require_rerank_reachable`. |
| **M2** | W2 | `system.provider` e `indexing.provider` em `results.json` / `summary.md` ainda achatam `Backend::Auto` para `"cpu"`; `seeky-bench ocr` reporta `descriptor.provider` em vez de `active_provider()` (ocultando fallback WebGPU→CPU). | [`config_snapshot.rs`](../../crates/seeky-engine/src/config_snapshot.rs#L55-L59), [`report.rs`](../../crates/seeky-eval/src/report.rs#L880), [`ocr.rs`](../../tools/seeky-bench/src/ocr.rs#L608-L612) | Renderizar `execution.routing` no `summary.md`, derivar `indexing.provider` da role `indexing` e usar `engine.active_provider()` no `seeky-bench ocr`. |
| **M3** | W3 | Ordenação global por comprimento antes do loop de orçamento S6 no reranker (`rerank.rs:509-543`) **inverte prioridade** (sob corte de orçamento, reranqueia passagens curtas de baixo rank e descarta passagens longas de rank #1/#2), usa batch 0 (mais curto) para prever custo dos maiores e envia apenas o último batch (mais lento) ao EWMA — ignorando overruns (`cost > remaining`). | [`crates/seeky-search/src/rerank.rs`](../../crates/seeky-search/src/rerank.rs#L509-L543), [`L585-L619`](../../crates/seeky-search/src/rerank.rs#L585-L619) | Aplicar o corte preditivo de orçamento (ou fatiar em janelas de rank) *antes* de ordenar por comprimento; reportar `total_cost / total_pairs` ao `cost_sink` inclusive em overrun. |
| **M4** | W3 | Emissão `Emission::Reranked` espúria em handoff hit quando reranking está proibido/pulado (`QueryClass`, `confident_filename_skip`), violando `SPEC-0002-R40`; `handoff_enabled` publica mesmo quando `stop_after: None`; e `search_reranked_from_refined` nunca reutiliza snippets de `Refined`. | [`crates/seeky-engine/src/engine.rs`](../../crates/seeky-engine/src/engine.rs#L5835), [`crates/seeky-search/src/pipeline.rs`](../../crates/seeky-search/src/pipeline.rs#L1242-L1280), [`L1464-L1481`](../../crates/seeky-search/src/pipeline.rs#L1464-L1481) | Só habilitar publicação de handoff quando `stop_after == Some(Emission::Refined)`; não fabricar `Reranked` quando pulado; carregar `snippet_reuse` no `RefinedState`. |
| **M5** | W3 | Duplo `QueryGuard` em `run_rerank_only_pass`: `run_session_pass` segura um `query_guard` enquanto `run_rerank_only_pass` cria um segundo, impedindo que `SessionObserver::emit` zere `control.queries` durante `state.push(update)` (SPEC-0002-R31). | [`crates/seeky-engine/src/engine.rs`](../../crates/seeky-engine/src/engine.rs#L5694), [`L5876`](../../crates/seeky-engine/src/engine.rs#L5876), [`L6086`](../../crates/seeky-engine/src/engine.rs#L6086) | Mover o `query_guard` para dentro do observer em ambos os caminhos (ou dropar o externo antes de chamar `run_rerank_only_pass`). |
| **M6** | W3 | Flicker na linha de status no Tier-2 (`submitSearch` reseta `status: "starting"` e `stage: null`) e `applySearchUpdate` descarta resultado final se `is_final: true` chegar abaixo de `stageFloor`. | [`apps/desktop/src/search/controller.ts`](../../apps/desktop/src/search/controller.ts#L359), [`store.ts`](../../apps/desktop/src/search/store.ts#L171-L189), [`L270-L292`](../../apps/desktop/src/search/store.ts#L270-L292) | Preservar o status visual durante upgrade silencioso Tier-2 e sempre adotar `is_final: true` se nenhum estágio superior foi emitido. |
| **M7** | W4 | Corrida TOCTOU entre `ensure_engine` e `rebuild_sessions_for_governor_mode`: `rebuild` não adquire `state.engine_load` nem incrementa geração, então um `ensure_engine` que iniciou em `Paused` pode publicar o placeholder CPU depois que `Paused→Default` já limpou `state.engine`. Além disso, `rebuild` chama `load_installed_ocr(state, true)` de forma síncrona na thread do `set_mode`. | [`crates/seeky-engine/src/engine.rs`](../../crates/seeky-engine/src/engine.rs#L1026-L1039), [`L1491-L1563`](../../crates/seeky-engine/src/engine.rs#L1491-L1563) | Usar contador atômico de geração verificado antes de publicar `state.engine` (e liberar OCR lazy em vez de recarregar sincronamente em `set_mode`). |
| **M8** | W4 | `MeasurementTable::record()` seleciona o maior `measured_at_unix_s` **sem filtrar `driver_version`**, fazendo um registro mais novo de outro driver mascarar um registro válido do driver atual (ex.: rollback de driver ou clock skew). | [`crates/seeky-core/src/provider.rs`](../../crates/seeky-core/src/provider.rs#L527-L549), [`L708-L729`](../../crates/seeky-core/src/provider.rs#L708-L729) | Filtrar por `driver_version` *antes* de aplicar `max_by_key(|r| r.measured_at_unix_s)`. |
| **M9** | W4 | `OcrLane::record_terminal_outcome()` retorna `NotRun` silenciosamente após `release_now()`/`release_if_idle()` limpar `self.installed`, fazendo PDFs corrompidos ou de 0 páginas serem re-enfileirados a cada inicialização. | [`crates/seeky-engine/src/indexing/ocr_lane.rs`](../../crates/seeky-engine/src/indexing/ocr_lane.rs#L428-L440) | Guardar `OcrActiveIdentity` em campo leve separado do `Arc<dyn OcrEngine>`. |
| **M10** | W5 | Corrida TOCTOU em `FlatInt8MmapIndex::open()`: lê manifesto e mapeia segmentos fora do lock de `snapshot_cache()`, podendo re-inserir mmaps obsoletos *após* `invalidate_snapshot_cache` em `commit_inner()`. | [`crates/seeky-store/src/flat_vector.rs`](../../crates/seeky-store/src/flat_vector.rs#L567-L657), [`L1379-L1388`](../../crates/seeky-store/src/flat_vector.rs#L1379-L1388) | Validar um contador de época por diretório (ou global) sob `snapshot_cache().lock()` antes de inserir. |
| **M11** | W5 | `incremental_vacuum` tem falso gatilho do loop `1..budget` quando apenas 1 página pode ser liberada; `VACUUM_AFTER_DELETE_PAGES = 4_096` pode disparar 4.096 transações implícitas seguidas no writer se o SQLite embutido liberar 1 página por statement; e `process_batch` envia `flight.reply` *antes* do vacuum pós-delete (e roda mesmo se `apply_one` falhou). | [`crates/seeky-store/src/writer.rs`](../../crates/seeky-store/src/writer.rs#L584-L589), [`L699-L718`](../../crates/seeky-store/src/writer.rs#L699-L718), [`L1306-L1328`](../../crates/seeky-store/src/writer.rs#L1306-L1328) | Só rodar o loop fallback se uma segunda chamada realmente progredir; limitar o batch pós-delete; só disparar `vacuum_due` quando o comando teve sucesso. |
| **M12** | W5 | `quarantine/` **não** é podado na abertura v11 (`Store::open_with` na verdade chama `create_dir_all("quarantine")`), e `Store::quarantine_and_recreate` ainda deixa `index/`, `.clean-shutdown` e `snapshot_cache()` para trás (descumprindo S5.3). | [`crates/seeky-store/src/lib.rs`](../../crates/seeky-store/src/lib.rs#L607-L608), [`L1228-L1248`](../../crates/seeky-store/src/lib.rs#L1228-L1248) | Remover `create_dir_all("quarantine")` em abertura normal, podar `quarantine/` se existir, e atualizar `quarantine_and_recreate` para limpar `index/`, `.clean-shutdown` e invalidar `snapshot_cache()`. |
| **M13** | W6 | **Corridas e lacunas no Advanced Diagnostics:** (1) trocar política em `SettingsView.tsx:326-327` dispara `setPolicy` e `probeBackend` em paralelo — `setPolicy` lê `READY` antes de `probeBackend` terminar (`ACTIVE`), e `probeBackend` nunca atualiza diagnósticos; (2) `runProviderBenchmark` não chama `readDiagnostics()` (não atualiza `providers`, `gpus`, `measured_for_current_fingerprint`); (3) `pause()`/`resume()`/`toggleFullSpeed()` não atualizam diagnósticos; (4) `readDiagnostics()` concorrentes não têm sequência contra resposta fora de ordem. | [`SettingsView.tsx`](../../apps/desktop/src/settings/SettingsView.tsx#L321-L328), [`App.tsx`](../../apps/desktop/src/App.tsx#L431-L444), [`L811-L813`](../../apps/desktop/src/App.tsx#L811-L813), [`settings/controller.ts`](../../apps/desktop/src/settings/controller.ts#L273-L294), [`L928-L946`](../../apps/desktop/src/settings/controller.ts#L928-L946) | Sequenciar `setPolicy` → `probeBackend` → `refreshRouting()`, chamar `readDiagnostics()` após benchmark e mudanças de modo de indexação, e adicionar `requestSeq` em `readDiagnostics()`. |
| **M14** | W6 | Resumo do `calibrate` vaza `modelId`, percentuais (`chip.pct`) e índice `GPU #0` (viola `ADR-0073` Decisão 8 / Vision §5.2); e falha do WebGPU em `apply_first_run` só loga sem registrar estado de capacidade (viola `ADR-0073` Decisão 4). | [`Onboarding.tsx`](../../apps/desktop/src/onboarding/Onboarding.tsx#L134-L171), [`engine.rs`](../../crates/seeky-engine/src/engine.rs#L3932-L3944) | Renderizar resumo capability-level próprio no onboarding (sem `modelId`/`pct`/`GPU #0`) e registrar `CapabilityState::Failed` para WebGPU em `apply_webgpu_companion`. |

---

## 5. Achados Baixos & Higiene (P3)

1. **`interference_suite` sobrescreve `--stage` silenciosamente para `Hybrid`:** [`tools/seeky-bench/src/perf.rs`](../../tools/seeky-bench/src/perf.rs#L941) (`options.stage.map(|_| Emission::Hybrid)`).
2. **Dupla hidratação quando `dense_min_tokens.is_some()`:** [`crates/seeky-search/src/retrieve/dense.rs`](../../crates/seeky-search/src/retrieve/dense.rs#L79-L82) descarta os `ChunkContext` hidratados e `Hybrid` re-hidrata os mesmos IDs.
3. **`RerankCostEstimate` não resetado na troca de pack/provider e `micro_batch` olha `descriptor().provider` em vez de `active_provider()`:** [`engine.rs`](../../crates/seeky-engine/src/engine.rs#L1799-L1812), [`rerank.rs`](../../crates/seeky-search/src/rerank.rs#L515).
4. **`SnippetReport` com `requested: 0, computed: 0` quando todos os snippets são reusados:** [`crates/seeky-search/src/outcome.rs`](../../crates/seeky-search/src/outcome.rs#L288-L308).
5. **`session.rs` `run_fail_open` envolve `feeds()` e `extract_outputs()`:** se `extract_outputs()` falhar com `ShapeMismatch`, executa a inferência ONNX duas vezes sem motivo ([`session.rs`](../../crates/seeky-infer/src/session.rs#L388-L399)); `optimized.onnx` ainda é gravado no disco na primeira carga apesar de nunca ser lido.
6. **`ocr_detrec/mod.rs`:** código morto duplicado `if shape.is_empty()` ([`L199-L204`](../../crates/seeky-infer/src/ocr_detrec/mod.rs#L199-L204)), falta de validação explícita `shape.len() == 3`, e `rec_batch_limit` fixo em 16 mesmo após fallback WebGPU→CPU.
7. **`install_reranker_pack` grava `reranker_last_used_ms` depois de publicar `state.reranker`:** pequena janela de corrida com `on_idle` ([`engine.rs`](../../crates/seeky-engine/src/engine.rs#L1807-L1812)); `active_provider()` do reranker/OCR trava no mutex da sessão durante inferência ativa ([`reranker.rs`](../../crates/seeky-infer/src/reranker.rs#L137-L147), [`ocr_detrec/mod.rs`](../../crates/seeky-infer/src/ocr_detrec/mod.rs#L433-L446)); `OrtTextEmbedder::indexing_provider()` ignora `accelerator_allowed` enquanto slot está `None` ([`embedder.rs`](../../crates/seeky-infer/src/embedder.rs#L553-L563)).
8. **`flat-int8-mmap` sem compactação para 1 segmento em idle ou promoção:** componentes podem permanecer em até 32 segmentos indefinidamente ([`flat_vector.rs`](../../crates/seeky-store/src/flat_vector.rs#L1366-L1378)); `probe_config` não filtra por `modality` ([`L1841-L1847`](../../crates/seeky-store/src/flat_vector.rs#L1841-L1847)); reader do applier não fecha em `relieve_memory_pressure()`; braço morto `WriteCommand::IncrementalVacuum` em `apply_one` ([`writer.rs`](../../crates/seeky-store/src/writer.rs#L1252-L1254)).
9. **Higiene do plano (`plan_status.py`):** `S6.4` aparece como mismatch porque os commits `cfc286f`/`e46113d`/`6facdbe` carregam o trailer `Step: S6.4` mesmo com o passo ainda aberto (`[ ]`) aguardando hardware e validação manual.

---

## 6. Análise Consolidada de Concorrência, Deadlocks e Race Conditions

- **Deadlocks:** **Nenhum deadlock encontrado.**
  - `refined_handoff`, `LeasedReader::phase`, `std::thread::scope` (`lexical ∥ filename`), `OcrLane` reload/release e evicção ociosa do reranker não fazem aninhamento invertido de locks; `ReaderPool::acquire` abre conexão read-only sob exaustão do pool, evitando starvations/deadlocks no `Instant` paralelo.
  - `SPEC-0002-R31` (nenhum `ReadSnapshot` segurado durante inferência ONNX) está respeitado nos caminhos atuais.
- **Livelock / Busy-loop (1):**
  - `scheduler.rs::vacuum_due()` entra em **busy-loop de 20 Hz** enquanto `freelist_pages() > 0` (**A10**).
- **Condições de Corrida / TOCTOU (4):**
  1. `Promote` + `CollectGarbage` no mesmo batch do writer apagando geração ainda publicada em `inner.published` (**A12**).
  2. `FlatInt8MmapIndex::open()` re-populando `snapshot_cache()` após `invalidate_snapshot_cache` em `commit_inner()` (**M10**).
  3. `ensure_engine` vs `rebuild_sessions_for_governor_mode` publicando placeholder CPU após `Paused → Default` (**M7**).
  4. `SettingsView.tsx` disparando `setPolicy` + `probeBackend` concorrentemente + `readDiagnostics()` sem ordenação por sequência (**M13**), além da corrida de digitação no live-search (**A6**) e da janela estreita de timestamp em `install_reranker_pack` (P3 #7).

---

## 7. Plano de Correção Priorizado (antes do closeout de `S6.4`)

### Lote 1 — Bloqueadores de `S6.4` e regressões críticas de runtime (fazer primeiro)
1. **Desbloquear `seeky-bench` em `--release`:** corrigir `SEEKY_OCR_DIR` via `set_ocr_pack_for_test` (**C1**), gravar `Inner.rerank_dir` em `set_reranker_pack_for_test` (**C2**), limpar `rerank_cache` no `--query-cache cold` (**A1**) e rotear `ocr --backend auto` pelo engine (**A2**).
2. **Estancar regressões severas de CPU/GPU/OS:** remover clamp mutável de `self.caps` em `recommended_indexing_batch()` (**A7**), adicionar `Drop` em `PdfiumRasterizer` (**A8**), corrigir busy-loop 20 Hz em `vacuum_due()` (**A10**), corrigir `OcrLane::release_if_idle`/`release_on_pressure` (**A9**) e corrigir `begin_generation`/`rebuild` para honrar `probe_multiplier`/`probe_floor` (**A11**).

### Lote 2 — Correções de Onboarding, Diagnósticos e `ADR-0073` (antes de validar UI manual em `S6.4`)
3. Fixar `calibrate` na sessão do `Onboarding` para não voltar a `search` ao concluir (**C3**).
4. Implementar cancelamento/descarte real de medições no `Skip (use CPU)` (**C4**) e itemizar o pack WebGPU com seus bytes no step `download` (**C5**), ajustando resumo capability-level e estado de capacidade (**M14**).
5. Preservar `measured_for_current_fingerprint` em `mergeProviderDiagnostics` (**A13**), sincronizar `self.inner.backend` em `set_provider_policy` e recarregar reranker/OCR em `select_backend` (**A14**), e corrigir a corrida `setPolicy`/`probeBackend` + refreshes faltantes em **M13**.

### Lote 3 — Robustez da busca, armazenamento e corridas TOCTOU
6. Corrigir `build_hits` (`max_results`/R37, **A5**), TTL/limpeza/chave do `RefinedHandoffSlot` (**A3**, **A4**, **M4**, **M5**), espaço à direita no live-search (**A6**, **M6**) e corte de orçamento/EWMA no reranker (**M3**).
7. Blindar `Promote`/`CollectGarbage` (**A12**), época de invalidação no `snapshot_cache()` (**M10**), `ensure_engine` vs `rebuild_sessions_for_governor_mode` (**M7**), `driver_version` em `MeasurementTable::record()` (**M8**), `OcrLane::record_terminal_outcome()` (**M9**), `incremental_vacuum` (**M11**) e limpeza de `quarantine/` + `quarantine_and_recreate` (**M12**).
8. Só então executar o benchmark real de hardware (`S6.4`: CPU vs WebGPU vs Auto, `--query-cache cold`, `instant/hybrid/refined/reranked`, `ocr`, bake-off `S5.2`/`Q5`) e o check manual da UI nos dois temas e dois idiomas.

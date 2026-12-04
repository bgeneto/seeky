# Auditoria e correções pré-lançamento — 2026-12-04

| Campo | Valor |
|---|---|
| Data | 2026-12-04 |
| Baseline inicial | `main` em `716b0236` |
| Base atual da branch | `origin/main` em `51ac8996` (inclui os 3 commits iniciais de storage desta auditoria) |
| Branch de trabalho | `fix/pre-release-2026-12-04` (HEAD `9f61d7fd` + este documento) |
| Escopo | Bugs reais, corridas de concorrência, gargalos de CPU/SQLite/disco, extração, provisionamento, inferência e privacidade local |

---

## 1. Resumo executivo

A auditoria cobriu os 7 caminhos críticos do Seeky (busca progressiva e IPC, indexação concorrente, SQLite e gerações, disco e reindexação, cache/extração/inferência, latência/CPU e app instalado/privacidade local). Todos os defeitos corrigíveis fora dos caminhos reservados pelo plano paralelo ativo (`plan/2026-12-04-indexing-ocr-and-provider-speed`) foram corrigidos com testes *failing-first* e validados pela suíte completa do `AGENTS.md` §5.

- **Fase 1 (já integrada em `origin/main` `51ac8996`)**: 3 commits (`f576efe1`, `06d33c18`, `26092e5e`) corrigindo corrupção de FTS5, GC de gerações, vazamento em rollback de savepoints, planos SQLite, N+1 em `coverage()`, limite de parâmetros SQL em `FileSet` e GC de `embedding_cache`.
- **Fase 2 (6 commits sobre `51ac8996` na branch `fix/pre-release-2026-12-04`)**: `7d0ec73b`, `02eaf214`, `403801f4`, `0f7ef49c`, `a0945175`, `9f61d7fd`.
- **Itens diferidos explicitamente**: defeitos localizados em arquivos sob ownership ativo do plano `plan/2026-12-04-indexing-ocr-and-provider-speed` (conforme `AGENTS.md` §4.6) e medições `--release` com LTO / smoke de instalador em ambiente isolado — todos catalogados na §4 abaixo com arquivo, causa e ação restante.

---

## 2. Correções da Fase 1 (já presentes em `origin/main`)

### 2.1 Corrupção de FTS5 compartilhado durante geração `building` (`f576efe1`)
- **Onde**: `crates/seeky-store/src/writer.rs` (`live_instances`), teste em `crates/seeky-store/tests/index_leaks.rs`.
- **Causa**: `live_instances()` fazia `JOIN` de `index_instances -> generation_components -> generations` sem `DISTINCT`. Quando uma geração `building` compartilhava a instância lexical FTS5 com a geração ativa, cada commit/update/delete/OCR inseria ou removia linhas FTS5 em duplicidade, corrompendo o índice (`SQLITE_CORRUPT` em `integrity-check` com `rank=1`).
- **Patch**: adicionado `SELECT DISTINCT` com `prepare_cached`.
- **Verificação**: teste `file_commits_during_building_generation_do_not_corrupt_shared_lexical_fts` falhava com `DatabaseCorrupt` antes do patch e passa após.

### 2.2 GC de gerações, vazamento de savepoint rollback e spin-wait de leitura (`06d33c18`)
- **Onde**: `crates/seeky-store/src/generations.rs`, `crates/seeky-store/src/writer.rs`, `crates/seeky-store/src/lib.rs`, testes em `crates/seeky-store/tests/generations.rs` e `crates/seeky-store/tests/writer.rs`.
- **Causas e patches**:
  1. `collect_garbage` reescrito em 3 fases: (a) exclusão por instância de diretório externo (evita apagar diretório compartilhado com geração ativa), (b) remoção consistente de `generation_components` para gerações coletadas (eliminando `SQLITE_CONSTRAINT_FOREIGNKEY` 787 permanente), (c) proteção de todas as gerações sobreviventes com `state != 'collected'` (incluindo gerações aposentadas com lease ativo), (d) limpeza de órfãos `index/components/*`, `index/gen-*` e `embedding_cache` de espaços obsoletos mesmo quando `collectible.is_empty()`.
  2. `process_batch` isolou `cmd_touched`, `cmd_touched_vectors`, `cmd_outbox` e `cmd_events` por savepoint para impedir vazamento de eventos/outbox em rollback (preservando avisos `StorageEvent::LowDisk`).
  3. `collect_garbage` no startup envolvido em transação `BEGIN IMMEDIATE`/`COMMIT`/`ROLLBACK`; `Store::read()` recebeu backoff e timeout de 5s no loop de retry para eliminar livelock de 100% CPU caso `publish()` falhe.
- **Verificação**: 5 testes failing-first adicionados (`gc_releases_shared_component_links_for_later_collection`, `gc_keeps_shared_external_component_when_other_instance_is_collected`, `gc_protects_instances_shared_with_pinned_retired_generation`, `gc_sweeps_orphans_even_without_collectible_generations`, `rolled_back_savepoint_does_not_leak_outbox_or_events`).

### 2.3 Planos SQLite, N+1 em `coverage()`, limite de binds `FileSet` e GC de cache (`26092e5e`)
- **Onde**: `crates/seeky-store/src/{schema.rs, writer.rs, db.rs, index.rs, reader.rs, lib.rs, history.rs}`, `crates/seeky-engine/src/{history.rs, engine.rs}`, testes em `crates/seeky-store/tests/query_plans_and_scale.rs`.
- **Causas e patches**:
  1. Migração aditiva `v7` (`QUERY_INDEXES_SCHEMA = 7`) adicionando `idx_passages_text_hash`, `idx_files_indexed_at` e `idx_files_language`.
  2. `delete_unit_vectors_tracked` passou a buscar pela PK `(instance_id, unit_kind, unit_id)` de `vector_entries` em vez de full table scan $O(P^2)$; `live_instances`/`all_vector_instances` elevados para fora do loop de `RemoveRoot`; poda de `embedding_cache` órfão da raiz removida; cache de statements no loop interno de `commit_file` e `delete_file_with`.
  3. Eliminado loop N+1 por arquivo em `db::coverage()` e corrigida sobrecontagem multi-vetor (`COUNT(DISTINCT ...)`).
  4. Limite `MAX_INLINE_FILE_BINDS = 500` com pós-filtragem `FileSet::contains` em Rust para `bm25_filtered`, `bm25_filtered_with`, `filename_files` e `scan_embeddings` (evita erro SQLite >32.766 variáveis); ordenação `order_by_input`/`chunk_contexts` reduzida de $O(K^2)$ para $O(K)$ com `HashMap`.
  5. `PRAGMA temp_store=MEMORY; PRAGMA cache_size=-16000;` em readers, `PRAGMA journal_size_limit=67108864;` no writer; `file_ids_under_path` migrado de `substr(...)` para faixa indexada `path >= ?3 AND path < ?4`.
  6. `seeky-engine/src/history.rs` passou a usar `engine.db_path()` em vez de `engine.status()?.db_path`; checkpoints WAL em histórico evitados quando `deleted == 0` e mantidos em `Checkpoint::Truncate` quando `deleted > 0` (`SPEC-0002-R55`).
- **Verificação**: 4 testes failing-first em `query_plans_and_scale.rs` (`FileSet` >32.766, `EXPLAIN QUERY PLAN` cobrindo índices, poda de cache em `RemoveRoot`, `coverage()` multi-vetor) + suíte `seeky-store` e `seeky-engine --test history` (25/25).

---

## 3. Correções da Fase 2 (`fix/pre-release-2026-12-04` sobre `51ac8996`)

### 3.1 Busca, reranking, highlights e telemetria progressiva (`7d0ec73b`)
- **Arquivos alterados**:
  - `crates/seeky-search/src/rerank.rs`
  - `crates/seeky-search/src/snippet/highlight.rs`
  - `crates/seeky-search/src/snippet/scorer.rs`
  - `crates/seeky-search/src/diversity.rs`
  - `crates/seeky-search/src/pipeline.rs`
  - `crates/seeky-search/tests/pipeline.rs`
- **Defeitos corrigidos**:
  1. **Underflow aritmético no corte por orçamento do reranker**: `scored` iniciava em `cache_hits` enquanto `reduced_by_budget` calculava `uncached.len() - scored` (pânico em debug / wrap para `usize::MAX` em release quando `batch_index > 0` e `scored > uncached.len()`). Corrigido para `pairs.len().saturating_sub(scored)`.
  2. **Evicção linear na `RerankCache`**: substituída varredura $O(N)$ sob mutex por índice secundário `by_tick: BTreeMap<u64, CacheKey>` com `pop_first()` em $O(\log N)$ e zero clones em `get()`.
  3. **Highlights em Unicode NFD, ligaduras e rejeição de fronteira**:
     - Marcas combinantes `U+0300..=U+036F` eram excluídas de `is_word_char` porque `char::is_alphanumeric()` retorna `false` para elas; agora `folded_matches` mantém marcas combinantes finais anexas ao grafema (marcando `HighlightKind::Folded`) e `exact_matches` não parte o grafema.
     - Matches que iniciavam ou terminavam no meio de expansões multi-caractere (`ß -> ss`, ex.: `"gros"` em `"groß"`) agora são rejeitados comparando `folded.source`.
     - Rejeição de fronteira (`!boundary_ok`) agora ocorre dentro da seleção da chave válida e avança `cursor += 1` em vez de `cursor += key.len()` (corrige `"xfoo-bar"` perdendo `"bar"` e `"annual reports"` perdendo `"annual"`).
  4. **Alocações redundantes no scorer de snippets e MMR**: `HeuristicScorer::score_sentences` pré-converte termos uma vez fora do loop e faz `normalize::fold(sentence)` uma única vez por sentença; `diversity::passage_shingles` calcula FNV-1a em streaming sobre janelas de 3 palavras sem alocar `String` por shingle.
  5. **Cancelamento e telemetria progressiva**: adicionados `retrieve::poll(cancel)?` antes/depois de `dense_query`, fusão, hidratação, digests de dedupe e vetores de diversidade; `Emission::Refined` passa a registrar o evento real `RankingStage::Snippets` (`StageSwitch::Enabled` + `duration_ns` + contagens) e `SearchStage::Snippets` na telemetria (em vez de fabricar `DisabledByConfig`); `Emission::Hybrid` registra `SearchStage::Fuse`; `build_hit_list` respeita `snippet_wiring.clock`; quando o reranker degrada ou pula após `will_rerank`, os snippets já gerados em `Refined` são reutilizados sem recomputação.
- **Testes adicionados**:
  - `rerank::tests::budget_cutoff_with_cache_hits_does_not_underflow`
  - `snippet::highlight::tests::nfd_decomposed_word_keeps_combining_mark_and_marks_folded`
  - `snippet::highlight::tests::ligature_expansion_does_not_match_half_character`
  - `snippet::highlight::tests::rejected_boundary_match_does_not_skip_following_valid_match`
  - `pipeline::progressive_refined_records_snippets_stage_enabled_and_skips_dense_on_cancel`

### 3.2 Sessões progressivas, IPC, busca semântica pós-reinício offline e carga lock-free do modelo (`02eaf214`)
- **Arquivos alterados**:
  - `crates/seeky-engine/src/session.rs`
  - `crates/seeky-engine/src/engine.rs`
  - `crates/seeky-engine/tests/progressive_sessions.rs`
  - `crates/seeky-engine/tests/fixtures/progressive_emissions.json`
  - `apps/desktop/src-tauri/src/sessions.rs`
  - `apps/desktop/src/search/store.ts`
  - `apps/desktop/src/search/controller.ts`
  - `apps/desktop/tests/unit/search-store.test.ts`
  - `apps/desktop/tests/unit/search-controller.test.ts`
- **Defeitos corrigidos**:
  1. **Supersessão não-atômica e corrida `cancel` vs `Completed`**:
     - `SessionRegistry::admit_session` aloca `SessionId` monotônico, captura a sessão interativa ativa anterior e admite a nova sessão sob um único mutex, evitando inversão de identidade em `start_search` concorrentes.
     - `SessionState::cancel_with` verifica `shared.terminal.is_none()` antes de limpar `shared.queue` e publica o desfecho terminal sob o mesmo lock, impedindo perda da atualização final `Completed` já enfileirada; `begin_shutdown` também preserva a fila de sessões já terminais.
  2. **Registro Tauri fora de ordem**: `SessionRegistry` em `apps/desktop/src-tauri/src/sessions.rs` rastreia `highest_admitted: u64`, impedindo que um `admit` atrasado de sessão antiga sobrescreva uma sessão ativa mais nova ou ressuscite `active` após aposentadoria.
  3. **Exclusão booleana entre chunks ausente em `start_search`**: `LeasedLexical` implementou `LexicalIndex::matching_files`, restaurando paridade com `search_ranked` para consultas como `alpha -beta`.
  4. **Busca semântica permanentemente lexical após reinício offline**: `SessionDense::dense_query` consultava `semantic_ready` antes de `ensure_engine`; após reinício com `SemanticParity::NotRun`, a capacidade ficava em `Provisioning` e `ensure_engine` nunca era chamado. Corrigido para chamar `ensure_engine` quando o estado é `Provisioning | Ready` (mantendo fail-open imediato para `Unavailable | Failed(_)`), ler do snapshot preso ao lease (`read_leased(self.lease)`), respeitar `cancel` e atualizar dinamicamente o rótulo `backend` em `SessionObserver`. Também atualizados `status_of`, `probe_query_embedding` e `config_snapshot` para consultar `text_model_dir(state)` ao vivo.
  5. **Congelamento de `start_search`/`status()` durante carga do modelo ONNX**: introduzido `engine_load: Mutex<()>` single-flight em `Inner`, mantendo `state.engine` bloqueado apenas por nanossegundos para leitura/troca do `Option<Arc<dyn TextEmbedder>>`, e removida retenção de `model_load_last_failure` durante `ensure_engine`.
  6. **Preempção de indexação sem travar escritas**: `run_session_pass` adquire `QueryGuard` e o move para `SessionObserver`, liberando o guard durante `state.push(update)` para que um consumidor lento nunca bloqueie o escritor (`SPEC-0002-R31`).
  7. **Resolução duplicada de filtro**: `validate_session_request` retorna `(limit, Option<ResolvedFilter>)`, evitando chamar `resolve_filter` duas vezes em `start_search`.
  8. **Estado e controlador de busca na UI**:
     - `sessionFailed` em `store.ts` aceita `SessionFailure` precoce com `id > state.slot.id` enquanto `status === "starting"` (evitando spinner permanente na 2ª+ busca), mantendo descarte de falhas de sessões antigas ou divergentes em `"streaming"`.
     - `ResumePoint` preserva `lastQuery`; em rejeições pré-admissão `SearchBusy` ou `MetadataUnavailable` durante uma busca A em `"streaming"`, `controller.ts` restaura `generation` para o run anterior, mantendo o canal da busca A ativo até o `is_final: true`.
     - `cancel()` incrementa `generation`; quando `api.startSearch` resolve após `cancel()`/`leave()`/`stop()`, o controlador chama imediatamente `api.cancelSearch(admitted)` sem gravar histórico nem alterar o estado.
- **Testes adicionados**:
  - `session::tests::cancel_after_completed_preserves_queued_final_update`
  - `progressive_sessions::start_search_enforces_cross_chunk_boolean_exclusion`
  - `sessions::tests::out_of_order_admit_cannot_clobber_newer_active_or_retired_session`
  - `search-store.test.ts` (falha precoce na 2ª busca antes da admissão)
  - `search-controller.test.ts`: `busy_rejection_during_streaming_keeps_first_session_listening` e `cancel_while_start_search_in_flight_cancels_admitted_session`

### 3.3 Extração de documentos, retomada de texto e localizadores (`403801f4`, `9f61d7fd`)
- **Arquivos alterados**:
  - `crates/seeky-extract/src/detect.rs`
  - `crates/seeky-extract/src/formats/html.rs`
  - `crates/seeky-extract/src/formats/text.rs`
  - `crates/seeky-extract/src/zip_support.rs`
  - `crates/seeky-extract/src/chunking/mod.rs`
  - `crates/seeky-engine/src/indexer.rs`
- **Defeitos corrigidos**:
  1. **Detecção de `.mbox`**: arquivos `.mbox` com uma única mensagem ou primeira mensagem >2 KiB eram rejeitados como `Malformed`; agora `has_mbox_from_header` valida o envelope RFC 4155 `From <sender> <date...>` quando `declared == DocumentFormat::Mbox`, mantendo `.txt` iniciando com `"From "` como `PlainText`.
  2. **Leitura ilimitada de `mimetype` e dupla abertura ZIP**: `zip_kind` limita a leitura de `mimetype` a 256 bytes (`entry.take(256)`); `zip_support::open` retorna diretamente o `ZipArchive` já validado sem reabrir o arquivo e reler o diretório central.
  3. **Parser HTML**: nomes de tags normalizados com `to_ascii_lowercase()` (`<SCRIPT>`, `<STYLE>`, `<H1>`, `<BR>`); `<embed>` tratado como void element HTML5 (nunca arma `skip`); tags auto-fechadas (`<iframe/>`, `<script/>`, `<object/>`) não entram em modo `skip` para o resto do documento.
  4. **Deslocamento `next_char` em retomada de texto**: `build_plain`, `build_data`, `build_csv` e `build_rst` passaram a iterar com `split_inclusive('\n')` contabilizando caracteres reais consumidos (incluindo linhas em branco, indentação e `\r\n`) e descontando o separador `\n` inter-bloco (`accepted_chars`) quando truncados no meio de uma linha, eliminando loops infinitos e sobreposições na retomada.
  5. **Localizadores de chunk**: `resident_locator` (`chunking/mod.rs`) e `locator_for_char_span` (`indexer.rs`) substituíram varredura linear $O(N)$ por busca binária com `partition_point` ($O(\log N)$).
- **Testes adicionados**:
  - `detect::tests::single_message_mbox_is_detected_and_plain_text_starting_with_from_is_not`
  - `formats::html::tests::uppercase_tags_and_void_embed_or_self_closing_iframe_keep_visible_text`
  - `formats::text::tests::resumed_text_extraction_advances_past_blank_lines_and_crlf`

### 3.4 Provisionamento, providers e inferência (`0f7ef49c`)
- **Arquivos alterados**:
  - `crates/seeky-provision/src/provision.rs`
  - `crates/seeky-provision/src/provision/tests.rs`
  - `crates/seeky-provision/src/cache.rs`
  - `crates/seeky-provision/src/transport/ureq_transport.rs`
  - `crates/seeky-infer/src/runtime.rs`
  - `crates/seeky-infer/src/webgpu.rs`
  - `crates/seeky-infer/src/session.rs`
  - `crates/seeky-infer/src/tokens.rs`
  - `crates/seeky-infer/src/embedder.rs`
  - `crates/seeky-infer/src/reranker.rs`
- **Defeitos corrigidos**:
  1. **Bloqueio de 24h após crash e corrida TOCTOU no `InstanceLock`**: migrado para lock consultivo do SO (`File::try_lock()`) gravando `{now} pid={pid}`, liberando automaticamente no crash/encerramento do processo e preservando compatibilidade com arquivos legados somente-timestamp e com a remoção no `Drop`.
  2. **Timeout global de 60s abortando downloads de modelos**: `UreqTransport` trocou `.timeout_global(60s)` por `.timeout_recv_response(60s)` + `.timeout_recv_body(60s)`, evitando abortar transferências ativas de 130–160 MB em conexões comuns.
  3. **Limpeza incompleta de `.part` órfãos**: profundidade de `prune_stale_tmp` elevada de `3` para `6`, alcançando ativos com IDs de 3 segmentos (`tmp/<class>/<a>/<b>/<c>/<role>.part`).
  4. **Estado preso em `Provisioning` após falha em `repair()`**: falhas em `transfer.fetch`/`install_file` agora garantem chamada a `self.recompute_capabilities(sink)` antes de retornar `Err`.
  5. **Ordem de escrita em `remove_pack()`**: grava `provisioned.json` e atualiza estado/capacidades em memória antes de chamar `remove_asset_version`, evitando metadados corrompidos caso uma DLL esteja bloqueada no Windows.
  6. **Colisão de cache ORT e diretório duplicado**: `wrap_runner_with` recalcula `cache_path` para `ProviderKind::Cpu` no fallback em runtime (evitando sobrescrever `optimized.onnx` de WebGPU); `ort_cache_path` evita duplicar `ort/ort` quando `cache_dir` já termina em `ort`.
  7. **WebGPU e paridade de visão**: `webgpu::registered` trocado de `OnceLock<Result>` (envenenamento permanente em erro) para `Mutex<bool>` (retentável após reparo/instalação); `load_vision_embedder` passa a chamar `self.refuse_parity(manifest, variant, provider)` em falha de paridade.
  8. **Inferência (zero-clone, pooling e cross-encoder)**:
     - `OrtSessionRunner::run` move `input.shape` e `input.values` de `Vec<NamedTensor>` em vez de clonar todos os tensores de entrada a cada inferência.
     - `PoolingMode::Mean` com `PaddingSide::Left` em `embedder.rs` corrigido para iterar `seq.saturating_sub(valid)..seq` em vez de `0..valid` (antes fazia média dos tokens de padding).
     - `tokens.rs` e `reranker.rs`: adicionados `type_ids` em `Encoded`/`PaddedBatch` alimentados por `encoding.get_type_ids()`, configurado `with_truncation` no `RealTokenizer` para preservar `[SEP]`/`</s>`, e ordenados os pares por comprimento antes de formar micro-lotes (reordenando os scores de volta à ordem original).
- **Testes adicionados**:
  - `cache::tests::stale_tmp_entries_are_pruned_by_age` (estendido para `.part` aninhado 4 níveis)
  - `provision::tests::instance_lock_recovers_from_unheld_leftover_file_and_blocks_live_holder`
  - `provision::tests::repair_error_restores_capabilities_instead_of_leaving_provisioning`
  - `embedder::tests::left_padded_mean_pooling_averages_valid_suffix_not_padding`
  - `session::tests::compiled_cache_path_does_not_double_ort_segment`

### 3.5 Privacidade em logs e endurecimento de raízes IPC (`a0945175`)
- **Arquivos alterados**:
  - `apps/desktop/src-tauri/src/logging.rs`
  - `crates/seeky-engine/src/engine.rs`
- **Defeitos corrigidos**:
  1. **Vazamento de caminhos não-citados com espaços nos logs**: `path_end` parava no primeiro espaço, deixando nomes de usuário/pastas/arquivos expostos (ex.: `C:\Users\Alice Smith\My Docs\tax 2026.pdf`). Adicionada continuação `unquoted_space_continues_path` quando o segmento seguinte contém separador ou extensão de arquivo.
  2. **Barra invertida final em saída `Debug` (`\\"`):** `is_escaped_quote` conta barras invertidas consecutivas (número ímpar = aspa escapada; par = fechamento real), evitando engolir o restante da linha de log.
  3. **Camada `stderr` sem redação**: criado `RedactingStderrWriter` usando o mesmo `Redactor` da camada de arquivo.
  4. **Validação de diretório em raízes e remoção de caminhos em `health.last_error`/logs**: `canonical_local_root` exige `canonical.is_dir()`; removidos `root.path` de `health.last_error` e `%error` cru dos logs de carga pós-medição.
- **Testes adicionados**: casos de caminho não-citado com espaços e `root="C:\\Users\\Alice\\" status=ok` em `logging::tests::windows_unc_and_posix_paths_are_all_caught`.

---

## 4. Achados detectados e diferidos (com bloqueio concreto)

### 4.1 Itens em arquivos sob ownership do plano ativo `plan/2026-12-04-indexing-ocr-and-provider-speed`
Conforme `AGENTS.md` §4.6, os arquivos listados como afetados pelo plano `in progress` (`owner: claude-opus-5-5`) **não foram editados** nesta branch para evitar conflitos. Recomenda-se verificar/aplicar os itens abaixo sobre a `main` após o merge daquele plano:

1. **Loop de 100% CPU em `JobOutcome::Failed` não-transiente** (`crates/seeky-engine/src/indexing/scheduler.rs`): ramo de tratamento de falha omite `!reason.is_transient()`, deixando de chamar `FinishJob` ou `DeferJob` e re-reivindicando o mesmo job continuamente.
2. **Finalização prematura em `pending_commit` sobreposto e rollback de lote por `StaleJob` de companion** (`crates/seeky-engine/src/indexing/{lanes.rs, scheduler.rs}`): `InFlightCommit` precisa distinguir commits parciais (`partial: bool`) e retornos `Ok(true)` de `CommitEmbeddings` superssedidos antes de chamar `finalize_settled_jobs`, além de tratar erro em `flush_commit` com `DeferJob` e atualização do `ScopeTracker`.
3. **Companion batching capturando PDFs com OCR parcial** (`crates/seeky-engine/src/indexing/lanes.rs`): `collect_companions` deve excluir `self.ocr_candidate(&candidate)` para não marcar PDFs pendentes de OCR como `Done`.
4. **Erro de `commit_ocr` engolido** (`crates/seeky-engine/src/indexing/{ocr.rs, lanes.rs}`): propagar erro de `commit_ocr` como falha retentável/adiada em vez de encerrar o PDF como `Skipped { Empty }`.
5. **Reuso de OCR ao modificar PDF escaneado (`SPEC-0009-R20`)** (`crates/seeky-engine/src/indexing/lanes.rs`, `crates/seeky-store/src/writer.rs`): ao atualizar arquivo existente com `ImageOnly`, preservar `ocr_files`/`ocr_pages` existentes para reaproveitamento por `raster_sha256`.
6. **Toggle em runtime `set_ocr_enabled()` e recarga de `OcrEngineSlot`** (`crates/seeky-engine/src/indexing/{ocr_lane.rs, ocr.rs}`): compartilhar `Arc<AtomicBool>` com `OcrLane`/`OcrPass` e limpar tanto `Loaded` quanto `Failed` em `OcrEngineSlot::reset()`.
7. **Cancelamento, starvation de 64 jobs e `remove_root` / `reconcile` / watcher / shutdown** (`crates/seeky-engine/src/indexing/{scheduler.rs, reconcile.rs}` e região de shutdown/watcher em `engine.rs`): propagar `cancel_token(job)` em `prepare_file`/`embed_passages`; evitar starvation quando há >64 jobs cancelados na fila; checar cancelamento em `walk_root`/`reconcile` e resolver `ScopeTracker` em `remove_root`/`remove_path`; passar `ProcessMemory` ao `Scheduler`; preservar motivos de pausa em `disk_loop`; acionar reconcile em `WatchMessage::Error`; tratar `RenameMode::Any` desaparecido como remoção; parar watcher antes de `store.shutdown()`.
8. **Reescrita redundante de `vector_entries` em `semantic_windows_batch`** (`crates/seeky-engine/src/indexing/lanes.rs`): pular passagens já indexadas na geração ativa.
9. **Persistência de fallback silencioso em `benchmark_providers`** (`crates/seeky-infer/src/benchmark.rs`): validar o provider efetivo pós-execução também para reranker e OCR (como já ocorre para o embedder).

### 4.2 Validações que exigem ambiente/sessão dedicada
- **Benchmark `--release` completo (`seeky-bench perf` e `eval` semântico CPU-only)**: a compilação `--release` (`lto` + `codegen-units=1`) atingiu OOM quando disputou RAM com a suíte de testes em paralelo. Executar isoladamente em sessão dedicada:
  - `cargo run --release -p seeky-bench -- eval --corpus sdc-smoke --split dev --config tools/seeky-bench/configs/q1-fusion-ident-mmr-off.json --data-dir <temp-data> --output <temp-out>`
  - `cargo run --release -p seeky-bench -- perf --corpus sdc-smoke --config <cpu-semantic.json> --data-dir <temp-data> --output <temp-out> --tier T2 --repetitions 30 --queries 40`
- **Smoke do binário instalado fora do checkout** (perfil limpo em diretório temporário, resolução de ONNX Runtime/PDFium/modelos e reinício offline): executar após gerar o artefato de release dedicado (itens também acompanhados em `docs/plans/maintainer-queue.md`).

---

## 5. Evidências de verificação final

Todos os checks do `AGENTS.md` §5 passaram no HEAD `9f61d7fd`:

| Verificação | Resultado |
|---|---|
| `cargo fmt --all --check` | Passou |
| `cargo clippy --workspace --all-targets -- -D warnings` | Passou |
| `cargo clippy --workspace --all-targets --features hw-tests -- -D warnings` | Passou |
| `cargo test --workspace -j 4` | Passou (todas as crates) |
| `cargo deny check` | Passou (`advisories ok, bans ok, licenses ok, sources ok`) |
| `python tools/spec-tests/spec_tests.py --check` | Passou (1276 nomes verificados: 1195 presentes, 81 em `known-missing.txt`) |
| `python tools/plan-status/plan_status.py --check` | Passou (2 planos, 0 problemas) |
| `python -m unittest discover -s tools/plan-status/tests` | Passou (22/22) |
| `python -m unittest discover -s tools/spec-tests/tests` | Passou (16/16) |
| `apps/desktop`: `npm run build`, `format:check`, `theme:check`, `i18n:check`, `test:unit` | Passou (452/452 testes unitários) |
| Privacidade do diff (`51ac8996..HEAD`) | Sem caminhos pessoais, conteúdo de documento ou segredos |

### Relevância lexical PT/EN (`sdc-smoke`, split `dev`, `ci-smoke-lexical.json`)
- Corpus: `sdc-smoke` (174 documentos / 162 chunks indexados em 440 ms em build debug; 40 consultas `dev`, modo de filtro `pushdown`).
- Métricas obtidas (`9f61d7fd`):
  - `pt nDCG@10`: `0.280815`
  - `en nDCG@10`: `0.417580`
  - `cross-lingual nDCG@10`: `0.185663`
  - `Recall@100`: `0.560783` (referência `2026-12-03-release-audit`: `0.548283`)
  - `MRR@10`: `0.424058` (referência `2026-12-03-release-audit`: `0.409435`)

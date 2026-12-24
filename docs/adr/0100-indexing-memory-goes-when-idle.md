# ADR-0100 — Indexing memory goes when the engine is idle

- **Status:** Accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-23, ADR-0029)
- **Date:** 2026-12-23
- **Related:** [ADR-0064](0064-memory-pressure-relief.md), [ADR-0071](0071-memory-footprint-and-pressure-liveness.md), SPEC-0007 R50, R59 and R68, SPEC-0012 R7 and §5.6, SPEC-0005 R31, plan `2026-12-23-idle-gpu-memory-and-code-coverage`

## Context

An installed 0.7.7 with an empty queue held 7.2 GB of working set and 11.8 GB of
private memory. 6.9 GB of it was GPU memory that Windows had placed in system RAM.
Two causes:

1. **Nothing releases the text model's indexing memory when the work ends.** Only
   memory pressure does (ADR-0064, ADR-0071), and its ceiling is a quarter of the
   host's RAM: 16 GB on that machine. The OCR session and the reranker already go
   after 120 s without use.
2. **A lost GPU device keeps its memory.** After the driver dropped the device, the
   failed session stayed next to its CPU replacement, and so did the query session
   on the same device.

Releasing the indexing session is not enough on a GPU. The WebGPU runtime keeps
its buffers in the device context, which lives while any session of the process
uses it. Measured on an integrated GPU with the shipped model and batches of at
most 16 passages:

| Moment | Private MB | GPU MB |
|---|---:|---:|
| Model loaded | 760 | 401 |
| After three rounds of indexing | 1,990 | 1,285 |
| Indexing session released | 1,645 | 1,285 |
| Whole model released | 432 | 13 |

Loading the model again took 1.1 to 1.2 s, and the first query after it 0.2 s.
These are single runs that show where the memory is; they are not a benchmark.

## Decision

1. **After 120 s without an indexing job, an idle tick releases what indexing left.**
   When the query session is on an accelerator, that is the whole text model;
   otherwise it is the indexing session, and searches keep theirs. The next search or
   job loads what is missing.
2. **A model that has only served searches since it was loaded stays loaded.** So
   the reload is paid once after a run of indexing, not at every pause between
   searches. Lexical results never wait for it.
3. **After an accelerator fails while serving, all its sessions are released** (text
   model, OCR, reranker), when an indexing job next takes the text model or at the next
   idle tick. All sessions share the device, so any runtime failure on it counts, whichever model
   ran.
4. **After that, the process does not use the accelerator again** until the next start
   or until the user runs the speed test, the explicit retry of SPEC-0012 §5.6.
   Nothing probes it in the background: an idle Seeky must stay idle (maintainer
   direction, 2026-12-23).
5. **No release happens while a query is active** (ADR-0071). It is tried again at the
   next idle tick or job.

The memory-pressure stages of ADR-0071 do not change.

## Consequences

- An idle engine no longer keeps gigabytes of GPU or shared memory.
- The first search after indexing has rested for 120 s gets its semantic results
  later by the time of a load: 1.1 to 1.2 s in the runs above, more on a slower
  machine. Its lexical results are not affected.
- A file that changes after such a rest loads the model for its own job, about a second
  of work. Files that change more often than every two minutes keep it loaded.
- A device that was lost under memory shortage is not tried again and again, which
  could disturb other programs on the same GPU. The cost: Seeky stays on CPU after the
  shortage has passed, also when the failure was in one model only.
- The peak during indexing does not change. It needs its own measurement on a
  discrete GPU.
- Forbidden: keeping a session on a device after a runtime failure on it; counting a
  released indexing session as released GPU memory while another session is on the
  device.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Release only the indexing session | Leaves the GPU memory where it is (table). |
| `storageBufferCacheMode = lazyRelease` | Used more in the same run: 2,421 MB of GPU memory instead of 1,278 MB. |
| Lower the memory-pressure ceiling | Slows indexing on machines with free RAM, and still keeps the memory below the new ceiling. |
| Release after every pause, also between searches | Every search after two minutes would wait a second for semantic results. |
| Reload the model right after the release | Costs a second of CPU after each burst of file changes, for a search that may not come. |
| Try the GPU again by itself, with growing pauses | Work in the background of an idle application, which the maintainer does not want; and each new loss can disturb the program that holds the GPU memory. |
| Treat only a lost device as a failure of the provider | The runtime reports a lost device only in the text of an error. |

## Evidence

The measurements above, the plan's **Context and goal**, and the check of the whole
engine under its **Evidence**.

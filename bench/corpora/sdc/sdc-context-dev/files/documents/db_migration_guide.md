ENGINEERING ARCHITECTURE HANDBOOK - STORAGE PLATFORM TEAM
ZERO-DOWNTIME SQLITE TO SEGMENTED INDEX MIGRATION GUIDE (v2.1, 04/2026)

1. Dual-Write and Shadow Verification
Never cut over read traffic before running shadow reads against the target generation for at least 24 hours. Log rank divergence and checksum mismatches without exposing errors to interactive callers.

2. Atomic Pointer Swap and Crash Recovery
Write the new generation manifest to a temporary file, call fsync on both file and parent directory, and atomically rename over the active pointer. On startup, any orphan generation directory older than the grace window is quarantined and reclaimed.

3. Rollback Playbook
Keep the previous generation intact until two consecutive compaction cycles pass parity checks. If p95 query latency regresses by more than 20%, flip the active generation pointer back to the prior revision without re-indexing.

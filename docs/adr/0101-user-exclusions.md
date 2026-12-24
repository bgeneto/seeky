# ADR-0101 — The user excludes subfolders and name patterns

- **Status:** Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-23, ADR-0029)
- **Date:** 2026-12-23
- **Related:** [ADR-0079](0079-default-indexing-exclusions-and-hidden-files.md) (extended, not replaced), [ADR-0065](0065-embedding-cache-orphan-grace.md), [ADR-0092](0092-watcher-safety-and-health-issues.md); SPEC-0006 R70, SPEC-0007 R69, R70 and R71, SPEC-0014 R128 and R129; plan [`2026-12-23-user-exclusions`](../plans/2026-12-23-user-exclusions/plan.md)

## Context

Every changed file under an added folder costs a read, an extraction, index writes,
and embeddings. A user who adds a whole drive also gets its temporary folder, where
builds and programs write all day; that was much of the idle CPU use reported on
0.7.7. The exclusions of ADR-0079 are fixed in code, do not cover such a folder, and
cannot be extended by the user. ADR-0079 names a configuration as future work.

The maintainer decided (2026-12-23) that there are excluded subfolders per folder and
one list of name patterns with partial matches, and that `Temp` and `tmp` directly
under a drive are excluded by default, also for existing installs.

## Decision

1. **Two controls.** Each added folder has a list of excluded subfolders. One list of
   patterns applies to all folders. Both only add to the fixed rules of ADR-0079,
   which cannot be switched off, because they also protect secrets.
2. **Patterns are globs, not regular expressions.** They are matched without regard to
   case against the path below the added folder:
   - `*` matches any characters inside one path segment, `?` matches one character.
     A segment `**` matches zero or more segments.
   - A pattern matches at any depth. A leading `*/` or `**/` says the same. A leading
     single `/` binds the pattern to the added folder.
   - A trailing `/`, `/*`, or `/**` limits the pattern to folders and their content.
   - A pattern that matches a folder excludes everything in it.
   - `\` and `/` are the same. Surrounding spaces, empty lines, and empty or `.`
     segments are dropped. Case is Unicode case, and composed and decomposed letters
     are equal.

   A subfolder is a literal path, never a pattern, compared by whole segments: without
   regard to case on Windows and macOS, with case on Linux.
3. **Refused, with the reason:** a pattern without any letter or digit, with a `..`
   segment, with a drive or a network path, or with more than 256 characters; and a
   list with more than 200 patterns. A list is saved whole or not at all.
4. **`Temp` and `tmp` directly under the root of a drive are fixed exclusions**, in any
   case. The root of a drive is an added folder without a parent folder. Deeper folders
   of that name, and an added folder that is itself `Temp`, are not excluded.
5. **One decision point.** One immutable set holds the fixed name rules, the patterns,
   and the subfolders. Every entry point of SPEC-0007-R61 asks it, and a lane asks again
   before and after it runs a job. A change replaces the set as a whole.
6. **A change applies in the background.** It is saved first. Entries that are now
   excluded leave the index in small batches. If something was taken out of a list, the
   folders concerned are reconciled. An interrupted change is finished by the next
   start, which works through the stored paths again, so also for a folder that is
   offline.
7. **A saved value that cannot be read is an error, not an empty list.** It includes a
   list that breaks the rules above. The folders concerned (all of them for the patterns)
   take no new or changed file, none of their waiting jobs runs, and they are not
   reconciled, until the user saves a valid list; then they are. Their entries stay,
   except those of files that are deleted or renamed meanwhile. A health issue and the
   control say so.
8. **Files on disk are never touched**, and before saving the user sees how many indexed
   files leave the index, with up to ten of them.
9. **Patterns, subfolders, and example paths are never logged**, only counts.

## Consequences

- On an existing install, files in `Temp` or `tmp` directly under an added drive leave the
  index at the next start. Nothing else changes until the user adds an exclusion.
- The operating system still reports changes in an excluded subfolder. They are
  dropped by path before the file is opened. A very large burst can still overflow the
  notification buffer and cause a walk, which skips the subfolder.
- An older version ignores both lists and indexes the excluded files again.
- A folder that is removed and added again starts without excluded subfolders.
- Two added folders can overlap. Excluding a subfolder in one does not exclude it in the
  other, which is then reconciled and takes the files over.
- An excluded subfolder that is renamed or moved is no longer excluded, and its files are
  indexed.
- Forbidden: a second place that decides whether a path is excluded; a pattern list that
  can lift a rule of ADR-0079; treating an unreadable list as empty.

## Alternatives considered

| Option | Why not chosen |
|---|---|
| Regular expressions | A small mistake excludes far too much, `\` conflicts with Windows paths, and the examples the maintainer gave are globs. |
| `Temp` at any depth | Hides a user's folder of that name without notice. |
| The `globset` or `ignore` crate | A new dependency for a small rule set. |
| Reading `.gitignore`, negated patterns, a list per folder | Not asked for; each needs its own rules of precedence. |
| Indexing everything while a list is unreadable | Indexes what the user had excluded, perhaps for privacy. |
| Removing everything while a list is unreadable | Loses an index that a valid list would keep. |

## Evidence

The measurements of idle CPU use in plan
[`2026-12-23-idle-gpu-memory-and-code-coverage`](../plans/2026-12-23-idle-gpu-memory-and-code-coverage/plan.md)
(**Context and goal**, item 4). The cost of the matcher is measured in step S1.2 of the
plan and the scan rate in Wave 2.

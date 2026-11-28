# Decision log

- **Status:** operational record (ADR-0029). The maintainer reads this to
  review agent decisions after the fact.

Agents add one entry per decision they make in place of the maintainer
(ADR-0029 decision 2): ambiguities, document conflicts, missed budgets,
scope beyond named crates, bake-off outcomes, plan §13 open decisions, and
delegated acceptances of specs and ADRs. Newest entries go first. Entries are
never edited; to reverse one, add a new entry that names it.

Entry format:

```text
### D-NNNN — <short question> (YYYY-MM-DD)
- By: <agent identity>, WP-x.y
- Options: <A>; <B>; …
- Chosen: <option>, because <reason citing the binding documents>
- Revert: <what to change to undo it>
- Links: <PR, ADR, spec, report>
```

## Entries

### D-0001 — Adopt autonomous agent operation (2026-11-28)
- By: maintainer, with `llm:claude-opus-5-5@claude-opus-5-5`
- Options: keep every human gate; delegate gates to reviewer agents and keep
  a short list of hard stops; remove every gate.
- Chosen: delegate (ADR-0029), so agents build the software unattended.
- Revert: supersede ADR-0029 and restore the stop list in `AGENTS.md` §4.
- Links: [ADR-0029](../adr/0029-autonomous-agent-operation.md)

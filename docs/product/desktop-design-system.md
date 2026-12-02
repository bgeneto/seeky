# Seeky desktop design system

The desktop shell serves three destinations: Search, Local Files, and Settings.
The app mark and the navigation identify the workspace. Search keeps the query
and its controls above the results. Local Files opens directly on folder
management. Settings opens directly on preferences.

## Layout and typography

- Use the platform UI font stack. Use 26 px for page headings, 14 px for result
  titles and preview text, 13 px for controls and snippets, and 12 px for paths
  and metadata. Use tabular numerals for search timings and scores.
- Use 24 px workspace gutters, 16 px in constrained windows, and 4–12 px within
  control groups. Keep settings and folder content within a 1040 px measure.
- Let results occupy the available width. Keep the list and the resizable
  preview in separate scroll regions. The preview actions stay visible while
  reading. Keep their widths content-driven and let them wrap when needed.
- Use flat result rows with dividers. Give selected rows a tint and border.
  Keep file type beside the path so a clipped path cannot hide the format.

## Color and controls

- Use the two token sets in
  [`theme/tokens.ts`](../../apps/desktop/src/theme/tokens.ts) for surfaces,
  text, focus, selection, and feedback. Keep the existing Seeky mark.
- Standard buttons are 34 px high with a 7 px corner radius. Use the filled
  accent for the primary task, an outlined button for supporting actions,
  and a named icon button for actions such as closing the preview. Use the
  26 px compact icon button for Help in the status bar.
- In Local Files, **Add folder** is the primary action. Put semantic setup
  after the folder list and show its download size and optional role.
  Keep additional model packs and provider choices in Settings.
- The status bar shows indexing progress, an index issue, or the searchable
  file count. Backend and model details belong in Settings and diagnostics.

## Keyboard and states

- **Ctrl+K / ⌘K** returns to Search and focuses the field. **Down** moves from
  the query to results. The list owns one tab stop and announces its active row.
  **Enter** opens the selected preview. **Escape** in the preview closes it
  and returns focus to the list.
- Keep **Filters** and **History** adjacent and available before typing.
  Use the existing engine order and give active filters removable labels.
- Give empty results, startup, indexing, and errors distinct copy and a clear
  next action. Preserve the visible focus ring in both themes and respect
  reduced motion. Keep all interface copy in the English and Portuguese
  catalogs.
- Show confirmations in a toast above the status bar for nine seconds.
  Pause its countdown on hover or keyboard focus. With reduced motion, update
  the countdown bar in steps. Keep task progress and actionable errors beside
  the relevant controls.

Audit this system against [ADR-0012](../adr/0012-two-themes-minimal-ui-en-pt.md)
and [SPEC-0014](../specs/SPEC-0014-desktop-experience.md). Compare the main
views at the normal and minimum desktop sizes with mouse and keyboard.

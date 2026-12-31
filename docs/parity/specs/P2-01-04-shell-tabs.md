# P2-01, P2-04: shell, result tabs and history

Labels: **observed** (MAT was run), **derived** (read in MAT or our source), **inferred**. Look: `design/README.md`, `design/Main.png`, `States.png`, `Start.png`.

1. **Question:** where am I, what have I asked, and how do I get back to it?
2. **Input:** one open dump. **Arguments:** none.
3. **Output:** top bar (dump name; used heap, objects, classes; "Run a query or open an address"), tab strip, toolbar of the active tab, the result, the side inspector, a status bar (rows shown of rows total; selection count and shallow size; the running query with progress and Cancel).
4. **Rules:**
   - every answer is a tab holding one query result; MAT keeps one editor per dump with result panes inside it, plus a list of queries already run (derived, `workbench.dita`)
   - a tab is named by the query and, for a set, by what it was run on; the same query on the same input selects the open tab instead of running again (inferred, ours)
   - "Overview" is always the first tab and cannot be closed. Ctrl W closes a tab
   - history lists what was run in this session, newest first, also for closed tabs; choosing an entry reopens it (derived, NavigatorView, `selectingqueries.dita`). Back and forward move through the tabs visited (inferred)
   - a running query gets its tab at once, with progress; cancel leaves the tab saying cancelled, never a part result (P1-13)
   - an error is shown in the tab with the query's own message; what cannot be computed reads "not available"
   - below 1280 px the inspector starts collapsed; sizes and colours are the design tokens
   - the old routes that this replaces (dashboard, heap explorer pages) are deleted once their replacement is verified; AI, comparison, policy and flame graph pages stay reachable (KEEP-OR-SCRAP)
5. **Next:** every row of a result takes queries (P2-03) and opens new tabs.
6. **Headless:** none; MAT's workbench is SWT only.
7. **Acceptance** (browser test on `generated-compressed.hprof` over the local server): top bar says 54,059 objects and 863 classes (observed, `heap_dump_overview`); the first histogram row is visible at 1440x900 and starts within 150 px of the top; two queries give two tabs; a closed tab is reopened from history without a new run.
8. **Better than MAT:** tabs can be opened and closed by keyboard only, and a finished result is not computed twice.
9. **Needs:** P2-25 (the UI cannot yet run a registry query).
10. **Source:** `org.eclipse.mat.ui.help/reference/workbench.dita`, `selectingqueries.dita` (derived).

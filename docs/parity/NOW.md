STATE: RUN
NEXT: BUILD phase=2

# Now

**Phase:** 2 (failed its gate once, number 13; phase 1 passed, number 12)
**Current row:** none
**Next three rows:** P1-42, P1-44 (before the next gate)
**Blocked:** none
**Waiting for:** nothing

## Fixes from gate 13 (do these first; details in the ledger notes)
1. Build P1-42 and P1-44 (phase 2 rows, still todo) before the next gate.

## P1-41 verified (preset menu entries)
- `QuerySpec.presets` (label and arguments); the MCP tool list, `run --help` and
  the row menu come from it. ui/src/workbench/paths.ts keeps only the footer
  words and tab titles, by preset label.
- P1-42: no query gives a text or composite result through the registry yet; the
  nearest is `heap_dump_overview`, one row that is a list of named properties.
  Its CLI and MCP names and shape must stay (P1-07 rule).
- Checks: target/p1-41/full.sh (28 dumps, default mode; 32 browser tests; Rust
  959; session-ops; 18 harness tests; UI), full.out. Clippy, fmt pass.

## Join of parity/b (b257b92) repaired
- P1-06, harness: on the new shared-chars.hprof `histogram <addresses>
  java.lang.String` names one String twice; MAT counts it twice, we count it once
  (Q54). diff.py `count_once` wants exactly that gap.
- P4-18, engine fault: `waste_in_char_arrays` said "not available" on a Java 9+
  dump before it looked; MAT lists the char[] nothing uses (names.hprof, kept).
- P4-13, harness: MAT stops with an exception on an ArrayList whose array is null
  (hprofagent dumps, kept). Ours must be empty and MAT's OQL must say size 0.
- A fault with more than three parts crashed diff.py's printing; `fault_text`.
- Checks: target/join-full.log, join-keep.log (28 dumps each), join-rust.log,
  join-session.log.

## Gate 13 fix 6 done (P2-31 object names)
- `QueryTable::object_name` names the object in a row's `address` cell, for every
  such table. Loop B's P4-501 overlaps: after the join it should build on this
  (`label_name` in names.rs), not add a second way.
- Checks: target/p2-31/full.sh (28 dumps with the new names.hprof, both modes,
  all 32 browser tests, Rust 957, session-ops, pytests 15, UI). Clippy, fmt pass.
- diff.py now strips the `object_name` column before its other checks read `run`.

## Gate 13 fixes 3 to 5 done (P2-05 palette classes, P2-02 footer, P2-03 submenus)
- The palette asks its own histogram beside the running query (bridge
  `heapClasses`, held once a heap in store.ts), so tests that count `run_query`
  count one more; it says how many classes match.
- Checks: target/fix13b/browser.sh (`.` under heavy.lock, MERGE_CLASS=
  java.lang.String exported): 31 of 31. UI suite and lint pass. No Rust change.

## Before the next gate: a browser test that fails now and then
'paths to GC roots open from a row…' sometimes times out at '4 paths found':
"Find next path" clicked at once after reopening from the history (seen with and
without the P2-23 change; 3 of 3 single runs and the last full run passed). It
may be a lost click in P2-17, not only the test.

## Gate 13 fix 2 done (P2-23 copy selection)
- table.ts `inShownOrder` orders selected rows by their place in each level,
  asking the host for rows not held; `copy()` writes the cells as drawn.
- `ResultTable` takes `inactive`: only the pane in use serves the menu.
- Checks: target/p2-23/browser.sh (all 31: `.` under heavy.lock, MERGE_CLASS=
  java.lang.String exported). UI suite and lint pass. No Rust or engine change.

## Gate 13 fix 1 done (paths tab stuck; Cancel for sort and filter)
- store.ts: a tab that runs again carries `asking`; `arranging` holds pending
  sorts and filters, outside `isBusy` so that a click is not lost to it.
- Checks: target/fix13/browser.sh (`.` under heavy.lock, MERGE_CLASS=java.lang.String
  exported): 31 of 31. UI suite and lint pass. No Rust or engine change.

## Gate 13 (first gate of phase 2, on 262e14d, clean build, empty cache, kept MAT answers): NO-GO
- Verified 24 of 30 rows; sent back P2-02, P2-03, P2-05, P2-17, P2-18, P2-23;
  missing: object names (P2-31), and three older phase 2 rows still todo that
  the last runs passed over: P1-41, P1-42, P1-44.
- diff.py, 27 reference and gate dumps, both modes: every phase 2 section equal.
  mat_rows.py (only the two known MAT faults) and values.py (only MAT's
  sign-extended Latin-1 in 2 strings) as before. Rust 956, session 70, pytests 15,
  UI tests and build, clippy (stable), fmt pass. cancel-sort.py (0.2 s),
  progress.py and time.py hold.
- Browser: 29 of 30; the large-dump cancel took 2.9 s beside diff.py and loop B,
  then 260, 85 and 89 ms in three runs of its own (limit 1.5 s).
- New dump: JDK 17, serial GC, no compressed pointers, extreme field values,
  shadowed fields, reference chains (target/gate13-new/Gate13.java). Equal to MAT.
- Walkthrough: the overview gives the biggest object (a Thread, 30%) and Paths to
  GC roots shows it is a thread root. Stuck at: which thread (no name, P2-31);
  two submenus open at once; attribute names cut with "…" in the inspector.
- Worst: (1) the stuck paths tab; (2) the copied selection is in the wrong order
  and drops names; (3) class search in the palette and unnamed threads.
- No MAT code or text found in the phase (read by the reviewer). No replaced code
  left beyond what P6-05 already lists.
- Time and peak memory, Mnemosyne against MAT: 1 GB 10.7, 11.6 and 11.5 s /
  1184 MB against 44 s / 1267 MB; 206 MB 1.9 s / 262 MB against 10.4 s / 1054 MB.
  Loop B was running (load average about 5). Gate 12 saw 9.4 to 10.2 s on 1 GB:
  time it again at the next gate.

## For phases 3 and 4 (seen at gate 13, rows not touched)
- Seen at P2-31, on gate dumps that the P4 runs do not use: `hash entries` differs
  on gate4 (an all-zero byte[] value is '' where MAT writes class @ address);
  `constant primitive arrays` on gate11 (the second reader cannot read gzip); with
  --keep-unreachable, "list and set values" gets one MAT report query unanswered
  on the three hprofagent dumps, which ends those dumps' comparison early.
- `cargo +1.101 clippy` fails: core/src/query/collections.rs:637
  `chunks_exact_to_as_chunks` (from P4-11). CI uses stable, so CI will fail too.
- diff.py --keep-unreachable differs on gate4, gate4-longchain, gate10 and
  gate11: collections grouped by size, collection fill, map collision and array
  fill ratio (MAT has one object more in a row). Default mode is equal.
- gate10, gate11: thread overview and details (non-ASCII names); gate10 with
  --keep-unreachable: top components. Noted since P2-20.

## P2-28 done (merged paths keep their search)
- core `KeptPaths` (paths.rs), one slot in `QueryStore`, cleared with it. The
  progress coalescer lets a new count start after a finished one.
- Checks: target/p2-28/diff.sh, browser.sh (all 30 tests: `.` under heavy.lock,
  with MERGE_CLASS=java.lang.String exported). Rust, session-ops
  (--features test-fixtures), UI suites and lint pass.

## P2-27 done (keyboard row cursor)
- ResultTable.tsx: `cursor` holds the selection it was made with; any other
  selection takes its place. Keys and reason: Q103.
- Checks: target/p2-27/browser.sh (all tests: `.` under heavy.lock). Rust, UI
  suites and lint pass. No diff.py: UI only.

## P2-24 done (choose the heap)
- `choose_heap(sourceId, number)` (host.rs), then the usual reopen. Every read of
  a picked source goes through `selected_source`, which sets that file's choice.
- `QueryRows.heaps` replaces its `note`; `HeapChooser` in Workbench.tsx.
- Checks: target/p2-24/browser.sh (all 29 tests: `.` under heavy.lock). Rust,
  session-ops and UI suites pass. No diff.py: no query's rows changed.
- Seen, not touched: `cargo clippy -p mnemosyne-desktop-session` (in tauri/) fails
  on two old lines of host.rs, and `cargo fmt --check` there on log_redact.rs.

## P2-29 done (field names in the dialog)
- core query `reference_fields` (inspect.rs); `FieldNames` in Palette.tsx.
- Build the web server with `cd tauri && cargo build --release
  -p mnemosyne-desktop-session --bin mnemosyne-web`, after `cd ui && bun run build`.
- Checks: target/p2-29/browser.sh (all 28 pass: `.` under heavy.lock). Rust,
  session-ops, UI suites and lint pass. No diff.py: no existing rows changed.

## P2-23 done (copy and save value)
- ui/src/workbench/copy.ts and `CopyMenu` in RowMenu.tsx (`Submenu` is shared
  with paths). The view showing rows sets `selectionCopier`.
- core: query `object_values`, and `select_oql` (any set as OQL, used by
  `get_query_selection`). The menu groups by category, not registry order.
- OQL here: `WHERE @toString = "main"`; `toString(s) = ...` does not parse.
- Checks: target/p2-23/values.py (against MAT), browser.sh (all 28 tests: `.`
  under heavy.lock). Rust, session-ops and UI suites pass. No full diff.py: no
  existing query's rows changed.

## P2-22 done (GC roots by type)
- core/src/query/roots.rs: type rows are `RowOf::Section`, class rows
  `RowOf::Roots`, whose level is an object list (opens to references).
- A joined tree draws a blank, not "Calculate", where a group has no retained
  size (ResultTable.tsx).
- Order rows fully: a `HashMap` order changed `--row` from run to run.
- Checks: target/p2-22/run.py [--keep-unreachable] DUMPS (this section alone),
  diff.sh, browser.sh (all 27 tests: `.` under heavy.lock), time.py.
- Full diff.py: only the known gate10 and gate11 differences below.

## P2-30 done (workbench is the default)
- A heap opened anywhere goes to /workbench (`destination` in
  ArtifactLoaderPage.tsx); the workbench links "Open or close" (/) and "Old views".
- Old dominator page deleted; the other old pages wait for P6-05 (Q99).
- Browser tests: `inWorkbench(page)` after `goto`, `openOldViews(page)` for the
  old pages. All 26: `flock ../heavy.lock bash target/p2-30/browser.sh .`
- No Rust changed, so the Rust suite was not run.

## P2-20, P2-21 done (retained sets)
- core/src/query/paths.rs `retained_through` (-f), `retained_without` (-x); the
  second walk never enters what the first reached (observed in MAT).
- `-xfile` is read by cli/src/main.rs only (Q98). P2-29: offer field names.
- Checks: target/p2-20/diff.sh, browser.sh (all 27 tests: `.` under heavy.lock),
  time.py, m.py (ask MAT for a class table).

## Found in P2-20's full run
diff.py fails on the gate dumps, which P2-19's runs left out:
- gate10, gate11, both modes: thread overview and details, non-ASCII thread
  names: MAT's side shows `\uXXXX`, ours the characters.
- gate10 with --keep-unreachable: component_report_top `<bootstrap>` by class
  lacks java.lang.Class (MAT 5 rows, ours 4).
All other sections of the 26 dumps are equal in both modes.

## P2-19 done (merged shortest paths)
- core/src/query/paths.rs `merge` (on leaks.rs `search_without`), rows in
  merged_paths.rs. `-groupBy`, `-excludes`. A row's second set is "Referenced
  objects" (`RowOf::Merged`, `set_of`). UI: `MergedBar`, `rerun` in store.ts
  (regroup uses it). P2-20/21 can reuse the two-set menu.
- MAT's text page cuts at 500 rows without `-limit`, and its path2gc page
  overflows on DumpSet's node chain.
- Checks: target/p2-19/browser.sh (all 26 tests: `.` under heavy.lock), time.py.

## Merge of parity/b repaired
- diff.py had run a target/release/mnemosyne-cli built before the merge ("no
  query 'find_leaks'"). The merged code was right. diff.py now builds that binary
  first, unless MNEMOSYNE_BIN names another.

## P2-17, P2-18 done (paths to GC roots)
- core/src/query/paths.rs: the search, -excludes, -numberOfPaths. A result's
  rows are `RowOf::Path`; `QueryTable.paths` says how many. links.rs
  `each_reference` names every reference (also "<Java Local>" of a thread).
- P2-19 (merged paths): design/Paths.png lower panel; -excludes parsing is
  `path_options` and `excluded_classes` in registry.rs, presets in
  ui/src/workbench/paths.ts (`PRESETS`, `PathChoices` in RowMenu.tsx).
- MAT's tree text opens the first branch only (diff.py `mat_path_rows`).
- Checks: target/p2-17/diff.sh, all.sh (25 browser tests, heavy.lock), cmp.py
  (single targets against MAT), time.py.

## P2-16 done (immediate dominators)
- `FlagSpec.value`: an argument with a value (`-skip`); the dialog draws a text
  field. A row with two sets: `RowOf::Keepers`, `QueryTable::set_of`,
  `SelectedRows.dominated`, `otherSet` on a page, two groups in RowMenu.
  P2-18's `-excludes` can take a value the same way (run_query_on reads only
  `-skip` so far).
- `D` is a live key; `G` still does nothing (P2-17).
- MAT OQL: `classof(dominatorof(s))` fails on null; filter with `!= null`, and
  compare names in Python, as `'...'` is not a string there.
- Checks: target/p2-16/diff.sh, diffk.sh, all.sh (23 browser tests), time.py.
- The 1 GB cancel browser test is timing dependent: run it with nothing else.

## P2-15 done (show in dominator tree)
- `show_dominator_tree` shares `dominator_tree`'s body in `run_query_on`;
  `Source::top_of` gives its top rows. diff.py's `diff_grouped_top` compares the
  grouped top level of either query.
- `T` is now a live key; `G` and `D` still do nothing (P2-16, P2-17 add them,
  and the keyboard browser test must drop each from "does nothing").
- A new query whose name holds another's is found by the palette too.
- Checks: target/p2-15/diff.sh, diffk.sh (about 10 minutes each), all.sh (all 22
  browser tests, under heavy.lock).

## P2-14 done (dominator tree, grouped)
- registry.rs: `dominator_tree` rows are `Body::Objects` (made when read), groups
  are `RowOf::Dominators`; grouped columns are `GROUPED_TREE_COLUMNS`. Code that
  orders or sums object rows goes by column name.
- P2-15 (`show_dominator_tree`): same query body with another top set in
  `run_query_on` (drop members dominated by a member, largest retained first);
  the UI's T key and menu come from the registry, `isDominators` in
  Histogram.tsx must take the name too.
- UI: a tree with address and class columns draws one "Object" column.
- Checks: target/p2-14/diff.sh, diffk.sh (10 minutes each),
  `flock ../heavy.lock bash target/p2-14/all.sh` (all 21 browser tests; build
  ui, mnemosyne-cli and mnemosyne-web first: `cargo build --release
  --manifest-path tauri/session-ops/Cargo.toml --target-dir tauri/target --bin
  mnemosyne-web`), target/p2-14/time.py (1 GB dump).

## P2-13 done (inspector)
- core/src/query/inspect.rs: `object_info`, rows named object, class, ... value;
  sections open with `--expand`. `QueryRow.subject` is the object a row stands for.
- UI: Inspector.tsx asks beside the running query (`bridge.inspect`). Browser
  tests count host calls with `watchCommands`, which leaves the inspector's out.
- Anything new in the index must survive JSON: floats are saved as bits.
- Checks: target/p2-13/diff.sh (all dumps), `flock ../heavy.lock bash
  target/p2-13/all.sh` (all 20 browser tests), target/p2-13/reopen.sh (every
  dump reopens from its index), target/p2-13/time.sh (1 GB dump).

## P2-12 done (references by class)
- `class_references` in core/src/query/registry.rs: `RowOf::Members` holds a
  row's objects and the row above. No UI code: the menu goes by the `inbound` flag.
- Checks: target/p2-12/diff.sh (all dumps), `flock ../heavy.lock bash
  target/p2-12/all.sh` (all 19 browser tests; `-t "by class, by what"`,
  CLASSES_SCREENSHOT). MAT needs `JAVA_HOME=/usr/lib/jvm/java-21-openjdk`.
- `cargo clippy` of tauri/ reports two old lints in session-ops/src/host.rs; left.

## P2-10, P2-11 done (reference trees by object)
- core/src/query/links.rs: what a row opens to, field names, text, roots.
  `QueryTable::about` gives them to the host; `walks_references` marks the table.
- UI: `table.objects` makes top rows lazy lines (table.ts `objectLines`); the
  References tab is `Tab.other` (store.ts `references`, `swap`).
- P2-12 (by class) can use `links::referenced`; its rows are made, not lazy.
- Browser tests: `flock ../heavy.lock bash target/p2-10/browser.sh .` with HUB,
  HUB_REFERRERS, ARTIFACT, DOMINATORS, BIG, BIG_OBJECTS exported as in
  target/p2-08/all.sh (test 18: `-t "opens to what"`, REFERENCES_SCREENSHOT).

## P2-26 done (object lists on big dumps)
- `QueryTable` has no `rows` field: use `len`, `row`, `rows(range)`, `page`;
  an object list's rows are `Body::Objects` and are made when read. `arrange`,
  `order`, `sums` and `selection` take the snapshot and dominator tree.
- A tree level (P2-10, P2-11) that can hold millions of objects must be
  `Body::Objects` too, not made rows.
- Checks: target/p2-26/evidence.sh (`same.py` needs old-cli, which may be gone).
- `cargo fmt` of tauri/ reports an old difference in tauri/src/logging; left.

## P2-09 done (retained size of histogram rows)
- `calculate_retained` host operation; `calculate` in store.ts; Histogram.tsx has
  "Retained: estimate|exact" and "Calculate shown|N selected".
- The host's histograms have a `retained_size` column `run` has not.
- MAT keeps computed retained sizes in its index folder: ask it for estimates
  on a fresh one (target/p2-08/mat_rows.py does).
- Browser test 17: `-t "retained sizes on request"`, RETAINED_SCREENSHOT. All
  seventeen: `flock ../heavy.lock bash target/p2-08/all.sh`.
- The session tests were broken since P2-07 (they took `histogram` to be the
  first query); fixed here. Run them when session-ops or the registry changes.

## P2-08 done (histogram screen)
- ui/src/workbench/Histogram.tsx (toolbar); `regroup` in store.ts; ResultTable
  takes `share`, `defaultSort`, `unfiltered`. The share column is the UI's own.
- Browser test 16: `-t "histogram groups"`, HISTOGRAM_SCREENSHOT. All sixteen:
  `flock ../heavy.lock bash target/p2-08/all.sh` (build ui and mnemosyne-web first).

## P2-07 done (heap overview)
- The workbench opens on the overview: `tabs[0]` in store.ts, filled by `load`;
  its table is `biggest_objects`, so selection, the menu and the inspector work.
  Browser tests press "Open histogram" first (`openHistogram`).
- diff.py has a "heap overview" section. diff.py and MAT need
  `JAVA_HOME=/usr/lib/jvm/java-21-openjdk` with its bin first on PATH.
- Browser test 15: `-t "opens on the overview"`, OVERVIEW_SCREENSHOT. All
  fifteen: `flock ../heavy.lock bash target/p2-07/all.sh` (build ui and
  mnemosyne-web first).

## P2-06 done (keyboard, copy, open by address)
- ResultTable.tsx has the table keys (`onKey`) and copy; `LETTERS` maps G, D,
  T, R to query names, so registering a query turns its key on. Palette.tsx
  takes an address (`0x…`) and runs list_objects.
- Browser test 14: `-t "from the keyboard"`, KEYBOARD_SCREENSHOT. All
  fourteen: `flock ../heavy.lock bash target/p2-06/all.sh` (build ui and
  mnemosyne-web first). A table filter is a regex: escape `$` in class names.
- P2-27 (todo): non-adjacent selection has no key.

## P2-05 done (palette and argument dialog)
- ui/src/workbench/Palette.tsx has both; they are built from list_queries.
  A run is now a command (the words of `run`); `open` gives a failed run's
  message and `discard` drops its tab. P2-06 adds the `0x` address entry.
- Arguments are only objects and on/off switches, as the registry has (see P2-17).
- Browser test 13: `-t "palette and the argument"`, PALETTE_SCREENSHOT. All
  thirteen: `flock ../heavy.lock bash target/p2-05/all.sh`, from the repo root
  (build ui and mnemosyne-web first).
- `bun run build` was broken since P2-04 (a type error in Workbench.test.tsx);
  fixed here. Run it, as `bun run test` does not check types.

## P2-04 done (history, back and forward)
- store.ts: `history` (runs, newest first), `closed` (results kept of closed
  tabs), `visits`; `reopen(run)` shows a result and runs only if it is gone.
  Toolbar: History component in Workbench.tsx. Menu.tsx is the shared menu.
- Browser test 12: `-t history`, HISTORY_SCREENSHOT. All twelve:
  `flock ../heavy.lock bash target/p2-04/all.sh` (build ui and mnemosyne-web first).
- For the gate: in the dominator tree at 1440 px, "Show 50 more of 9,4.."
  is cut off by the width of the address column (P2-02).

## P2-03 done (row menu)
- ui/src/workbench/RowMenu.tsx; Workbench.tsx fetches the registry once
  (`useQueries`) for it and for "Run a query".
- `open(query, {resultId, rows, subject})` in store.ts: a run on rows always
  gets a new tab, id `query n`, title `List objects String`. P2-04 adds history.
- get_query_selection is still not called by the UI: the object count of a
  selection comes from its cells.
- Browser test 11: `-t "row menu"`, MENU_SCREENSHOT. All eleven:
  `flock ../heavy.lock bash target/p2-03/all.sh` (build ui and mnemosyne-web first).

## P2-02 done (virtual table and tree)
- ui/src/workbench/table.ts holds a result's rows (chunks of 200), sort,
  filters, open tree rows; `linesOf` gives the lines, `loadRows` fetches them.
  ResultTable.tsx draws only the rows in view. Selection is `{key, path, cells}`
  in the tab: P2-03 sends those paths as `from` and to get_query_selection.
- A path is now row ids (`QueryRow.id`), not shown row numbers; SelectedRows
  has no sort or filters.
- The component tests' DOM throws on key events: test Enter in the browser.
- Browser test 10: `-t table`, MAT_DUMP, TABLE_SCREENSHOT. All ten tests:
  `flock ../heavy.lock bash target/p2-02/all.sh` (build ui and mnemosyne-web first).

## P2-01 done (new workbench shell)
- ui/src/workbench: Workbench.tsx (shell), store.ts (tabs, one query at a time,
  selection), ResultTable.tsx, Inspector.tsx (cells of the row; P2-13 fills it),
  query-client.ts.
- Route /workbench, outside the old chrome, which moved from App.tsx to
  router.tsx. P2-04 adds history; P2-05 the palette ("Run a query" is a menu of
  the queries that need no objects).
- New test files go in ui/run-tests-config.ts, or `bun run test` skips them.
- Browser test 9: `-t workbench`, WORKBENCH_SCREENSHOT. All 9 ran with HUB=
  0x00000000F08074C0, BIG=target/p1-01/big-1g.hprof (under flock), ARTIFACT=
  target/p1-47/artifact.json, DOMINATORS="12 of 9515". Server:
  tauri/target/release/mnemosyne-web.

## P2-25 done (query operations for the UI)
- tauri/session-ops/src/queries.rs: list_queries, run_query (`from` = selected
  rows of an earlier result), get_query_rows (path, sort, filters, offset,
  limit), get_query_selection, close_query_result. Rows are addressed by paths
  of row numbers as shown. run_query and get_query_rows need a context.
- The UI bridge calls list, run, rows and close; not get_query_selection yet.
- Browser test 8 needs MNEMOSYNE_CLI. Session tests: `cargo test
  --manifest-path tauri/session-ops/Cargo.toml --features test-fixtures`.
- `cargo clippy` of session-ops itself has 2 old warnings in host.rs.

## Phase 2 specs
- All written (specs/P2-*.md). P2-24 uses P1-12-multiple-heaps.md.
- Sizes: P2-01 is large; if it is too much for one run, split shell and history.
  P2-14 (four groupings) is the large one of the table screens.
- P2-17 to P2-19 need query arguments with values (lists, numbers, choices);
  the registry has only on/off flags. P2-20 needs `-f`, P2-21 is a new query.
- MAT's plain CSV export stops at 500 rows (set `limit`) and keeps only the top
  row of a tree (use `-format=txt`, which overflows on very deep paths).
- MAT needs Java 21 on PATH: /usr/lib/jvm/java-21-openjdk/bin (the default is 17).
- Rows to split or drop: none. Missing rows: none. Questions: none.

## Gate 12 (short, on c72df89, clean build, empty cache, kept MAT answers): GO
- Verified: 25 dumps equal, default and --keep-unreachable (21 reference dumps,
  the two of gate 4, one each of gates 10 and 11; flame graph sizes and policy
  rules are not compared when unreachable objects are kept); big-200m equal in
  every section. Rust 941, session 62, harness tests 14, UI 515, clippy (stable
  and 1.101), fmt and the log redaction tests pass. CI itself was not run. The
  browser and cancel scripts were not run again (no UI, output format or cancel
  loop changed). P1-82 holds. No reviewer subagent was used.
- New dump: JDK 21, serial GC, 12 unloaded classes with their loaders, threads
  that ended, weak, soft and phantom references, proxies, lambdas and method
  handles, 29365 unreachable objects (target/gate12-new/Gate12.java). Equal to
  MAT in every section in both modes.
- Sent back: none. Missing: none.
- Worst: (1) Ctrl-C while dominators are computed took 1.90 s once, over the
  script's 1 s; a kernel disk wait, also with the gate 11 binary (P6-09, Q83);
  (2) with unreachable objects kept, the 1 GB parse peaks at 1410 MB against
  MAT's 1243 (P6-10); (3) a WHERE on @gcRootPath takes minutes (P1-80, phase 6).
- Time and peak memory, Mnemosyne against MAT: 1 GB 10.20, 9.50 and 9.42 s /
  1237 MB against 39.6 s / 1248 MB; 206 MB 1.70 s / 261 MB against 9.4 s /
  996 MB.
- No MAT code or text in the lines added since gate 11. No invented results
  found.
- Tools: target/gate12-log/gate.sh (13 minutes).

## Gate 11 (short, on f44bbe0, clean build, empty cache, kept MAT answers): NO-GO
- Verified: 23 dumps equal, default and --keep-unreachable (20 reference dumps,
  the two of gate 4, the one of gate 10); big-200m equal in every section. Rust
  939, session 62, harness tests 14, UI 515, browser 7/7, clippy (stable and
  1.101), fmt and the log redaction tests pass. CI itself was not run. The
  cancel and progress scripts were not run again (no long loop changed).
- P1-79 and P1-81 hold.
- Sent back: none. Missing: P1-82 (new).
- New dump: JDK 21, parallel GC, no compact strings, gzip, lone surrogates and
  NUL in strings, supplementary letters in classes, fields, enum constants, a
  loader and a thread. Equal to MAT in every section by default; with
  unreachable objects kept, only P1-82 differs.
- Worst: (1) P1-82; (2) 1 GB open leaves little room under 10 s; (3) a WHERE on
  @gcRootPath takes minutes (P1-80, phase 6).
- The same kind of fault: only the root choice for unreachable cycles; every
  command with --keep-unreachable shares it, through `handle_unreachable`.
- Time and peak memory, Mnemosyne against MAT: 1 GB 9.89, 9.63 and 9.61 s /
  1237 MB against 39.3 s / 1237 MB; 206 MB 1.74 s / 261 MB against 9.2 s /
  1179 MB.
- No MAT code or text in the lines added since gate 10. No invented results
  found. No reviewer subagent was used.
- Tools: target/gate11-log/gate.sh and rest.sh (about 40 minutes together).

## Gate 10 (short, on 42099da, clean build, empty cache, kept MAT answers): NO-GO
- Verified: 22 dumps equal, default and --keep-unreachable (20 reference dumps
  and the two of gate 4); big-200m equal. Rust 936, session 62, harness tests
  13, UI 515, clippy (stable and 1.101), fmt and the log redaction tests pass.
  Browser 7/7 with HUB=0x00000000F08074C0, the class DumpSet$Node of this run's
  dump (first run 6/7: the address was the old dumps'). CI itself was not run.
- P1-76, P1-77, P1-78 hold: flame graphs at both ends of --max-frames on four
  dumps and every count over MCP answer under 8 GiB; --full-paths on the
  60000-link chain peaks at 295 MB for 500 rows and 297 MB for 4000.
- Sent back: none. Missing: P1-79 (new).
- New dump: JDK 17, serial GC, names with U+1D518, concurrent collections, a
  held lock (target/gate10-new/Gate10.java). The only differences from MAT are
  the three classes with that letter.
- Worst: (1) P1-79; (2) a WHERE on @gcRootPath takes 49 s on a 54 k object dump
  and 221 s on 206 MB (old behaviour, P1-80, phase 6); (3) object diffs take
  32 s, 40 s with cross-reference (P1-71).
- Time and peak memory, Mnemosyne against MAT: 1 GB 10.53, 9.90 and 9.12 s
  (median 9.9, limit 10: little room) / 1238 MB against 39.2 s / 1237 MB;
  206 MB 1.71 s / 262 MB against 9.0 s / 1103 MB.
- cancel_fine.py stopped at its 900 s limit after 10 of 33 cancels. A copy that
  prints calls ending first (target/gate10-log/cancel_fine2.py) then ran all 33:
  each cancelled within 0.65 s. Likely the script waiting for a reply it had
  already read; not proven (noted in P1-70). The other cancel failures are calls
  that ended before the cancel (P1-70).
- No MAT code or text in the lines added since gate 9. No invented results
  found. No reviewer subagent was used.
- The evidence script ran into the 2 hour limit of one background command; its
  last checks were run again on their own. Run gate.sh and evidence.sh apart.
- Tools: target/gate10-log/gate.sh, evidence.sh, rest.sh.

## Gate 9 (on b0e5aaa, clean build, empty cache): NO-GO
- Verified: 20 dumps equal to a fresh MAT, default and --keep-unreachable;
  big-200m equal in every section. Rust 933, session, UI, Python tests, clippy
  (stable and 1.101), fmt pass. Browser 7/7 with HUB=0x00000000F0807E28 (first
  run 6/7: the address was the old dumps'). CI itself was not run.
- Sent back: P1-76 (above), to built.
- Missing: nothing else found.
- New dump: JDK 21, 300 parked virtual threads, 32-byte object alignment
  (target/gate9-new/Gate9.java). Equal to MAT in every section, both modes.
- Worst: (1) the flame graph abort; (2) analyze with every analysis takes 25 s
  on 1 GB (P1-72); (3) object diffs take 32 s, 48 s with cross-reference
  (P1-71).
- Time and peak memory, Mnemosyne against MAT: 1 GB 9.15 to 9.40 s (four quiet
  runs; 10.0 to 10.4 s while other checks ran) / 1238 MB against 39.4 s /
  1243 MB; 206 MB 1.7 s / 261 MB against 8.9 s / 1064 MB; 20 MB 0.05 s / 20 MB
  against 1.7 s / 309 MB.
- No MAT code or text in the lines added since gate 8. No invented results
  found. The cancel scripts fail only on calls that ended before the cancel
  (P1-70). No reviewer subagent was used.
- Tools: target/gate9-log/gate.sh, evidence.sh, limits.py.

## Gate 8 (on a52da3f, clean build, empty cache)
- Verified: 20 dumps equal to a fresh MAT, default and --keep-unreachable. The
  5 M object dump is now equal in every section. Rust 932, session 62, UI,
  Python tests, clippy (stable and 1.101), fmt and CI pass. Browser 7/7 with
  HUB=0x00000000F0803E00 (the dumps were regenerated). Timings and peaks match
  gate 7. Cancels sent were answered within 1 s (cancel.py rc 1 is P1-70).
- Sent back: no verified row failed its own evidence. Missing: P1-76.
- New dump: JDK 21 generational ZGC, written by the JVM on OutOfMemoryError
  (target/gate8-new/Gate8.java). All equal but the order of two tied groups
  (Q76, P6-07), in both modes.
- Worst: (1) the two aborts above; (2) a request for every section and no
  minimum does not finish in 10 minutes (in P1-76); (3) analyze with every
  analysis takes 24 s on 1 GB (P1-72).
- Time and peak memory, Mnemosyne against MAT: 1 GB 10.3 to 10.6 s / 1238 MB
  against 39 s / 1236 MB; 206 MB 1.7 s / 261 MB against 9.0 s / 1114 MB; 98 MB
  0.1 s / 20 MB against 1.6 s / 297 MB. The 1 GB open was 9.0 to 9.4 s on quiet
  runs at gate 7.
- No MAT code or text in the lines added since gate 7 (server.rs, diff.py). No
  invented results found.
- Tools: target/gate8-log/gate.sh and evidence.sh.

## Gate 7 (on 38bc8d7, clean build, empty cache)
- Verified: 20 dumps equal to a fresh MAT (default 640 section lines, and --keep-unreachable); new JDK 17 dump with 16 byte alignment, a deadlock and pending finalizers (target/gate7-new/Gate7.java) equal in both modes. Rust, session, UI, Python tests, clippy (stable and 1.101), fmt and CI pass. Browser 7/7 (HUB is now 0x00000000F0407CB8). Progress, tmpfiles, gc-path, flame graph, OQL, diff and leaks timings hold; cold open of 1 GB 9.0 to 9.4 s over 6 quiet runs (10.2 to 10.4 s in the first 2). Cancels sent were answered within 1 s.
- Sent back: P1-64. Missing: nothing else. cancel.py cases that end before the cancel are P1-70.
- Worst: (1) a large MCP limit aborts the server; (2) so diff.py cannot finish the 5 M object dump; (3) analyze with every analysis takes 24 s on 1 GB (P1-72).
- Time and peak memory, Mnemosyne against MAT: 1 GB 9.2 s / 1237 MB against 39 s / 1244 MB; 206 MB 1.7 s / 261 MB against 8.9 s / 1184 MB; 72 MB 0.1 s / 78 MB against 1.7 s / 313 MB.
- No MAT code or text in the lines added since gate 6. No invented results found.
- 206 MB / 5 M object dump without those two sections: all 32 other sections equal to MAT.
- MAT needs Java 21 and a run's PATH may give 17: `PATH=/usr/lib/jvm/java-21-openjdk/bin:$PATH` for diff.py.

## Before that
- P1-79 verified: names with letters outside the basic plane are read right, and class and field names outside ASCII work in queries.
- P1-81 (new) verified: `FROM "*String*"` answered 0 objects; now a `*` may stand in any place. New diff.py section "star patterns".
- Proof: target/p179/full.sh runs both diff.py modes (23 dumps), the Rust and session suites and both Clippys side by side in 6 minutes (Rust 939). 1 GB `leaks --refresh`: 10.1 s, 9.5 s with the binary before, one run each; gate 10 saw 9.1 to 10.5 s for that dump. No UI or desktop code changed.
- The Rust suite took over 7 minutes for one test (344 s at gate 10): the test-only `insert_object` listed every row on each append. Fixed; now about 20 s.
- Owner's note "try again" applied and removed: no row was blocked, and the finding of gate 10 is fixed (this also answers Q81).
- For the gate: diff.py translates MAT's names only when a dump has such letters (`split_names`); look at that code first. star.py in target/p179 runs the new section alone in seconds.

## Before that
- P1-76 verified after gate 9: a flame graph holds at most 100000 frames for every root (Q79), and a small `--max-frames` no longer takes 52 s with 40000 classes. The dominator root aborted too, on target/gate4-new/gate4-longchain.hprof (22 MB): use that dump and target/p176b/many.hprof (40000 classes, Many.java) in every check of limits. Proof: target/p176b/, 20 dumps in both modes, Rust, session and UI suites, clippy (stable and 1.101), fmt. target/p176b/full.sh takes 13 minutes, so run it in the background.
- Owner's note "try again" applied: no row was blocked, and the finding of gate 9 is fixed.

## Before that
- P1-76 verified: no count or threshold a caller gives makes a list longer than 100000 entries (Q77), and `leaks --min-severity low` no longer aborts on the 1 GB dump. Proof: target/p176/ (ceil.py, wf.py, full.sh with the gate 8 dump, both modes, big-200m), Rust 933, clippy (stable and 1.101), fmt, UI 597. New row P6-08 (slow object diff and workflow steps). cargo needs the real HOME: set a fresh HOME only after building.

## Before that
- P1-64 verified again after gate 7: an MCP reply holds at most 100000 rows (Q75), and diff.py pages. The whole diff.py run of the 5 M object dump ends with every section equal (target/p1-64/big.log; about 30 minutes with new MAT queries, Python up to 5.3 GB of 9 GB, so run that dump alone, not with --jobs). Rust 932, clippy (stable), fmt, Python tests, 20 dumps in both modes. No UI or desktop code changed.

## Before that
- P1-69 verified: a cancel late in a class diff of the 1 GB dump is answered within 0.49 s over 33 tries (was 1.61 s). The parser's unreachable-object step now checks for a cancel. Proof: target/p1-69/ (cancel_fine.log, full.sh both modes, progress.log), Rust 932, clippy, fmt. No output or UI changed. P1-44 is a UI row: it needs a screenshot and a browser test.

## Before that
- P1-68 verified, narrowed to class diffs: 27.8 s to 8.9 s on the 1 GB dump against itself, peak 2852 MB to 2189 MB, same bytes. Both dumps are read at once (`operation::both`), without dominator trees. Proof: target/p1-68/ (before.log, after.log, pairs.log, errors.log, full.sh both modes), Rust 932, clippy, fmt, progress.py. No output or UI changed.
- Object diffs (32 s, 41 s with cross-reference) are new row P1-71 (Q74). P1-69: a cancel 5 to 6 s into a class diff can take 1.6 s.

## Before that
- P1-67 verified: `SELECT OBJECTS value` over every String of the 1 GB dump takes 7.0 s over MCP (was 12.8 s). MCP `query_heap` builds the dominator tree only for queries that read it. Same bytes. Proof: target/p1-67/ (same.log, full.sh both modes), Rust 932, session 18, clippy, fmt. No output or UI changed.
- scripts/parity/cancel.py on the 1 GB dump now has stale cases: analyze_heap, flame graph and `FROM "*"` calls end before the cancel is sent (they got faster in P1-62 to P1-66), and the script did not finish in 10 minutes. Not fixed here.

## Before that
- P1-66 verified, narrowed to flame graphs: 9.0/8.6/9.1 s on the 1 GB dump (were 14.5/11.6/13.2), same bytes. CLI and MCP now load only the graph and dominator tree (`load_graph_and_dominator`). Proof: target/p1-66/ (flame.py, full.sh), Rust 931, clippy, fmt, progress.py. No output or UI changed.
- New rows P1-68 (diffs take 27 to 44 s: two parses one after the other, then 10 s of analysis) and P1-69 (late cancel of a class diff).

## Before that
- P1-65 verified: going back to Home no longer opens the command-line dump again (`takeStartupHeapFile` asks the host once per page load; a reload still opens it). Proof: target/p1-65/ (browser.sh 7 pass, before.log fails, home.png), UI 515, tsc. No Rust or output changed, so the Rust suite was not run.

## Before that
- P1-64 verified: MCP `query_heap` sends 100 rows (`limit`), the desktop console 1000 with a note; `total_matched` counts all; CLI unchanged (Q73). Proof: target/p1-64/ (full.sh both modes, browser.sh 7 pass, console.png, mcp.py), Rust 931, session 18, UI 515, clippy, tsc. session-ops clippy has 2 errors on lines this row did not touch (host.rs:579, :870).
- The large-dump browser test failed because the 1 GB read is now shorter than its polls; it records the bar inside the page instead, same assertions.
- New row P1-67: `SELECT OBJECTS` over every String of the 1 GB dump takes 12 s.

## Before that
- P1-63 verified: class and object diffs, flame graphs and the first inbounds question report progress after the parse. Same bytes and times as before. Proof: target/p1-63/ (progress.log, same.py, full.sh), Rust 929, clippy (stable), fmt. No output or UI changed. scripts/parity/progress.py had an out-of-date expectation for `gc-path --by-class` since P1-62 (it counts objects now), corrected.
- New row P1-66: diffs and flame graphs of the 1 GB dump take 12 to 44 s, and a late cancel of a class diff can take over 1 s (both as before).

## Before that
- P1-62 verified: GC root path searches on the 1 GB dump take 6.1 to 7.4 s (were 30 to 175 s), peak 1102 MB (was 3809). One search over object numbers serves every target; the CLI `--snapshot` path uses it too. Proof: target/p1-62/ (time.py, mcp.py, same.py, full.sh, cancel.py), Rust 929, clippy (stable), fmt. No output or UI changed. The find_gc_path cancel delays in scripts/parity/cancel.py are earlier now.

## Before that
- P1-61 verified: a failed analyzer enrichment closes the workspace and says no heap is open (`closeLostHeap` in workspace-actions.ts). Proof: target/p1-61/browser.sh (6 pass, the new test failed before), enrich.png, UI 515, tsc. No Rust or output changed, so the Rust suite was not run.
- New row P1-65: mnemosyne-web opens the command-line dump again on every visit to Home.

## Before that
- P1-60 verified: first `snapshot save` of the 1 GB dump takes 9.2 to 9.7 s (was 10.6 to 11.3). References are numbered on every core, the dump is hashed while the index is written, instance sizes are looked up by class place. Proof: target/p1-60/ (open.sh, same.py, full.sh), tmpfiles.py, Rust 928, clippy (stable), fmt. No output or UI changed.

## Before that
- P1-59 verified: CLI `query` makes rows in batches on every core (`answer_query`, `Rows::write`) instead of holding them all; same bytes out. New row P1-64 (MCP and desktop still hold every row, Q72). Proof: target/p1-59/full.sh, target/p1-59/same.py, progress.py on big-200m, Rust 927, clippy, fmt. UI not touched.

## Before that
- P1-58 verified: queries, `analyze` and path searches report progress (CLI, MCP, server, desktop). A long loop uses `operation::walk` or `Progress`; loops inside one are silent, and so is anything under `operation::quiet()`. New row P1-63 (diffs, flame graphs, inbounds). Proof: `scripts/parity/progress.py` on target/p1-01/big-200m.hprof (needs both release binaries), target/p1-58/full.sh, target/p1-48/browser.sh, Rust 926, session 62, clippy (stable), fmt.

## Before that
- P1-57 verified: the other long operations stop on cancel within 1 s (MCP, desktop, server). New row P1-62 (path searches take 30 to 223 s on the 1 GB dump). A long loop that fills something kept (the inbound arrays) must check `stop_asked()` before storing it. Proof: `scripts/parity/cancel.py DUMP --others` on the 1 GB dump (about 12 minutes; object ids and delays are for that dump), target/p1-57/same.py (old and new binary), target/p1-57/full.sh.

## Before that
- P1-48 verified: `inspect` and the desktop reference lists hold the first 100 with a total; `inspect --all-references` gives all (Q71). The harness passes that flag and also checks the cut lists. Proof: target/p1-48/full.sh, target/p1-48/browser.sh (five browser tests, builds what it needs), Rust 924, fmt, clippy, UI tests, tsc.
- `cargo clippy --manifest-path tauri/session-ops/Cargo.toml` (1.91) fails on an old `useless_conversion` at host.rs `after_path` (line 567 before this row); left as it is.

## Before that
- P1-56 verified: a failed or cancelled open after a host heap closes it in the UI and says so (`analyzeDesktopHeapSource`). New row P1-61 (enrichment). Browser suite now has four tests: target/p1-56/all.sh (needs the release and debug `mnemosyne-web`). Test 3 is timing-sensitive when the dump is in the page cache.
- Also removed a `SHALLOW` timing print that P1-55 left in the parser (own commit). Rust 924, clippy (stable), fmt, UI tests, tsc pass.

## Before that
- P1-55 verified: the parse sets shallow sizes by object number. `snapshot save` of the 1 GB dump still takes 11.2 s: new row P1-60. To time a full parse use `snapshot save` with a fresh HOME and XDG_CACHE_HOME (`parse` only reads the overview). Proof: target/p1-55/full.sh (20 dumps, both modes), Rust 924, clippy (stable), fmt. No output or UI changed.

## Before that
- P1-54 verified, narrowed (Q70): full-heap OQL with ids, classes or `@gcRootPath` answers in under 10 s on the 1 GB dump. P1-59 (`@toString`, four columns) is new. `GcRootPathIndex` works by object number. `query` alone takes no `UNION`: test that through `run <dump> list_objects "…;"`.
- P1-55 is next.

## Before that
- P1-53 verified: an index writer locks its `.tmp`; the next save deletes the ones it can lock (`remove_dead_writes`, snapshot/mod.rs). Proof: `scripts/parity/tmpfiles.py target/p1-01/big-1g.hprof <small>`, target/p1-53/full.sh, Rust 924, clippy (stable), fmt. No output or UI changed.

## Before that
- P1-52 verified, narrowed to the analyses of `analyze` and of a UI open (Q69); P1-57 (other long operations) and P1-58 (progress) are new. A long walk goes through `operation::until_stopped`; an async caller that can cancel uses `cancellable_future`. Proof: `scripts/parity/cancel.py` on the 1 GB dump (about 6 minutes), target/p1-52/full.sh, Rust 923, session 62, clippy (stable), harness, UI.
- `analyze` with every section takes 23 s on the 1 GB dump from the cache (over 10 s; 23.0 before this row).

## Before that
- P1-47 verified: the UI already showed progress and cancelled; a cancel now reads "Cancelled." (`formatHostError`; `invokeOrThrow` keeps the code) and draws no bar. Third browser test needs BIG (1 GB) and BIG_OBJECTS=27,027,185; run all three with target/p1-47/all.sh.
- P1-56 is new.

## Before that
- P1-46 and P1-51 verified: MCP takes `_meta.progressToken` and `notifications/cancelled` (Q68, docs/api.md). stdin is read on its own thread; each tool runs in `cancellable` on a blocking thread. `NoopOperationObserver` now follows the thread's observer, so unobserved parses report and stop. `build_dominator_tree` never cancels (callers cannot take it): use the controlled one to stop. Proof: `scripts/parity/cancel.py` on the 1 GB dump (server and MCP, about 4 minutes; build both release binaries first).
- A new long loop needs `stop_asked()` or `observer.is_cancelled()`, at most 1 s apart. Something saved to disk after such a loop must check too (`persist_session`).
- P1-55 is new (parse speed). P1-52 covers analyses.
- Full proof: target/p1-46/full.sh.

## Before that
- P1-43 verified: `run histogram -by_superclass|-by_class_loader|-by_package` (Q66), tree rows in `RowOf::Group` (registry.rs). diff.py "grouped histograms". 20 dumps equal in both modes (target/p1-43/full.sh), Rust 921, clippy (stable), fmt, harness tests. No UI or existing output changed, so no UI suite.
- P1-45 is next and is large (cancel inside every query): split it first, HARD. P1-41 and P1-42 still wait for a query that needs them.
- diff.py runs dumps in threads: keep per-dump state out of module globals (`LAST`).

## Before that
- P1-39 verified: `QueryTable::selection` (count, description, OQL) behind `run --row` and MCP `row`. diff.py `selection_faults`. 20 dumps equal in both modes, Rust 921, session 62, clippy (stable), fmt, harness, UI pass. Proof: target/p1-39/.
- In our OQL `@objectAddress` is a string ("0x…"), so `= <number>` matches nothing; `@objectId = <number>` works. Belongs to P5-02.
- P1-41 and P1-42 say "build with the first query that needs it": if none does yet, P1-43 is the next row with something to compare.

## Before that
- P1-37 verified: `show_retained_set`, set flag `-retained`, `histogram -min_retained_size` (MAT's approximate retained size). diff.py "minimum retained sizes" asks MAT through a report with `derived_data_column`. Proof: target/p1-37-full.log and -keep.log.
- P1-39 is next.

## Before that
- P1-36 verified: `analyze` with every analysis on the 1 GB dump peaks at 1.7 GB (was 5.7). Walks over all objects keep the top N with `analysis::smallest` and work by object number; value reads release the dump's mapped pages every 256 MB. Do not collect one record per object. Proof in target/p1-36/.
- P1-37 is next (retained set query).

## Before that
- P1-18 verified: `map`, `fix`, `ci-check` and the artifact dominator page give no made-up places (`FixResponse.not_available`; Q38, Q65). Proof in target/p1-18/. P1-50 is new (workflow fix step).
- `fix` uses the severity of `leaks` (High): the small test fixtures' suspects are Low, so tests name them with `--leak-id`.
- Browser test now has two tests; the second needs ARTIFACT and DOMINATORS (see the file header). OBJECTS is `54,059` for generated-compressed.
- P1-36 is next: memory of the value analyses on the 1 GB dump (HARD).

## Before that
- P1-49 verified: a cache found by content reads values from the file that was opened (`read_from` in snapshot/mod.rs); without a readable dump `analyze` omits the value sections and says "not available". diff.py section "cache of a removed copy". Proof run: target/p1-49/full.log and full-keep.log, list target/p1-17/dumps.txt.

## Before that
- P1-17 verified: each `analyze` section once, control characters escaped (`report::escape_controls`), thread column "Dominated Objects". diff.py section "analyze text"; dumps.py now also makes text-values.hprof (20 dumps in all, list in target/p1-17/dumps.txt, run with target/p1-17/full.sh).
- P1-49 is new and next: a silent wrong answer (0 strings) from a cache whose dump copy is gone. Use --refresh until then when a dump was copied.

## Before that
- P1-16 verified: `Snapshot::outbounds`/`inbounds` are MAT's (class first, each once, no missing addresses); inbound arrays are built on first use in `object_table.rs` (Q64). Field names on both directions are not done. P1-48 is new (a class object's inbound list is huge). diff.py section "inbounds and outbounds".
- Harness tests: `python3 scripts/tests/test_parity_diff.py`. Both diff.py modes with `--jobs 3` took under 30 minutes, one after the other.

## Before that
- P1-15 verified: `query` results with `@gcRootPath` are cut to a usable size (`PATH_END_OBJECTS`, `PATH_RESULT_BYTES` in query/executor.rs; `--full-paths`, Q63). The harness reads a cut path's length from its marker. UI 513, session 62, Rust 915, clippy (stable), fmt, harness tests pass.
- P1-16 is next. It changes what inbounds and outbounds give; HARD (new inbound arrays): read its spec and P1-01-02-index.md first.
- Both full diff.py modes, one after the other with `--jobs 3`, ran in under 20 minutes.

## Before that
- P1-14 verified: a `class_pattern` retained_size rule over several classes is the retained set of their instances, equal to MAT. `evaluate_with_graph` takes the graph; `evaluate` still works without one (then "not available"). diff.py `PATTERNS`.
- A background command that ends with `&` inside braces can lose its exit status: use run_in_background for long diff runs.
- P1-15 is next.

## Before that
- P1-13 verified, narrowed to CLI parse progress and Ctrl-C (Q62); rest is P1-45 (queries), P1-46 (MCP), P1-47 (UI). A stage reports through `operation::report`/`report_step`; `observe_process` sees every operation. Proof: `scripts/parity/progress.py DUMP`.
- The browser test is flaky (about half the runs, also without P1-13): `inspect_object failed TypeError: network error`. Run it again; noted on P1-44.

## Before that
- P1-12 verified: heaps are told apart by `hprof/heaps.rs` (`HeapCounter`), used by the parser, the overview and the value scan; `ParseOptions.heap_number`, else `--heap-number` / `MNEMOSYNE_HEAP_NUMBER` (Q61). Add `..Default::default()` to a new `ParseOptions`.
- `diff.py --heap N` compares heap N; dumps.py now also makes two-heaps.hprof. The full proof list (target/p1-05/dumps.txt) stays the 18.
- P1-13 is next. It will likely need splitting.

## Before that
- P1-11 verified: `.hprof.gz` opens everywhere (`core/src/hprof/gzip.rs`, Q60). Read a dump only through `DumpReader::open`; `values.rs` unpacks for random access.
- diff.py now takes `.gz` dumps (MAT gets the same file). Gzipped copies of the 18: target/p1-11/all; the full run of plain and gzipped, both modes, is target/p1-11/full.sh, about 35 minutes.
- tauri `cargo metadata --offline --locked` fails on a missing platform crate; add new crates to tauri/Cargo.lock by hand, then `cargo check --offline --locked` confirms it.
- P1-12 is next.

## Before that
- P1-10 verified: `mnemosyne-web <dump>` (tauri/session-ops/src/bin) serves ui/dist and the desktop commands on 127.0.0.1 (Q59). The commands moved to session-ops/src/host.rs; tauri/src/commands.rs are wrappers, dispatch.rs is by name. A new command needs a wrapper, a dispatch arm and the handler list in main.rs.
- Browser test (needed by every UI row): build ui and the binary, then in ui/ `DUMP=… OBJECTS=54,059 MNEMOSYNE_WEB=../tauri/target/debug/mnemosyne-web bun run test:browser`. System Chrome. Do not leave promises dangling in it: a failure then skips the cleanup and the server stays.
- P1-44 is new (two faults in the heap explorer). P1-11 is next.

## Before that
- P1-09 verified: `--sort`, `--filter` and totals on named queries (`Arrange` in registry.rs), MCP the same. 18 dumps equal in both modes, Rust 910, clippy (stable and 1.101), fmt, harness tests, UI pass.
- Histogram grouping is the new row P1-43 (Q58).
- MAT headless keeps only the last `-filter`: join several with commas. Its text filter is a case-sensitive search, not a whole match.
- A full run of both modes with `--jobs 3` each finished inside a 90-minute limit while asking MAT the new questions; its answers are cached now.
- P1-10 (local server) is next.

## Before that
- P1-08 verified: query columns have a name, type and total flag (`registry.rs`); `QueryTable::page` cuts rows and sums the rest; `expand` opens tree levels; `dominator_tree` has `retained_share`. 18 dumps equal in both modes, Rust, clippy (stable), fmt, harness tests, UI, tauri check pass. Clippy 1.101 was not run.
- Text, property and composite results are P1-42 (Q57), to build with the first query that gives one.
- P1-09 next: sort and filter go on `QueryTable` before `page`, using `Column.kind`; totals of all rows next to `more_totals`.
- `our_rows` in diff.py takes `expand`, `offset` and `limit`. MAT's answers are under target/parity-mat/.

## Before that
- P1-07 verified: every query has a category and an MCP tool `run_<name>` made from `QUERIES` (Q56); presets are P1-41. diff.py `our_rows` runs `run` and the MCP tool and requires equal rows. 18 dumps equal in both modes, Rust, clippy (stable and 1.101), fmt pass. No UI or output-format change, so no UI suite.
- A new query goes in `QUERIES` and the `Rows` trait; its CLI help and MCP tool follow by themselves. Read it in diff.py through `our_rows`.
- P1-08 is next: it adds the tree and column types (dominator children, percentage, paging; MCP has only `limit` now).

## Before that
- P1-40 verified: `run <dump> dominator_tree` (top level) equals MAT on 18 dumps in both modes; `run --help` lists the queries from `QUERIES`. Rust 909, clippy (stable and 1.101), fmt, harness tests pass.
- P1-07 now means: categories and presets, MCP tools, --json schema. A row's children and the percentage column wait for P1-08.
- Full proof for a query: both diff.py modes side by side with `--jobs 3` on the list in target/p1-05/dumps.txt, about 10 minutes.

## Before that
- P1-06 and P1-38 verified: `core/src/query/registry.rs` holds the named queries (`histogram`, `list_objects`), `ObjectSet` and the flags; CLI `run <dump> [--row N] <query> …` (Q54). New harness section "object sets": 18 dumps equal in both modes (450 and 378 sections). Rust 909, clippy (stable and 1.101), fmt pass. No existing output changed, so no UI suite.
- A new query goes in `QUERIES` and the `Rows` trait there; add its command to `diff_object_sets` in diff.py.
- P1-07 now means the rest: dominator_tree, generated help, MCP tools, --json schema. P1-37 (retained set) can follow it; P1-39 is new (a row's origin and OQL text).

## Before that
- P1-04 verified: dominated objects are listed largest first (cache schema 6). The harness section "objects immediately dominated" checks the members and the order through `inspect`. 18 dumps equal in both modes, reopen equal, Rust, session, harness, UI, clippy (stable and 1.101) and fmt pass.
- New row P1-37 (retained set of a set, Q53): after P1-07.
- P1-06 has no surface of its own until P1-07 exists: if its proof needs a command, build the first part of P1-07 before it.

## Before that
- P1-03 verified: values come from the dump when asked (`core/src/hprof/values.rs`); `--retain-field-data` and the desktop's second parse are gone (Q52). 18 dumps equal in both modes, outputs unchanged, Rust 906, session 55, clippy (stable and 1.101), fmt pass. UI suite passed before the last core edits, which change no output.
- A test that adds objects by hand keeps their values by address (`ObjectTable::held`); a graph with no dump at all counts as readable.
- New row P1-36: the value analyses take 5.7 GB on the 1 GB dump. No phase 1 row depends on it.
- The margin on plain `analyze` is small (1202 MB, MAT 1253): measure with target/p1-01/peak.py (HOME=$PWD/target/p1-01/home) after anything that touches the analyses or the object columns.
- Do not call `objects()` or `row` to walk all objects where numbers will do: they read every spilled column back. Use `class_of`, `shallow_size`, `outgoing_numbers`.
- Full proof: `TMPDIR=$PWD/target/p1-01/tmp bash target/p1-01/proof.sh`, then cache.sh and `python3 -I ../canoncache.py` in cache-out; about 12 minutes. Put the binary of HEAD in target/p1-01/mnemosyne-before first (a worktree build takes a minute).
- tauri/ type check: set SYSTEM_DEPS_{JAVASCRIPTCOREGTK,WEBKIT2GTK}_4_1_NO_PKG_CONFIG=1 and _LIB=<name>, `cargo check`, then `git checkout tauri/gen`.
- /tmp holds 3 GB of 4.9, some from old harness runs outside the repo.

## P1-32
- P1-32 verified: the dominator computation uses three arrays fewer. 1 GB dump peak 2027 to 1717 MB for leaks, 1764 MB for analyze (MAT 1253), time the same.
- Next, P1-01, about 460-510 MB above MAT. Peak is inside the dominator step, which starts at 808 MB of parsed graph. Largest thing left: class numbers, shallow sizes, kinds and lengths (378 MB) are not read by Lengauer-Tarjan; writing them to a file and mapping it before that step is layout B (Q39). `Column::Mapped` exists; untouched mapped pages cost nothing. The retained-size pass reads shallow sizes, but after the peak.
- After that the parse sets the peak: `link_thread_locals`/`number_references` 1336 MB (references as u64 addresses next to the numbered ones), `handle_unreachable` 1362 MB (`remove_all` work arrays).
- Probe: a `probe(label)` in core/src/lib.rs that prints VmRSS and VmHWM and writes 5 to /proc/self/clear_refs gives the peak per step (not committed). target/p1-01/peak.py gives the peak of any command.

## Before that
- P1-31 verified: the dominator step walks the graph's own references (`Snapshot::outgoing_slot`), shares the address array, holds children as numbers. Cache schema 4.
- Reopen takes 11 s for `analyze` on the 1 GB dump (target 2 s): that is the analyses, not the index load. Not looked at.
- Probe: print VmRSS and VmHWM from /proc/self/status at each step (target/p1-01/probe.py, probe2.py; probe2 needs updating for the new dominator.rs). target/p1-01/peak.py gives the peak of any command.
- `analyze` with --strings --collections and the rest on, 1 GB dump: 5.2 GB and 39 s from the cache (before P1-31). Those analyses have no row for their memory yet; look when P1-01 is done.
- Time: `analyze` 24 s and `leaks` 18 s on the 1 GB dump (over 10 s; MAT's parse takes 37 s).
- target/p1-01/mnemosyne-before is now the binary from before P1-32. Outputs of the big dumps: target/p1-01/big31.
- tauri/session-ops has test code that `rustfmt --check` on the file would change (there before this run).

## P1-29
- Fresh parse of the 1 GB dump went from 3624 to 2695 MB.

## Before P1-29
- P1-02 verified: the parse cache is a mapped binary index (`core/src/snapshot/index.rs`, `column.rs`). 5 M object dump from the cache: `analyze` 3.2 to 2.0 s, 993 to 466 MB.
- The 1 GB dump is target/p1-01/big-1g.hprof. The index maps `Column`s, so layout B can write each as it is made. The u64 columns (ids, class_ids, sizes, kinds, starts, children) are why the index is twice the dump.
- tauri/Cargo.lock: add new crates by hand; `cargo --offline` without `--locked` also downgrades others.

## Before that
- P1-28 verified: grouped retained sizes walk object numbers. 5 M object dump: `analyze` 15.3 to 5.4 s, from the cache 13.1 to 3.2 s.
- Peak memory there, probed by stage: 703 MB when building, in the dominator step (345 MB of parsed graph, plus `Edges`, a second copy of the references with 8-byte starts, plus the arrays of `immediate_dominators_of`). From the cache 993 MB, while the JSON is read: that is P1-02.
- So for the rest of P1-01: shrink the dominator step (the binary index of P1-02 is done).
- P1-27: references are 4-byte object numbers once the parser has every object (`ObjectTable::number_references`; `Snapshot::number_of`, `outgoing_numbers`). Dominator and reachability use them. 5 M object dump: `analyze` 18.4 to 15.4 s, `leaks` 8.7 to 5.6 s, peak only 748 to 734 MB.
- For the rest of P1-01: columns are all in memory (layout B writes them out, Q39); references are first collected as u64 addresses, then numbered; `class_ids` and the two span columns can shrink; there are no inbound arrays yet.
- Full proof: target/p1-01/proof.sh, then cache.sh and `python3 -I ../canoncache.py` in cache-out; the old binary is target/p1-01/mnemosyne-before (copy it before changing code).
- The parse cache of another build is not read, so alternate old and new binaries with care when timing a reopen.

- P1-26 verified: objects are columns by object number (`core/src/hprof/object_table.rs`), in address order. 5 M object dump: building 1273 to 748 MB, from the cache 2058 to 901 MB, both faster.
- P1-05 verified: `ObjectGraph` fields and reading methods are private to core; CLI, desktop and tests use `Snapshot` (Q40). 18 dumps equal in both modes, outputs unchanged, Rust 899, session 58, UI, clippy (stable and 1.101) and fmt pass.
- `ObjectId` is an address, behind `core/src/snapshot/api.rs`. Core code outside hprof/ can still reach the fields, so search before changing them; graph/metrics.rs handle_unreachable is part of the parse and does.
- Tests build graphs with `insert_object`, `insert_class`, `insert_gc_root` (feature `test-fixtures`).
- `cargo fmt --all` on the tauri manifest rewrites tauri/src/logging/log_redact.rs; revert that file.

## Earlier
- P1-21 to P1-24 verified: OQL, diffs, dominators, metrics, GC paths, flame graphs and workflows read through `Snapshot`; object diff and gc-path are stable between runs.
- Before and after output checks: target/p1-05, p1-21, p1-22 each have `capture.sh BIN OUTDIR`; p1-22/canon.py compares (p1-21 with `diff -r`). The 18 dump names are in target/p1-05/dumps.txt.
- Both diff.py modes side by side with `--jobs 3` take under 10 minutes.
- P1-05 is split: P1-20, P1-21, P1-22, P1-05. Add `Snapshot` methods only when a row calls them.
- P1-01 decided (Q39): index arrays are written to disk as made. It is split; P1-19 (dominator tree as arrays) is verified: 4540 to 3764 MB on a 5 M object dump.
- Measuring tool and dump makers: target/p1-01/proto.rs (`rustc -O`, `proto DUMP a|b`) and Big.java (`java Big OUT.hprof 2700000` for 1 GB, 500000 for 206 MB). Not committed.
- P1-07 also needs splitting when its turn comes; P1-10 may.
- The design folder (docs/parity/design/README.md) is there now, so phase 2 UI rows are not blocked.
- A full diff of the 206 MB dump takes about 20 minutes; set TMPDIR inside target/, /tmp has about 2 GB free. Old /tmp/parity-* folders are left by cut-off harness runs (one by this session) and fill it.
- `grep` here skips files that hold NUL bytes: use `command grep -a` on analyze output.

## Gate 6
- On b112466, clean build, empty cache, fresh MAT: 18 dumps equal (432 sections; 360 with --keep-unreachable). Rust 899, session 58, harness 13/13, UI 513, clippy (stable and 1.101), fmt pass.
- New JDK 21 dump (Shenandoah, hidden classes, proxies, child loader, parked threads; target/gate6-new/Gate6.java): all sections equal, default and --keep-unreachable.
- No MAT code or text found in the branch's added lines.
- Time and peak memory, 522 MB dump: 1.7 s / 523 MB, MAT 3.1 s / 249 MB (memory is P1-01). New dump 0.1 s / 59 MB, MAT 2.9 s / 284 MB.
- Smaller findings are P1-18.

## Gate 6 session
- P0-44 fixed and verified: `analyze` text and Markdown say "Showing 12 of N top-level objects.", TOON has `total_top_level_objects`. The harness checks all three against MAT's dominator tree.
- 18 reference dumps and the gate 6 dump equal, default and --keep-unreachable (456 and 380 sections). Rust 900, session 58, harness tests, UI, clippy (stable) and fmt pass. Clippy 1.101 was not run.
- Both diff.py modes can run at the same time with `--jobs 3` each, next to the Rust tests: 7 minutes in all this time.
- Run the UI suite on its own: next to a diff.py run, QueryConsolePanel tests pass their 5 s limit and the batch fails. Alone it takes 21 s.
- The drop and gate5 dumps for extra checks are in target/gate5-new.

## Notes from gate 4
- Gate 4 on b9e865f, clean build, empty cache, fresh MAT: 18 dumps equal (342 sections; 270 with --keep-unreachable). Rust 895, harness 12/12, UI, clippy (stable and 1.101), fmt pass. Session 57 of 58.
- New JDK 21 dump (Parallel GC, no compressed class pointers, virtual threads, Unicode class names, 400-link list): 2 field values differ (P0-51), all else equal. Source: target/gate4-new/Gate4.java; the 60000-link dump for P0-50 is target/gate4-new/gate4-longchain.hprof.
- MAT's own parse crashed on the 4000 and 60000 link variants (stack overflow in its text output), so chain dumps cannot be compared at length.
- Time and peak memory: 522 MB dump 1.1 s / 522 MB, MAT 1.7 s / 228 MB (memory is P1-01). New dump 0.2 s / 83 MB, MAT 1.8 s / 286 MB.
- No MAT package names in the product code.
- A change to any output must run `cargo test --manifest-path tauri/Cargo.toml --locked -p mnemosyne-desktop-session --features test-fixtures`: the workspace tests skip it.
- A full --fresh-mat run of both modes takes about 50 minutes.
- Gate tools are in target/gate4-log/gate.sh (not committed) and target/gate-new/measure.py.
- To run CI's Clippy here: `RUSTUP_HOME=$PWD/target/rustup-ci cargo +1.101 clippy --workspace --all-targets --keep-going -- -D warnings` with its own CARGO_TARGET_DIR. Installing it also self-updated ~/.cargo/bin/rustup to 1.29.4; add `--no-self-update` next time.
- DumpSet.java changed, so delete target/parity-dumps/generated-* and classes if they are older than it.
- `ObjectGraph.reference_size` holds 4 under compressed oops.
- tauri/ can be type-checked here: set SYSTEM_DEPS_{JAVASCRIPTCOREGTK,WEBKIT2GTK}_4_1_NO_PKG_CONFIG=1 and _LIB=<name>, then `cargo check`; then `git checkout tauri/gen` and delete gen/schemas/linux-schema.json.
- `analyze` and `leaks` with --refresh take 0.2 s on generated-garbage. There is no /usr/bin/time here.
- /tmp is a 4.9 GB memory disk and MAT writes there: do not save `SELECT @gcRootPath FROM "*"` of a generated dump (3.2 GB, P1-15). gdb cannot attach to a running process (ptrace_scope).

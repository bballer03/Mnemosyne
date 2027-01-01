# Changelog

All notable changes to Mnemosyne will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- Queries `component_report` (what a set of objects keeps alive and whether it
  wastes it) and `component_report_top` (the same for each large class loader),
  with their MCP tools. The collection and array sections are not available yet.
- Queries `heap_dump_overview` (what the dump is) and `biggest_objects` (the few
  objects that retain the most, and the remainder), with their MCP tools, and an
  overview screen in the new workbench. Saved indexes are rebuilt once.
- Local server mode, `mnemosyne-web <dump> [--port N] [--ui DIR]` (in
  `tauri/session-ops`): the built UI in a browser, running the desktop app's
  commands on that dump. Listens on 127.0.0.1 only and needs the token in the
  printed URL.
- Named query results can be sorted and filtered by column (`run --sort`,
  `--filter`; MCP `sort`, `filter`) and end with their totals.
- MCP tools `run_histogram`, `run_list_objects` and `run_dominator_tree`, made
  from the query registry. Each query has a category.

### Changed
- Fixed: class and field names with letters outside the basic Unicode plane are
  read right (they showed as six U+FFFD), and queries accept field names outside
  ASCII.
- Fixed: a query's class pattern may have several `*` (`FROM "*String*"` found
  nothing).
- Inbound and outbound references (`inspect`, OQL `inbounds()`/`outbounds()`,
  the desktop's reference lists, the object diff reference chain) are Eclipse
  MAT's: they include the class object, list each object once and leave out
  addresses with no object. Inbounds no longer scan the heap on every call.
- Fixed: the desktop query console, explain and fix actions refused the loaded
  dump ("does not match requested heap"), because the UI names it by file name.
- Field values and array contents are read from the dump file when asked, not
  held while parsing. `inspect` always shows an instance's fields, and
  `--retain-field-data` (also the MCP `retain_field_data` parameter) is ignored.
  `has_field_data` is gone from snapshots. The duplicate array report now reads
  every primitive array. Library: `ParseOptions::retain_field_data` and the
  `retain_field_data` argument of `inspect_object` are gone.
- The parse cache is a binary index, `<heap-sha256>.mnidx`, mapped into memory
  on reopen instead of read as JSON. Caches written before (`.json`) are not
  read; the next parse replaces them. The snapshot schema version is 6.
- Objects dominated by an object are listed largest retained size first (by
  address before), in `inspect` and `DominatorTree::dominated_by`.
- Library (`mnemosyne-core`): the fields of `ObjectGraph` and its reading
  methods are private. Read a parsed heap through the `snapshot::Snapshot`
  trait. `get_object`, `get_references` and `get_referrers` are gone.
- `--classloaders` no longer counts classes of unreachable class loaders, so a
  class with one live copy is not called a duplicate. It lists every loader:
  `<bootstrap>` (object id 0) and loaders without classes too. Duplicate classes
  are now also in the TOON, Markdown, HTML and text file reports. Names that one
  loader defined several times are in the new `same_loader_duplicates`, and each
  group has a `class_count`.
- `flamegraph --root dominator` counts every object, not only those that
  dominate nothing, and merges objects of one class. Every flame graph adds up
  to the used heap: a `<not shown>` frame holds what is left out, and the JSON
  has the new `heap_bytes` and `not_shown`.
- Text output prints a size below 1 MB in B or KB, not as `0.00 MB`, and a
  size of 1 GB or more in GB. TOON leak records also give `retained_bytes` and
  `shallow_bytes`.
- A leak record describes one object. Its `instances` field is replaced by
  `retained_objects` (the objects in that object's retained set, itself
  included), the new `object_id` names the object, and every record has its own
  `id`: a second record of a class adds `-2`.
- `leaks`, `gc-path`, `inspect` and `query` take `--keep-unreachable`, as do the
  MCP tools `detect_leaks`, `find_gc_path`, `inspect_object` and `query_heap`.
  The root kept for unreachable objects is named `unreachable`, not `unknown`.
- One used-heap size everywhere: `total_size_bytes` is the shallow size of the
  reachable objects, as Eclipse MAT counts it, and `null` without an object
  graph. The dump file size is the new `file_size_bytes`. The `total_bytes` and
  `total_instances` policy rules need deep mode, and the overview field
  `total_instances` is now `total_object_records`.
- A `retained_size` policy rule with `scope = "class"` now counts what all
  instances of the class retain, not only its leak suspects. A `class_pattern`
  matching several classes counts the retained set of all their instances, and
  the rule's message names them. The thread report's total retained size no
  longer counts nested threads twice.
- One object count everywhere: the reachable objects of the object graph, as
  Eclipse MAT counts them. `parse` no longer reports the number of HPROF records
  as the object count; `total_objects` and `delta_objects` are `null` ("not
  available") when no graph was built.
- Class names are written the Java way in every output (`java.lang.String`,
  `byte[]`), and leak ids are built from them. `--package` accepts
  `com.example` or `com/example` and now drops classes outside it, such as
  `byte[]`.
- The dominator list in a report is the 12 largest objects of the top level of
  the dominator tree, so no entry is nested inside another and
  `immediate_dominator` is always `null`.

## [0.6.1] - 2026-09-18

### Added
- Desktop startup heap open via positional path or `--open`, with opaque `sourceId` bridge flow.
- Windows native **File → Open Heap** menu and portable Open With / file-association helper script.
- Named workbench perspectives (Leak Hunt, Dominator Browse, Compare, OQL Lab) with persistence.
- Graph-resolved superclass histogram `parent_key` for collapsible tree UI (flat when unresolved).
- Synthetic MAT golden CI harness (`mnemosyne-golden` baselines).
- Loopback MCP live-AI provider path evidence and setup docs.

### Changed
- Workspace, Tauri, session-ops, and Homebrew formula versions bump to `0.6.1`. Homebrew SHA-256 values remain from v0.6.0 until v0.6.1 archives publish.
- M31.A–C Windows-first / synthetic golden / perspectives progressed; M31.D–E and macOS/Linux launch remain deferred or gated.

## [0.6.0] - 2026-09-15

### Added
- M25–M30 MAT maturity loop: histogram/instances/inspector depth, async progress/cancel platform, durable workspace + in-workbench compare, OQL/analyzer/export power tools, findings queue + workflow binding + contextual Assistant, theme tokens, UI RSS ceilings, and daily desktop log rotation with redaction.

### Changed
- Workspace, Tauri, session-ops, and Homebrew formula versions bump to `0.6.0`. Homebrew SHA-256 values remain from the prior release until v0.6.0 archives publish.
- M31+ ecosystem items stay gated (OS integration, MAT golden, perspectives, live JVM, signing) with an explicit unmet-gate assessment.

## [0.5.0] - 2026-09-15

### Added
- M24 continuous heap investigation shell: persistent heap identity with **Open / Open another / Close**, transactional replacement and recent/snapshot reopen, shared `objectId` / `classKey` / `leakId` selection across core panes, and a collapsible Rules-labelled findings advisory with deterministic deep-links.

### Changed
- M32 dependency/toolchain currency: React 19.3, React Router 7, Vite 8, Tailwind 4.3, TypeScript 7, Cargo dependencies, Rust Docker image, and GitHub Actions pins refreshed within the validated compatibility envelope.
- Workspace, Tauri, and Homebrew formula versions bump to `0.5.0`. Homebrew SHA-256 values remain from the prior release until v0.5.0 archives publish.
- M24.E in-workbench compare is gated to post-v0.5.0 / the next slice. The existing standalone `/compare` route remains the shipped comparison surface and does not block this cut.
- **jsdom stays on 24.1.1**; jsdom 30 is explicitly deferred after Bun RSS/hang evidence, with no forced upgrade in this release.

## [0.4.3] - 2026-09-14

### Fixed
- Desktop **Open heap dump** first-open no longer runs field-data-heavy incident defaults (strings/collections/threads/duplicate arrays/by-referrer). Those forced `retain_field_data` and multi-GB RSS on large dumps, so the UI appeared stuck on “Opening…”. First open now runs a lean dashboard pass (histogram, leaks, classloaders, top instances).
- Open-heap button phases: **Opening…** only while the native picker is up; **Analyzing…** while analysis runs.
- UI test / WSL OOM: `AppRouter` no longer constructs module-scoped browser+memory routers on every `import { routes }` (that pinned two full app trees for the process lifetime). TopNav reachability tests use a stub route tree instead of mounting/navigating the real application routes (~14GB RSS previously).
- UI tests no longer call `createMemoryRouter(routes)` against the production route table. They use minimal trees from `ui/src/test/app-route-trees.tsx` (kernel evidence: `bun` anon-rss ≈15GB OOM-killed WSL). InvestigationAssistant runs in its own `run-tests.ts` batch.

### Added
- Desktop host file logging (`tracing` → `desktop.log` under the platform data-local dir, e.g. `%LOCALAPPDATA%\mnemosyne\logs` on Windows). Override with `MNEMOSYNE_LOG_DIR`; level via `RUST_LOG`. Open heap / analysis start/finish/failure are logged with display name, size, and mode flags (no full heap paths).
- `get_desktop_log_path` bridge + Validation Console tip so Support can find the log without digging through AppData.

### Changed
- GitHub Actions: pin newer checkout / artifact / Docker Buildx / softprops-gh-release / rust-cache action SHAs (Node 24-ready where applicable).
- Docker builder base: `rust:1.97-bookworm`.
- Cargo.lock refresh; `inferno` pin relaxed to `0.12` in core.
- UI deps: zustand 5 and current patch/minor bumps for TanStack / Vite 5 / testing libs. **jsdom stays on 24** (29 correlated with multi-GB bun RSS / CI SIGTERM). Tailwind 4, Vite 8 / `@vitejs/plugin-react` 6, and React 19 types remain deferred (breaking / peer mismatches; track with M24 / 0.5).
- Workspace / Tauri / Homebrew versions bump to `0.4.3`. Homebrew SHA-256 placeholders until archives publish.

## [0.4.2] - 2026-09-14

### Fixed
- Desktop Open heap dump: `PickHeapFileResult::Selected` now serializes `sourceId` / `displayName` (camelCase) for the React bridge. v0.4.1 returned snake_case fields, so analysis ran without a source id and the UI showed a generic failure.
- Host invoke failures now preserve the real Tauri/Rust error string via `formatHostError` (Tauri often rejects with a plain string / `{ message }`, not `Error`).
- Validation Console documents DevTools (`[mnemosyne]` console logs) for desktop debugging.

### Changed
- Workspace / Tauri / Homebrew versions bump to `0.4.2`. Homebrew SHA-256 placeholders until archives publish.

## [0.4.1] - 2026-09-14

### Fixed
- Desktop host bridges now inject from the Vite UI bundle (`ui/src/host/tauri-bridge.ts` + bootstrap in `ui/src/main.tsx`). Packaged Tauri builds previously served `ui/dist` without loading `tauri/src/bridge.ts`, so Open heap dump reported “available in the desktop app” while already inside it.
- Tauri ACL: `allow-desktop-commands` permission + capability grant so `invoke` for heap/workflow/assistant commands is allowed on the main window.
- Clearer Home unavailable copy: browser vs Tauri-without-bridge.
- Remove accidental `STATUS.md` merge conflict markers from main.

### Changed
- Workspace / Tauri / Homebrew formula versions bump to `0.4.1`. Homebrew SHA-256 values are placeholders until post-tag archives exist.
- **Versioning policy:** **v0.5.0** is reserved for the M24 Continuous Heap Investigation (MAT-equivalent heap-first workbench UI). Do not ship that IA under 0.4.x.

## [0.4.0] - 2026-09-14

### Added
- M23 AI-first guided investigation (advisory): `/assistant` Investigation session with fact/AI separation; desktop workflow get/close/resume; thin Tauri `create`/`resume`/`get`/`close`/`chatSession` adapters with 12/32 history bounds and rules-mode fallback. Does **not** replace MAT-equivalent analysis. Evidence: [docs/evidence/m23-guided-investigation.md](docs/archive/evidence/m23-guided-investigation.md).
- M20 UI workbench: desktop **Open heap dump** with opaque `sourceId`, detail panels, Policies, Flamegraphs, and Snapshots (list/save/remove/**open**). Capability matrix: [docs/product/ui-capability-matrix.md](docs/archive/product/ui-capability-matrix.md).
- M22 bounded MAT OQL: multi-class `FROM`, 1–3 hop `OBJECTS` (+ cycle guards), `DISTINCT OBJECTS`, Unique Classes CLI column, honest flat superclass hierarchy UI (expand/collapse only with explicit `parentKey`). Corpus Terra/closeout still open — [docs/evidence/m21-m22-remaining.md](docs/archive/evidence/m21-m22-remaining.md).
- M21.B–F release CI honesty: unsigned desktop-scope `SHA256SUMS` + provenance manifest; `inspect_desktop_archives.py` + `probe_desktop_bundles.py` + `verify_desktop_assets.py --require-checksums` **fail-close** the release job on secrets, structural gaps, missing/misnamed primaries, or checksum errors. Does **not** claim native GUI launch proof (see [docs/evidence/m21-portable-installability.md](docs/archive/evidence/m21-portable-installability.md)).
- M21.C macOS app zip: `normalize_desktop_assets.py` requires Apple `ditto` for release zips (Python `zipfile` refused; `--allow-unsafe-python-zip` for synthetic tests only).
- M21.E README / user-guide lead with frozen primary portable asset names; `scripts/tests/test_m21_docs_consistency.py` guards the phrases.

### Changed
- M21 portable-install honesty polish (docs + packaging readme only): README/user-guide/troubleshooting/SECURITY state unzip→double-click as the goal, label the Windows portable zip **portable with WebView2 prerequisite** (JVM-free alone is not enough), add AppImage WebKit and macOS Gatekeeper/launch caveats, and state that **WSL cannot prove packaged GUI smoke**. `scripts/release/package_windows_portable.ps1` embeds the same README-PORTABLE.txt wording.

### Added
- MCP agent-loop completion (M18.A–18.E) — `ci_check` (optional `baseline` / `baseline_snapshot`), `diff_heaps.cross_reference_leaks`, `save_snapshot` / `remove_snapshot`, `generate_flamegraph` with opaque managed artifacts (`read_artifact` / `delete_artifact`, 16 MiB cap, 256 KiB inline, 24h TTL). Slice **18.F** (live transcripts) still open.
- Desktop guided UX bridge completion (M17) — **shipped with caveats**: Slices **17.A–17.C** shipped — `tauri/src/bridge.ts` injects all four M14 host bridges with seven native-backed methods over existing `mnemosyne_core` behavior (`inspectObject`/`findAllGcPaths`, `diffObjects`, `describeWorkflow`/`startWorkflow`/`nextStep`/`listSnapshots`). Pre-M14 bridge methods unchanged; `getWorkflow`/`closeWorkflow` explicitly not wired (no `ui/src` callers). Command wiring evidenced by `cargo test --features test-fixtures` in `tauri/session-ops/` (24/24 pass). Slice **17.D partial:** packaged-desktop GUI smoke not run on this WSL host (WebKitGTK/GTK deps absent); per-platform launch evidence deferred to **M21**. See [docs/design/milestone-17-desktop-guided-ux-bridges.md](docs/archive/design/milestone-17-desktop-guided-ux-bridges.md).
- Desktop packaging & distribution (M16): `.github/workflows/release.yml` gains a `build-desktop` matrix job **configured** for Windows/macOS/Linux (`cargo tauri build`, per-target artifact upload, release attachment on tagged releases) — desktop bundles appear on **post-M16 tags only** (historical `v0.3.0` and earlier have no desktop installers); Windows launch-tested locally, macOS/Linux not launch-tested, tagged CI artifact upload not evidenced yet. **Code signing is conditional-on-secrets:** Windows Authenticode via `WINDOWS_CERTIFICATE` + password (CI derives cert thumbprint and injects `bundle.windows.*` into `tauri.conf.json` when secrets are present); macOS signing + notarization via `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID`, and `KEYCHAIN_PASSWORD`; Linux unsigned by design. **No signing credentials are configured in CI today → default artifacts ship unsigned** — CI logs a loud line per platform when secrets are absent; do not assume signed or notarized releases. **Auto-update explicitly skipped for v1** — no Tauri updater plugin; users re-download from GitHub Releases. README gains a "Desktop app (GUI)" subsection with per-platform install steps and SmartScreen/Gatekeeper workarounds for unsigned builds; Homebrew Cask **deferred for v1** (GitHub Releases remains the sole desktop channel). `tauri/Cargo.toml` version synced to `0.3.0`. See [docs/design/milestone-16-desktop-packaging.md](docs/archive/design/milestone-16-desktop-packaging.md) and [SECURITY.md](SECURITY.md#desktop-app-distribution-m16).
- MAT backend parity completion (M15): duplicate primitive-array detection via new `core::analysis::array_analysis` (`analyze_duplicate_arrays()`, `DuplicateArrayGroup`, optional `ArrayReport` on `AnalyzeResponse`); CLI `analyze --duplicate-arrays` and MCP `analyze_heap` `enable_duplicate_arrays: boolean` param (Slice 15.A). `--group-by superclass` and MCP `histogram_group_by: "superclass"` via `HistogramGroupBy::Superclass` (Slice 15.B). OQL extensions in `core::query`: `outbounds(...)`/`inbounds(...)`/`dominators(...)` traversal functions (15.C), regex `=~` operator (15.D), one-level subqueries (`FROM OBJECTS (SELECT ...)`) and `UNION` with object-id deduplication (15.E). Phase-2 static plugin/extension runtime in `core::plugin` — `AnalyzerPlugin`, `ReportFormatterPlugin`, `PluginRegistry`, `analyze_heap_with_plugins()`, `render_report_with_plugins()`, `OutputFormat::Custom(name)` — compile-time registration only; no dynamic `cdylib` loading (Slice 15.F). Named OQL deferrals remain: `eval(...)`, multi-class `FROM`, arbitrary-depth subquery nesting, multi-hop `OBJECTS`. See [docs/design/milestone-15-mat-backend-parity.md](docs/archive/design/milestone-15-mat-backend-parity.md).
- Object-level heap diff (M10): `mnemosyne diff before.hprof after.hprof --mode object [--identity-strategy class+retained|class+dominator|full-fingerprint]` reports fingerprint-matched `added` / `removed` / `retained_changed` objects with dominator + reference chains and a `MatchQuality` collision-rate envelope. New `--format json|toon` for `diff`. MCP `diff_heaps` gains a `mode` parameter. See [docs/design/milestone-8-1-object-level-diff.md](docs/archive/design/milestone-8-1-object-level-diff.md).
- Reachability & references deep dive (M8): `mnemosyne gc-path --all-paths [--by-class <class>] [--max-paths <n>]` enumerates every GC root path up to a shared budget (default 20), with new exit codes `8`/`9`. `mnemosyne analyze --by-referrer` (new `core::analysis::referrers`) ranks objects by incoming-reference count; MCP `analyze_heap` gains a matching `by_referrer` param. New `mnemosyne inspect <heap> --object-id <id> [--retain-field-data] [--format text|json|toon]` subcommand and MCP tool `inspect_object` (new `core::analysis::inspector` + `core::report::inspect`) return shallow/retained size, dominator context, and refs in/out as structured `ObjectRef { object_id, class_name }`. `analyze --threads` now resolves `ROOT_JAVA_FRAME`/`ROOT_JNI_LOCAL` roots into per-frame `local:`/`jni-local:` lines. See [docs/design/milestone-8-reachability-references.md](docs/archive/design/milestone-8-reachability-references.md).
- Snapshot persistence / parse-once-query-many (M9): new `core::snapshot` module (`SnapshotManifest`, `SnapshotPayload`, `SnapshotStore::{save,load,load_checked,list,remove,find_fresh_for_heap}`; `DominatorTree` now derives `Serialize`/`Deserialize`) caches a parsed `(ObjectGraph, DominatorTree)` pair to disk keyed by heap-file SHA-256. `mnemosyne snapshot save|load|list|rm` plus additive `--snapshot <hash-or-path>`/`--refresh` flags on `analyze`/`leaks`/`gc-path`/`inspect`/`query` skip the binary parse on a cache hit; new exit codes `10`-`13` (`snapshot_not_found`/`snapshot_schema_mismatch`/`snapshot_stale_source`/`snapshot_corrupt`) apply only to an *explicit* `--snapshot`/`snapshot load` miss, never silent auto-discovery. MCP gains `open_snapshot`/`list_snapshots` plus an additive `snapshot` param on `analyze_heap`/`parse_heap`/`find_gc_path`/`inspect_object`/`query_heap`. See [docs/design/milestone-9-snapshot-persistence.md](docs/archive/design/milestone-9-snapshot-persistence.md).
- Classloader explorer & leak detection (M13): `core::analysis::classloader` is extended, not replaced -- the pre-existing single-loader `potential_leaks` heuristic (M3 Phase 3) and the new cross-loader `duplicate_classes` signal (MAT's "Duplicate Classes" report shape -- a class name loaded by 2+ distinct classloaders, the classic Tomcat/Jetty/Spring hot-redeploy leak) now ship as two permanent, independent fields on `ClassLoaderReport`; neither replaces the other. New `detect_duplicate_classes()` groups `graph.classes` by normalized class name (a class loaded twice by the *same* loader is excluded). `ClassLoaderInfo` gains `unique_class_count` (derived from the same grouping pass) and `ancestor_chain: Vec<ObjectId>` (new `resolve_loader_chain()`, bounded depth 16, cycle-guarded). `mnemosyne analyze --classloaders` (no new flag) gains a "Duplicate classes across loaders" section (non-empty only) and an "Ancestors" column. New deep-only `ci-check` predicate `classloader_leak_count` (threshold on `duplicate_classes.len()`) in `core::policy`, and new MCP tool `detect_classloader_leaks` (`heap_path` in, `Vec<DuplicateClassGroup>` out). See [docs/design/milestone-13-classloader-explorer.md](docs/archive/design/milestone-13-classloader-explorer.md).
- MCP workflow suite (M11): new top-level `core::workflow` module ships four named, stateful MCP workflows -- `triage_memory_leak` (`detect` → `investigate_suspect` → `explain` → `propose_fix` → `complete`), `tune_gc` (`root_kind_breakdown` → `thread_local_review` → `top_retainers` → `complete`, diagnostic-only, never touches a live JVM), `traverse_object_graph` (`inspect` ⇄ `choose_direction` → `complete`, the one kind with a real caller-driven branch point), and `compare_snapshots` (`resolve_snapshots` → `diff` → `complete`, composing M9's `SnapshotStore` and M10's object-level diff) -- each a thin orchestration layer over existing, already-tested primitives with zero new heap-analysis logic. `WorkflowStore` persists state with the same atomic-write + `schema_version` shape as `McpSessionStore`/`SnapshotStore`. Five new MCP tools: `describe_workflow`, `start_workflow`, `next_step`, `get_workflow`, `close_workflow`, with structured `workflow_not_found`/`workflow_corrupt`/`workflow_step_input_mismatch`/`workflow_already_complete` error codes. New `docs/mcp-workflows.md` with one real, captured request/response transcript per workflow kind. See [docs/design/milestone-11-mcp-workflow-suite.md](docs/archive/design/milestone-11-mcp-workflow-suite.md).
- `ci-check` object-growth predicate + `diff` leak-progression cross-reference (M10-B), closing the two capabilities M10's roadmap text named but slices A-G didn't ship: `ci-check --baseline <BEFORE_HEAP>` runs a `DiffMode::Object` diff up front and feeds it into a new, additive `object_diff: Option<&ObjectDiffReport>` parameter on `core::policy::evaluate()` (every pre-existing call site passes `None`; all ten prior predicates are byte-identical). New class-scoped, two-heap `object_growth_threshold` predicate (12th predicate) compares `retained_changed`'s `|after - before|` and `added`'s `after_retained_bytes` against a per-class threshold, reporting one aggregate violation citing the worst offender by id plus a count; a policy with such a rule and no `--baseline` fails loudly with a structured `object_growth_threshold_requires_baseline` error (exit code 2) instead of silently evaluating without growth data. Separately, `mnemosyne diff --mode object --cross-reference-leaks` (opt-in, default off) calls `detect_leaks()` on the after-heap and annotates matching `added`/`retained_changed` deltas with a new additive `ObjectDelta.leak_severity: Option<LeakSeverity>` field via `core::diff::object::annotate_leak_progression()`, rendered as a `[LEAK: <severity>]` suffix in text output. See [docs/design/milestone-10-b-object-growth-policy.md](docs/archive/design/milestone-10-b-object-growth-policy.md).
- UI backend-parity & AI-native redesign (M14), the first UI-track milestone in this series -- surfaces M8/M9/M10/M11/M13's backend capability in the browser UI and adds an AI-guided landing on top: new `/compare` route (`ui/src/features/comparison/`) ships the M10 object-level-diff comparison basket (picker, match-quality badge, added/removed/retained-changed tables) behind a new dedicated `__MNEMOSYNE_COMPARISON_BRIDGE__`; `ObjectInspectorPanel` renders M8's dominator parent/children and refs as clickable navigation chips via a new optional `inspectObject` bridge method, and `LeakGcPathPage` gains a path-count selector rendering every enumerated GC-root path via a new optional `findAllGcPaths` method; new `ReferrerPanel`/`ClassloaderExplorerPanel` (Artifact Explorer) and a new `/heap-explorer/threads` route (`ThreadExplorerPanel`) surface M8's referrer report, M13's duplicate-class/ancestor-chain data, and M8's per-frame thread locals, all purely artifact-backed; and a new AI-guided landing (`ui/src/features/workflow-landing/`, appended below the existing unchanged artifact-drop flow) composes a triage-summary card driving M11's `triage_memory_leak` end-to-end, a natural-language input bar routing OQL-shaped text to the existing query console and everything else to `start_workflow`, three more workflow-kind cards, a "Recent heaps" list backed by `list_snapshots`, and a persistent top-nav to every existing power route, all through a fourth new dedicated `__MNEMOSYNE_WORKFLOW_BRIDGE__`. Every new bridge method degrades to an explicit unavailable state when absent, matching this codebase's existing optional-capability-probe pattern exactly. No `core`/`cli` changes. See [docs/design/milestone-14-ui-parity-ai-native.md](docs/archive/design/milestone-14-ui-parity-ai-native.md).
- M19 guided analysis continuity: duplicate-array + `plugin_results` panels, live superclass histogram regroup (`regroupHistogram`), shared 12/32 chat history, and `classloader_leak` workflow + guided landing card.

### Fixed
- CI quality gates for the UI-first track: `AiSessionConfig` derives `Default` for Clippy; UI Vitest batches split and Bun pinned to `1.2.5` to avoid mid-suite hangs; desktop heap bridge capability-probe methods are optional so UI `tsc -b` accepts partial test mocks.

### Changed
- Workspace, Tauri, and Homebrew formula versions bump to `0.4.0`. Homebrew SHA-256 values remain placeholders until post-tag release archives exist. Desktop installers attach on this tag via the M16 `build-desktop` job; default artifacts remain **unsigned** unless release signing secrets are configured. Native GUI launch matrix and MAT golden corpus remain host-blocked — see [docs/evidence/m21-m22-remaining.md](docs/archive/evidence/m21-m22-remaining.md).

## [0.3.0] - 2026-04-26

### Added
- M7-5 comparative benchmark publication artifacts: the Linux-first harness under `scripts/bench/`, the reference workstation / fixture / tooling docs under `docs/benchmarks/`, and the published partial WSL report in `docs/benchmarks/comparative-v0.3.0.md`. The current publication covers `mnemo-overview` and `hprof-slurp` on `small`, `medium`, and `large` only; the native-Linux reference-spec rerun for Eclipse MAT, `mnemo-deep`, equivalence, and the `10 GiB` fixture remains pending.
- Targeted OQL expansion across the shared query surfaces: `@retainedSize`, synthetic `@toString`, `@gcRootPath`, `LIKE`, `CONTAINS`, `OBJECTS` one-hop projection, `IS NULL` / `IS NOT NULL`, single-quoted string literals, and structured deep-only query errors
- `mnemosyne-cli flamegraph <heap.hprof> -o <file>` as a deep-mode-only retained-size flame graph export surface with three rooting strategies (`dominator`, `class-hierarchy`, `gc-root-path`), three output formats (`svg`, `folded-stack`, `json`), a structured JSON envelope, and exit code `5` when the command is run in explicit or auto-resolved overview mode
- `mnemosyne-cli ci-check <heap.hprof> --policy <file>` as a dedicated CI regression gate with TOML-backed policy evaluation, 10 predicates across overview/deep inputs, the `info|warning|error|critical` severity ladder plus `--fail-on`, four output formats (`text|json|junit|github-actions`), and the supporting GitHub Actions / Jenkins integration docs
- `AnalysisMode { auto, deep, overview }` across core, CLI, MCP, and report rendering, including the bounded-memory `core::hprof::overview` parser for class-resolved streaming triage on large dumps without building the `ObjectGraph`
- CLI `parse` / `analyze` `--mode auto|deep|overview`, MCP `parse_heap` / `analyze_heap` `mode`, the `MNEMOSYNE_OVERVIEW_AUTO_THRESHOLD` env override for the 4 GiB auto-mode cutoff, and overview responses/renderers that label approximate shallow sizes honestly instead of implying retained-size semantics
- Browser-UI follow-through in the shared frontend: heap explorer panes can now resolve selected objects back to leak IDs for direct cross-navigation into the leak workspace, and the repository now ships the supporting documentation set (`docs/user-guide.md`, `docs/troubleshooting.md`, `docs/benchmarks.md`, `docs/integrations/`) plus reproducible Java example projects under `examples/`
- An in-repo Tauri desktop scaffold under `tauri/` that bundles the shared `ui/` frontend, injects both host bridges, and exposes native commands for heap loading, query execution, references/referrers, leak explanation, GC-path lookup, source mapping, and fix suggestions
- `examples/cache-leak`, `examples/thread-leak`, and `examples/string-duplication` as reproducible Java sample apps with walkthroughs for practicing Mnemosyne analysis flows
- `mnemosyne-cli chat <heap.hprof>` as a CLI-first leak-focused conversation mode that analyzes once, shows the top 3 leak candidates, and supports `/focus <leak-id>`, `/list`, `/help`, and `/exit`
- `AiMode::Provider` plus provider runtime config fields (`endpoint`, `api_key_env`, `max_tokens`, `timeout_secs`) for real external AI execution
- `core::llm` with an OpenAI-compatible chat-completions transport used by `AiMode::Provider`
- `core::prompts` with a YAML-backed provider prompt-template loader, an embedded default `provider-insights.yaml`, and optional `[ai.prompts].template_dir` / `MNEMOSYNE_AI_PROMPT_TEMPLATE_DIR` overrides
- AI unit coverage for missing API keys and TOON response parsing from a mock provider, plus a CLI integration regression covering `analyze --ai --format json` through provider mode
- Graph-backed investigation analyzers for thread inspection, string analysis, collection inspection, and top-N largest instances in `core::analysis`
- Retained instance field bytes, selective `byte[]` / `char[]` payload retention, parsed `STACK_TRACE` / `STACK_FRAME` records, and typed field readers (`FieldValue`, `read_field()`, `read_all_fields()`) in `core::hprof::object_graph`
- CLI `analyze` flags `--threads`, `--strings`, `--collections`, `--top-instances`, `--top-n`, and `--min-capacity`, plus text-mode rendering for the new analyzer sections
- `ParseOptions` with `retain_field_data`, plus `parse_hprof_file_with_options()` and `parse_hprof_with_options()` in `core::hprof::binary_parser`
- Enhanced `scripts/measure_rss.sh` with multi-command profiling, `/proc/PID/status` VmHWM fallback sampling, automatic RSS:dump ratio computation, and pass/warn/fail markers
- Additional integration coverage for zero-leak confirmation and M3 Phase 2 analyze flags, bringing the validated workspace total to 129 tests

### Changed
- Release closeout from merge commit `81c1b27` published the tagged GitHub Release with five platform archives and GHCR image tags `0.3.0`, `0.3`, and `latest`, and bumped `HomebrewFormula/mnemosyne.rb` to `0.3.0` with Intel + Apple Silicon SHA-256 values
- `core::analysis::engine` now exposes `analyze_heap_with_graph()` for deep-mode callers that need the `AnalyzeResponse`, `ObjectGraph`, and `DominatorTree` together without changing the serialized `analyze_heap()` contract, and `core::report` now includes the dedicated `flamegraph/` subtree backed by `inferno` 0.11 for SVG rendering
- The browser-first UI now spans the artifact loader, triage dashboard, artifact explorer, heap explorer, and leak workspace, with direct heap-explorer → leak-workspace jumps driven by `resolveObjectToLeak()`
- Owned project docs now reflect the shipped M6 UI/ecosystem state, including the desktop scaffold story, integration guides, benchmark comparison doc, and contributor/community guidance
- `core::analysis::ai` now supports chat-turn generation while preserving the existing `AiInsights` / `AiWireExchange` TOON contract, and provider-mode chat reuses the same prompt-template, redaction, hashed audit-logging, and minimal prompt-budget guard path as one-shot explanations
- `generate_ai_insights()` now returns `CoreResult<AiInsights>`, and async CLI/MCP call sites route provider mode through `spawn_blocking` so blocking provider transport does not panic inside the Tokio runtime
- AI output now supports `rules` (default), `stub`, and `provider` modes while preserving the existing `AiInsights` / TOON response shape across CLI, MCP, and reports
- Provider-mode prompt construction now renders the `section instructions` block from YAML template entries instead of a hardcoded builder while preserving the surrounding TOON request/response contract
- `AnalyzeRequest` and `AnalyzeResponse` now carry optional investigation-feature enable flags and result sections for thread, string, collection, and top-instance reports
- `core::fix::generator` and `core::mcp::server` now construct the expanded `AnalyzeRequest` contract used by the shared analysis engine
- Default binary HPROF parsing no longer retains instance `field_data` or primitive `byte[]` / `char[]` content unless callers opt in through `ParseOptions { retain_field_data: true }`
- `analyze_heap()` now enables field-data retention only when string, collection, or thread analysis is requested; default `analyze`, `leaks`, and `gc-path` runs now use the lean parser path

### Fixed
- Provider-mode AI now fails honestly for missing API keys, unsupported providers, transport failures, and malformed TOON responses instead of silently pretending AI succeeded
- `mnemosyne leaks` now prints `No leak suspects detected.` when analysis completes without any leak candidates instead of exiting successfully with silent output
- Collection oversized-threshold handling now uses inclusive `<= 0.25` fill ratio instead of strict `< 0.25`
- String analysis now reports logical character count for `char[]`-backed strings instead of raw UTF-16 byte count

## [0.2.0] - 2026-03-08

### Added
- `validate_leak_id()` for strict leak-ID matching; `explain`, `fix`, and MCP `explain_leak` now return errors for unknown or invalid leak IDs instead of silently falling back
- `build_segment_fixture()` test fixture builder for `HEAP_DUMP_SEGMENT` (tag `0x1C`) coverage
- 14 new tests (5 in M1.5-B1, 9 in M1.5-B2), bringing the workspace total to 101 tests including 30 CLI integration tests
- Real-world HPROF integration tests validating the `parse`, `analyze`, `leaks`, and `gc-path` pipeline end to end against actual JVM heap dumps
- Heuristic fallback validation test confirming `synthesize_leaks()` still produces candidates when graph-backed analysis results are filtered away
- `core::hprof::tags` as the shared source of truth for HPROF top-level record tags, heap-dump sub-record tags, and `tag_name()` mappings
- Criterion benchmark targets in `core/benches/` covering parser throughput, object-graph construction, and dominator-tree computation
- Initial `scripts/measure_rss.sh` support for max-RSS capture during CLI parse runs, plus `docs/design/memory-scaling.md` as the memory-scaling decision template
- Graph-backed histogram grouping by class, package, and classloader via `HistogramEntry`, `HistogramGroupBy`, and `HistogramResult`
- MAT-style leak suspect ranking via `LeakSuspect`, including retained/shallow ratio, accumulation-point detection, short reference-chain context, and composite score-based ordering
- Unreachable-object summaries via `UnreachableSet` and `UnreachableClassEntry`, with per-class counts and shallow-size totals
- Class-level heap diff output via optional `HeapDiff::class_diff` / `ClassLevelDelta` plus CLI table rendering
- `AnalysisConfig.accumulation_threshold` and CLI `analyze --group-by class|package|classloader`
- 9 new tests for histogram grouping, suspect scoring, unreachable objects, and enhanced diff, bringing the workspace total to 110 passing tests
- Published first benchmark baseline with Criterion throughput data and RSS measurements in `docs/performance/memory-scaling.md`; updated `docs/design/memory-scaling.md` with real measured data and architectural decision

### Changed
- `explain --leak-id`, `fix --leak-id`, and MCP `explain_leak` with `leak_id` now fail fast with a descriptive error when the specified leak identifier does not match any detected leak, instead of silently falling back to the full leak set
- `core::hprof::parser`, `core::hprof::binary_parser`, `core::hprof::test_fixtures`, and `core::graph::gc_path` now import shared HPROF tag constants instead of maintaining duplicated local values
- `analyze_heap()` now attaches optional histogram and unreachable-object sections, and `LeakInsight` gained optional `shallow_size_bytes` / `suspect_score` fields with `skip_serializing_if` for backward compatibility
- `diff_heaps()` now preserves the existing record-level diff and adds graph-backed class-level deltas when both snapshots parse into object graphs

### Fixed
- **Critical HPROF tag-constant bug:** corrected `TAG_HEAP_DUMP_SEGMENT` from `0x0D` to `0x1C` across `binary_parser.rs`, `parser.rs`, and `gc_path.rs`; real-world JVM heap dumps using `HEAP_DUMP_SEGMENT` records are now parsed correctly
- Corrected `tag_name()` mappings: `0x0D` → `CPU_SAMPLES`, `0x0E` → `CONTROL_SETTINGS`, `0x1C` → `HEAP_DUMP_SEGMENT`, `0x2C` → `HEAP_DUMP_END`
- Preserved incoming field labels when reconstructing GC paths from `ObjectGraph` BFS parents, fixing the edge-label regression uncovered during tag-centralization work

## [0.1.1] - 2026-03-08

### Changed
- **Core module restructure:** Reorganized flat `core/src/` layout into grouped module directories (`hprof/`, `graph/`, `analysis/`, `mapper/`, `report/`, `fix/`, `mcp/`). Public API re-exports preserved for backward compatibility.
- `heap` module renamed to `hprof::parser`; HPROF binary parser, object graph model, and test fixtures grouped under `hprof/`.
- `dominator`, `gc_path`, and graph metrics grouped under `graph/`.
- `analysis` engine and AI insights grouped under `analysis/`.
- Fix generation, code mapping, report rendering, and MCP server each have their own module directory.
- CLI imports updated to use new module paths (`hprof::`, `graph::`).

## [0.1.0] - 2026-03-08

### Added
- Comfy-table-based aligned terminal tables for `mnemosyne parse` summary sections and `mnemosyne leaks`, plus follow-up disclosure sections that print full record-category names, leak IDs, and leak class names when table cells are width-bounded
- Structured error handling with contextual hints for missing heap dumps, common non-HPROF inputs (`.jar`, `.class`, `.log`, `.txt`, `.csv`), HPROF header parse failures, and invalid config files; the CLI now prints colored `hint:` lines from `CoreError` suggestions
- Initial project structure
- Documentation (README, ARCHITECTURE, CONTRIBUTING)
- Copilot instructions for fun commit messages
- Architecture diagrams (SVG)
- GitHub Actions release automation in `.github/workflows/release.yml`: validate `v*` tags against `[workspace.package].version`, cross-compile `mnemosyne-cli` for x86_64 Linux, aarch64 Linux, x86_64 macOS, aarch64 macOS, and x86_64 Windows, package tar.gz/zip archives, and publish GitHub Releases with generated notes plus attached binaries
- Docker image distribution: multi-stage `Dockerfile` + `.dockerignore`, non-root `debian:bookworm-slim` runtime with `ENTRYPOINT ["mnemosyne-cli"]` and `WORKDIR /data`, plus a GHCR publish job in `.github/workflows/release.yml` that pushes `ghcr.io/<owner>/mnemosyne` with `<version>`, `<major>.<minor>`, and `latest` tags on tagged releases
- Homebrew formula in `HomebrewFormula/mnemosyne.rb` for macOS release archives, with Intel/Apple Silicon selection via `Hardware::CPU.arm?` and release SHA placeholders to fill on the first tagged release
- Rust workspace scaffolding (`mnemosyne-core` + `mnemosyne-cli`) with stub CLI commands and core APIs
- Basic HPROF header parsing with CLI wiring for `parse`, `leaks`, and `analyze`
- Record-level HPROF scanning with CLI summaries (top tags, record counts, heuristics-driven leak severity)
- Functional MCP stdio server that handles `parse_heap` and `detect_leaks` requests
- Graph module with synthetic dominator summaries included in analysis reports
- Source mapping module with `mnemosyne map` CLI command, MCP `map_to_code` handler, and leak identifiers surfaced in reports
- GC path tracing scaffolding with CLI `gc-path` subcommand and MCP `find_gc_path` endpoint
- AI Insights heuristics powering `--ai` analysis output with model/confidence metadata in CLI, reports, and JSON responses
- `mnemosyne explain` CLI command plus MCP `explain_leak` handler that reuse AI insights for targeted leak narratives
- `mnemosyne fix` CLI command and MCP `propose_fix` shim that craft placeholder patches in MINIMAL/DEFENSIVE/COMPREHENSIVE styles
- TOON (Token-Oriented Outline Notation) report format exposed via `--format toon`, replacing the former JSON output path for CI/CD integrations
- Config loader that reads `.mnemosyne.toml`, `$MNEMOSYNE_CONFIG`, and `--config` overrides (plus environment variables) so CLI/MCP surfaces share the same defaults
- `[analysis]` configuration now powers CLI defaults (severity, package filters, leak kinds) with matching `MNEMOSYNE_MIN_SEVERITY`, `MNEMOSYNE_PACKAGES`, and `MNEMOSYNE_LEAK_TYPES` environment overrides and updated docs
- `mnemosyne leaks/analyze/explain` accept a repeatable `--leak-kind` flag, leak synthesis emits one record per requested kind, and `min_severity` now drops lower-confidence candidates instead of merely renaming them
- `[analysis].packages` now flow through untouched: leak synthesis rotates through the entire list, and `--package` became repeatable (and comma-friendly) across `leaks`, `analyze`, and `explain`
- `mnemosyne serve` now honors the shared configuration loader, so MCP requests reuse the same `[analysis]`, AI, and parser defaults as the CLI (including `--config` and `$MNEMOSYNE_CONFIG` precedence)
- `mnemosyne diff` now parses both snapshots, reports delta size/object counts, and lists the largest class/record shifts with friendlier CLI output plus refreshed docs/examples
- Authentic GC root tracing: `core::gc_path` parses real roots/class dumps/instance dumps to build best-effort paths (with a graceful synthetic fallback) and comes with updated docs + fixtures
- Provenance system: `ProvenanceKind` enum (`Synthetic`, `Partial`, `Fallback`, `Placeholder`) and `ProvenanceMarker` struct integrated into `AnalyzeResponse`, `LeakInsight`, `GcPathResult`, `FixResponse`; synthetic paths, fix suggestions, and fallback data are labeled automatically
- Provenance rendering across all non-JSON report formats (Text, Markdown, HTML, TOON) with per-leak and response-level markers; three dedicated tests cover text, TOON, and HTML provenance output
- CLI provenance display: `leaks`, `gc-path`, and `fix` subcommands now surface provenance markers when present
- Output hardening: `escape_html()` prevents XSS in HTML reports; `escape_toon_value()` handles control characters and backslashes in TOON key-value output; two dedicated tests validate escaping behavior
- Clippy cleanup: resolved range-pattern warnings in `heap.rs` and iterator warning in `mapper.rs`
- Milestone 1 foundations: new `core::object_graph` module defines canonical heap-object, class, field, and GC-root types for upcoming retained-size and dominator work
- Synthetic HPROF fixture builders: new `core::test_fixtures` module plus `resources/test-fixtures/README.md` document deterministic heap shapes for parser/graph tests
- GitHub Actions CI workflow: `.github/workflows/ci.yml` now runs workspace `cargo check`, `cargo test`, `cargo clippy -- -D warnings`, and `cargo fmt --check` on pushes and pull requests
- Binary HPROF object-graph parser: new `core::hprof_parser` reads strings, classes, roots, instances, and arrays into `core::object_graph`
- Real dominator tree support: new `core::dominator` computes immediate dominators, dominated children, and retained sizes from the object graph
- Graph-backed retained-size integration: `analysis::analyze_heap()` now prefers object-graph + dominator analysis, surfaces retained sizes in graph metrics/report output, and falls back with explicit provenance when full graph-backed results are unavailable
- Unified `detect_leaks()` onto the graph-backed path: attempts object-graph → dominator → retained-size analysis first, then falls back to heuristics with provenance markers
- GC path finder rewrite with triple fallback: `ObjectGraph` BFS → budget-limited `GcGraph` → synthetic path, with edge labels enriched by `get_field_names_for_class()`
- Object graph navigation API: `get_object(id)`, `get_references(id)`, and `get_referrers(id)` on `ObjectGraph` for programmatic heap exploration
- 16 CLI integration tests in `cli/tests/integration.rs` covering `parse`, `leaks`, `analyze`, `gc-path`, `diff`, `fix`, `report`, and `config` against synthetic HPROF fixtures
- `test-fixtures` cargo feature on `mnemosyne-core` so integration tests can import canonical HPROF fixture builders without inlining them
- Narrowed `test_fixtures` public API: only `build_simple_fixture()` and `build_graph_fixture()` remain externally visible; builders are `pub(crate)`

### Changed
- Unified maintainer identity to `bballer03` across package metadata and release-facing docs; GitHub repository and GHCR references remain on `bballer03`
- Clarified `mnemosyne parse` summary wording so the CLI now describes heap record-category aggregate bytes/share/entries instead of implying class-level retained-size semantics; added 4 CLI regressions for parse/leak table output and truncation disclosure, bringing the validated workspace total to 87 tests including 23 CLI integration tests
- Updated `docs/QUICKSTART.md` output examples to match the shipped table-based CLI presentation for `parse`, `leaks`, and `diff` commands; replaced aspirational progress bar and bullet-style examples with actual spinner messages, aligned ASCII tables, per-leak detail blocks, provenance markers, and inline diff output
- Updated `README.md` output examples for `parse` and `leaks` to match the shipped spinner-based table presentation; replaced aspirational progress bar and emoji-prefixed examples with actual CLI output format
- Updated `docs/roadmap.md` Section 11 recommended next steps to reflect completed M2 table output and doc passes; refreshed gap analysis sections (3.3, 3.6), M2 milestone status, backlog table, and added M2-B7 batch entry
- Added a workspace-level `description` field in `Cargo.toml` so release metadata is complete for packaged artifacts
- Completed crates.io packaging metadata across workspace/core/cli manifests by inheriting `description`, `readme`, `homepage`, `keywords`, and `categories`, and pinned the `mnemosyne-core` path dependency in `cli/Cargo.toml` to `version = "0.1.0"` for publish/install compatibility

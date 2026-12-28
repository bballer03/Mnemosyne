# Architecture

> **Last Updated:** September 13, 2026
> **Version:** 0.3.0 (alpha)  
> **[← Back to README](README.md)**

## 📋 Table of Contents

- [Overview](#mnemosyne-ai-powered-jvm-heap-analysis-tool-rust)
- [Project Description and Goals](#project-description-and-goals)
- [System Architecture Overview](#system-architecture-overview-layered-design)
  - [Layer Responsibilities](#layer-responsibilities)
- [Component Breakdown](#component-breakdown)
  - [1. Command-Line Interface (CLI)](#1-command-line-interface-cli)
  - [2. Master Control Program (MCP)](#2-master-control-program-orchestrator---mcp)
  - [3. Heap Dump Parser](#3-heap-dump-parser-data-collector)
  - [4. AI Analysis Engine](#4-ai-analysis-engine-insight-generator)
  - [5. LLM Integration Module](#5-llm-integration-module-ai-service-connector)
  - [6. Report Generator](#6-report-generator-output-formatter)
- [Execution Flow](#execution-flow-from-cli-to-ai-and-back)
- [Integration Points](#integration-points)
- [Future Extension Points](#future-extension-points)
- [Modular Design Rationale](#modular-design-rationale)
- [References](#references)

---

## Mnemosyne: AI-Powered JVM Heap Analysis Tool (Rust)

Mnemosyne is an AI-driven Java heap analysis tool designed to help developers quickly diagnose memory issues in JVM applications. Named after the Greek goddess of memory, Mnemosyne combines high-performance Rust parsing with intelligent insights from language models. The goal is to process even enormous heap dumps efficiently and provide human-friendly analysis of potential memory leaks, high memory usage, and optimization opportunities. By leveraging AI, Mnemosyne doesn't just list statistics – it explains why memory is used and suggests how to improve it, all in a developer-friendly report.

## Project Description and Goals

Mnemosyne aims to be a one-stop solution for analyzing Java heap dumps (HPROF files) and pinpointing memory problems. Key objectives include:

**Handle Huge Dumps Efficiently**: Parse and analyze heap dumps that may exceed host RAM by streaming the data instead of loading it all at once. This ensures low memory overhead and allows quick analysis of multi-GB dumps.

**AI-Assisted Insights**: Utilize Large Language Models (LLMs) to interpret memory usage patterns. Instead of manually sifting through heap stats, the tool summarizes findings and highlights anomalies or leak suspects in plain language.

**Developer-Friendly Reporting**: Present results with clear summaries, class rankings, and actionable suggestions (e.g. which objects to investigate, potential root causes of leaks). Output is available in multiple formats (terminal, Markdown, JSON) for easy consumption.

**Seamless Integration**: Offer a simple CLI interface that can integrate into CI pipelines or dev workflows. A JSON output can enable automated checks (for memory regressions) in build pipelines, while Markdown reports can be attached to bug tickets for context.

**Modularity and Extensibility**: Provide a clean architecture where components (parsers, analysis rules, AI prompts, output formatters) are modular. This makes it easy to extend Mnemosyne with new analysis plugins or adapt it to future needs without touching core logic.

By meeting these goals, Mnemosyne helps engineers identify memory leaks, understand heap composition, and save time in debugging complex Java applications.

## Current Implementation Snapshot (April 2026)

### Shipped today
- **Parser:** `core::hprof::parser` streams HPROF headers/records for record-summary stats, `core::hprof::overview` provides the bounded-memory class-resolved overview path used for large-dump triage, and `core::hprof::binary_parser` parses binary heap records into an object graph for deep graph-backed analysis.
- **HPROF tag catalog:** `core::hprof::tags` centralizes top-level record tags, heap-dump sub-record tags, and `tag_name()` so streaming parsing, binary parsing, synthetic fixtures, and GC-path traversal share one source of truth.
- **Object-graph foundation:** `core::hprof::object_graph` defines the canonical heap-object, class, field-descriptor, GC-root, stack-trace, and stack-frame types, and the graph-backed parser now populates them for instances, arrays, roots, parsed `STACK_TRACE` / `STACK_FRAME` records, and opt-in retained field bytes controlled by public `ParseOptions`.
- **CLI:** `parse`, `leaks`, `analyze`, `ci-check`, `flamegraph`, `diff`, `map`, `query`, `gc-path`, `explain`, `chat`, `fix`, `snapshot`, `serve`, and `config` all call the shared core. Reports emit via stdout or `--output-file`, except `ci-check`, which uses `--output` for its policy-gate artifacts, and `flamegraph`, which requires `-o/--output` because the artifact is SVG, folded-stack text, or JSON. `parse`, `analyze`, `ci-check`, and `flamegraph` all use `--mode auto|deep|overview` where appropriate; `auto` resolves by file size with a 4 GiB default threshold that can be overridden via `MNEMOSYNE_OVERVIEW_AUTO_THRESHOLD`, while `overview` switches to graph-free streaming triage. `ci-check` adds `--policy`, `--format text|json|junit|github-actions`, and `--fail-on info|warning|error|critical`; `flamegraph` adds `--root dominator|class-hierarchy|gc-root-path`, `--format svg|folded-stack|json`, `--min-fraction`, `--title`, and `--max-frames`, and exits `5` when the user requests or auto-resolves to overview mode; the `analyze` command accepts `--group-by class|package|classloader|superclass`, `--threads`, `--strings`, `--collections`, `--duplicate-arrays`, `--top-instances`, `--top-n`, and `--min-capacity`; `chat` now starts a CLI-only leak-focused conversation session that analyzes once, shows the top 3 leak candidates, and supports `/focus <leak-id>`, `/list`, `/help`, and `/exit`; `leaks` now prints an explicit zero-result confirmation; and `diff` now prints class-level retained deltas when graph-backed diffing succeeds.
- **Query engine:** `core::query` carries the M7-4 targeted parity slice plus the M15 bounded expansion (Slices 15.C–15.E): built-in pseudo-attributes `@retainedSize`, `@toString`, and `@gcRootPath`; `LIKE` / `CONTAINS` / regex `=~`; `OBJECTS` single-hop projection; `IS NULL` / `IS NOT NULL`; single-quoted string literals; traversal functions `outbounds(...)`/`inbounds(...)`/`dominators(...)`; one-level subqueries (`FROM OBJECTS (SELECT ...)`); and `UNION` with object-id deduplication. Named deferrals: `eval(...)`, multi-class `FROM`, arbitrary-depth nesting, multi-hop `OBJECTS`. `core::query::synth` owns synthetic string rendering so the query layer can decode real `java.lang.String` contents when field data is available and fall back honestly elsewhere.
- **Shared GC-root-path helper:** `core::graph::gc_root_path` now owns the shortest-path helper reused by both `core::query` and `core::report::flamegraph::collapse::gc_root_path`, keeping `@gcRootPath` query output and GC-root-path flamegraph collapse byte-identical.
- **Analysis modes:** `AnalysisMode::{Auto, Deep, Overview}` is now shared across CLI, MCP, the analysis engine, and report rendering. Deep mode keeps the v0.2.0 object-graph pipeline, while overview mode is streaming, bounded-memory, and explicitly limited to approximate shallow-size triage without dominators, retained sizes, or leak suspects.
- **Policy engine:** `core::policy` is now a top-level sibling of `analysis`, `report`, `query`, `mapper`, `fix`, and `mcp`. It loads dedicated TOML policy files, consumes finalized `AnalyzeResponse` or streaming `OverviewSummary` values through `PolicyInput`, evaluates those rules into `PolicyResult`, and owns its own renderer family under `core::policy::render::{text,json,junit,github_actions}` rather than routing through `core::report`.
- **MCP:** `parse_heap` and `analyze_heap` now accept optional `mode: "auto"|"deep"|"overview"`; overview responses carry a `"mode": "overview"` discriminator and return the streaming overview summary instead of pretending to be a deep `AnalyzeResponse`. Failures keep the legacy string `error` field and also attach machine-readable `error_details`, including structured `feature_unavailable_in_overview_mode` details when deep-only query features are evaluated without a deep graph.
- **Leak analysis:** `detect_leaks()` and `analyze_heap()` both attempt object-graph → dominator → retained-size analysis first, then fall back to heuristics with `ProvenanceKind::Fallback` markers when graph parsing fails. The graph-backed path now ranks suspects using retained/shallow ratio, accumulation-point detection, dominated counts, short reference chains, and a composite score.
- **Graph metrics + investigation analyzers:** `analyze_heap()` surfaces real dominator entries with retained sizes from the object graph, grouped histograms, unreachable-object summaries, and optional thread/string/collection/top-instance reports. `ParseOptions { retain_field_data: true }` is only enabled when those field-reading investigation analyzers are requested, while default `analyze_heap()`, `detect_leaks()`, and `gc-path` runs stay on the lean parser path. `diff_heaps()` now augments the existing record-level diff with optional class-level deltas when both snapshots build object graphs.
- **Reachability & references deep dive (M8):** `core::graph::gc_path` gained `AllPathsRequest` / `find_all_gc_paths()`, reusing the existing BFS/fallback machinery but enumerating a bounded frontier (shared `max_paths` budget, default 20) instead of stopping at the first hit; the existing `path` field on `GcPathResult` is untouched, with results landing in a new optional `all_paths` field, so default `gc-path` output stays byte-identical. New sibling analyzers `core::analysis::referrers` (`analyze_by_referrer()`, ranks objects by incoming-reference count) and `core::analysis::inspector` (`inspect_object()`, a thin composition over existing `ObjectGraph`/`DominatorTree` accessors plus the typed field reader) back `mnemosyne analyze --by-referrer` and the new `mnemosyne inspect` subcommand / MCP `inspect_object` tool respectively; the inspector's ref fields are structured `ObjectRef { object_id, class_name }` rather than baked strings. `core::report::inspect` is a new small renderer family (text/json/toon) alongside `core::report::diff`. `core::analysis::thread` now cross-references `ROOT_JAVA_FRAME`/`ROOT_JNI_LOCAL` GC roots into per-frame `FrameLocal` entries, surfaced as `local:`/`jni-local:` lines under `analyze --threads`. See [docs/design/milestone-8-reachability-references.md](docs/archive/design/milestone-8-reachability-references.md).
- **Object-level heap diff (M10):** `core::diff` is now the single home for heap-diff logic. `core::diff::run_diff()` dispatches on `DiffMode::{Class, Object}`; class mode delegates to the lifted, behavior-identical `core::diff::class`, while object mode builds `(ObjectGraph, DominatorTree)` pairs for both dumps and fingerprints instances via `core::diff::object::fingerprint` under one of three `IdentityStrategy` values (`class+retained`, `class+dominator` default, `full-fingerprint`). The engine pairs fingerprints across snapshots into `added` / `removed` / `retained_changed` `ObjectDelta` sections, reports a `MatchQuality` collision-rate envelope, and is bounded by `MAX_OBJECT_DIFF_FINGERPRINTS` plus an `--object-diff-min-retained` floor to keep peak RSS within budget on multi-GB dumps. `mnemosyne-cli diff --mode object` and MCP `diff_heaps` (`mode: "object"`) both reuse this path; `--mode class` (the default) remains byte-identical to v0.3.0. Renderers live under `core::report::diff::{text,json,toon}`. See [docs/design/milestone-8-1-object-level-diff.md](docs/archive/design/milestone-8-1-object-level-diff.md).
- **`ci-check` object-growth predicate + leak-progression cross-reference (M10-B):** `core::policy::evaluate()` gains an additive `object_diff: Option<&ObjectDiffReport>` parameter (every pre-existing call site passes `None`; all ten prior predicates are byte-identical), feeding the new class-scoped, two-heap `Predicate::ObjectGrowthThreshold` (`object_growth_threshold`, 12th predicate, `core::policy::eval`) -- the first predicate scoped to a specific class and the first that cannot be evaluated from a single `AnalyzeResponse`/`OverviewSummary`. `mnemosyne-cli ci-check --baseline <BEFORE_HEAP>` runs a `DiffMode::Object` diff once, up front, when the loaded policy contains such a rule, refusing loudly with a structured `object_growth_threshold_requires_baseline` error (exit code 2) when `--baseline` is absent rather than silently skipping. Separately, `core::diff::object::annotate_leak_progression()` matches `ObjectDelta.class_name` against `detect_leaks()` suspects on the after-heap, populating a new additive `ObjectDelta.leak_severity: Option<LeakSeverity>` field, gated behind a new `DiffRequest.cross_reference_leaks: bool` (default `false`) and CLI `diff --mode object --cross-reference-leaks`; the text renderer appends a `[LEAK: <severity>]` suffix to annotated `added`/`retained_changed` lines. MCP wiring for both flags is deferred. See [docs/design/milestone-10-b-object-growth-policy.md](docs/archive/design/milestone-10-b-object-growth-policy.md).
- **MCP workflow suite (M11):** new top-level `core::workflow` module (sibling of `analysis`/`diff`/`policy`/`snapshot`/`mcp`) ships four `WorkflowKind` variants as small orchestration state machines over existing, already-tested primitives -- zero new heap-analysis logic anywhere in this module. `TriageMemoryLeak` (`detect` → `investigate_suspect` → `explain` → `propose_fix` → `complete`) composes `detect_leaks`/`find_all_gc_paths`/`analyze_by_referrer`/AI insight generation; `TuneGc` (`root_kind_breakdown` → `thread_local_review` → `top_retainers` → `complete`) is a diagnostic-only GC-root retention review that never touches a live JVM, its own `describe_workflow` text says so explicitly; `TraverseObjectGraph` (`inspect` ⇄ `choose_direction` → `complete`) is the one kind with a real caller-driven branch point, rejecting a `choose_direction` id that wasn't actually offered by the prior `inspect` step; `CompareSnapshots` (`resolve_snapshots` → `diff` → `complete`) composes `core::snapshot::SnapshotStore` (M9) and `core::diff::run_diff()`/`DiffMode::Object` (M10). `WorkflowStore` mirrors `core::mcp::session::McpSessionStore`'s exact persistence shape (atomic `.tmp`-then-rename write, `schema_version: u32`) -- its third consumer in this crate. `core::mcp::server` registers five new tools -- `describe_workflow`, `start_workflow`, `next_step`, `get_workflow`, `close_workflow` -- mirroring the existing AI-session lifecycle tool shape (`create_ai_session`/`resume_ai_session`/`get_ai_session`/`close_ai_session`/`chat_session`), with four structured error codes (`workflow_not_found`, `workflow_corrupt`, `workflow_step_input_mismatch`, `workflow_already_complete`) through the standard `error_details` envelope. `MNEMOSYNE_WORKFLOW_DIR` overrides the on-disk store root -- no `[workflow].directory` config key shipped, the same env-only pattern `MNEMOSYNE_SNAPSHOT_DIR` already established in M9. See [docs/design/milestone-11-mcp-workflow-suite.md](docs/archive/design/milestone-11-mcp-workflow-suite.md) and [docs/mcp-workflows.md](docs/mcp-workflows.md) (worked transcripts for all four kinds).
- **MAT backend parity completion (M15):** `core::analysis::array_analysis` (`analyze_duplicate_arrays()`, `DuplicateArrayGroup`, optional `ArrayReport` on `AnalyzeResponse`, gated by `enable_duplicate_arrays`) mirrors string duplicate detection for primitive arrays. `HistogramGroupBy::Superclass` groups histograms by immediate superclass via bounded `super_class_id` walk. OQL gains traversal functions, regex `=~`, one-level subqueries, and `UNION` in `core::query` (see Query engine bullet). `core::plugin` ships Phase-2 static registration (`AnalyzerPlugin`, `ReportFormatterPlugin`, `PluginRegistry`, `analyze_heap_with_plugins`, `render_report_with_plugins`, `OutputFormat::Custom(name)`); Phase 3 dynamic loading remains deferred. See [docs/design/milestone-15-mat-backend-parity.md](docs/archive/design/milestone-15-mat-backend-parity.md).
- **Classloader explorer & leak detection (M13):** `core::analysis::classloader` is extended, not replaced. Alongside the pre-existing single-loader `potential_leaks` heuristic (M3 Phase 3), new `detect_duplicate_classes(graph)` groups `graph.classes` by normalized class name and keeps only names declared by 2+ distinct `class_loader_id` values -- MAT's "Duplicate Classes" report shape and the actual defining pattern of the classic Tomcat/Jetty/Spring hot-redeploy leak. `ClassLoaderReport` gains `duplicate_classes: Vec<DuplicateClassGroup>` as a new field; `potential_leaks` is untouched -- both signals ship permanently, neither replaces the other. `ClassLoaderInfo` gains `unique_class_count` and `ancestor_chain: Vec<ObjectId>` (new `resolve_loader_chain()`, bounded depth 16 with a visited-set cycle guard against adversarial/malformed HPROF `parent` cycles), both derived from the same single grouping pass that builds `duplicate_classes`. `core::policy` gains the deep-only `classloader_leak_count` predicate (`core::policy::eval`, threshold on `duplicate_classes.len()`), and `core::mcp::server` gains the standalone `detect_classloader_leaks` tool (mirrors why `diff_heaps` exists as its own tool rather than folding into `analyze_heap`). CLI `analyze --classloaders` (no new flag) prints a new "Duplicate classes across loaders" section (non-empty only) and an "Ancestors" column on the per-loader table. See [docs/design/milestone-13-classloader-explorer.md](docs/archive/design/milestone-13-classloader-explorer.md).
- **Snapshot persistence / parse-once-query-many (M9):** new top-level `core::snapshot` module (sibling of `analysis`/`diff`/`policy`/`report`, not nested under `hprof` or `mcp`) serializes an already-parsed `(ObjectGraph, DominatorTree)` pair to disk so a later invocation can skip the HPROF binary parse entirely. `DominatorTree` gained `Serialize`/`Deserialize` derives (mechanical, no algorithm change). `SnapshotStore` mirrors `core::mcp::session::McpSessionStore`'s exact persistence shape — atomic `.tmp`-then-rename write, `schema_version: u32` convention — and is keyed by heap-file SHA-256, stored as flat `<sha256>.json` files under `dirs::cache_dir()/mnemosyne` (`MNEMOSYNE_SNAPSHOT_DIR` override). `SnapshotStore::load` (silent `snapshot_not_found`/`snapshot_corrupt` only) and `SnapshotStore::find_fresh_for_heap` (silent `Ok(None)` on any staleness, for auto-discovery) are split from `SnapshotStore::load_checked` (loud `snapshot_schema_mismatch`/`snapshot_stale_source`, for explicit `--snapshot <key>` / MCP `snapshot` param usage) — the CLI `mnemosyne snapshot save|load|list|rm` subcommand and additive `--snapshot`/`--refresh` flags on `analyze`/`leaks`/`gc-path`/`inspect`/`query` (new exit codes `10`-`13`) and MCP `open_snapshot`/`list_snapshots` plus an additive `snapshot` param on `analyze_heap`/`parse_heap`/`find_gc_path`/`inspect_object`/`query_heap` all build on this split. M8's analyzer outputs (`ReferrerReport`, `ObjectInspection`, `FrameLocal`s) are deliberately not precomputed into the snapshot payload — they stay on-demand computations over the loaded graph. See [docs/design/milestone-9-snapshot-persistence.md](docs/archive/design/milestone-9-snapshot-persistence.md).
- **Flame graph reporting:** `core::analysis::analyze_heap_with_graph()` now gives deep-mode callers a stable way to retrieve `AnalyzeResponse`, `ObjectGraph`, and `DominatorTree` together without widening the serialized `AnalyzeResponse` contract. `core::report::flamegraph` then collapses those graph internals into dominator, class-hierarchy, or GC-root-path folded stacks and renders SVG through `inferno` 0.11.x (CDDL-1.0), plus folded-stack text and a JSON envelope.
- **GC path helper:** `core::graph::gc_path` uses a triple fallback: (1) full `ObjectGraph` BFS via `trace_on_object_graph()`, (2) budget-limited `GcGraph` parsing, (3) synthetic path generation. Edge labels preserve field names when available.
- **Navigation API:** `core::hprof::object_graph` now exposes `get_object(id)`, `get_references(id)`, and `get_referrers(id)` for programmatic heap exploration.
- **AI insights:** `core::analysis::ai` now supports `rules`, `stub`, and `provider` modes plus chat-turn generation that still returns `AiInsights` / `AiWireExchange` in TOON. `provider` mode uses a small `core::llm` transport for OpenAI-compatible chat-completions endpoints, renders provider instruction sections from `core::prompts` YAML templates (embedded default plus optional override directory), redacts `heap_path` and regex-matched content from the fully rendered outbound prompt via `[ai.privacy]` before external calls, emits opt-in hashed audit metadata for the redacted prompt, applies a minimal `max_tokens` prompt-budget guard, and parses strict TOON responses back into the existing contract, while `rules` remains the default offline-safe path. `core::fix::propose_fix()` preserves the legacy one-argument API, and `core::fix::propose_fix_with_config()` reuses the same provider/privacy path for a one-file, one-snippet AI-backed patch-generation slice with heuristic fallback.
- **Provenance:** `ProvenanceKind`/`ProvenanceMarker` types label synthetic, partial, fallback, and placeholder data across `AnalyzeResponse`, `LeakInsight`, `GcPathResult`, and `FixResponse`. All report formats and CLI commands surface these markers.
- **Output hardening:** HTML reports escape user data to prevent XSS; TOON output escapes control characters. The v0.2.0 core crate layout now groups parsing, graph, analysis, and integration code into dedicated module directories without changing the public API re-exports from `lib.rs`.
- **Validation scaffolding + perf tooling:** Synthetic and real-world HPROF fixture builders (including `HEAP_DUMP_SEGMENT` coverage), the `test-fixtures` cargo feature, optional real-heap-dump validation that skips gracefully when absent, Criterion benches for parser/graph/dominator workloads, the enhanced `scripts/measure_rss.sh` for multi-command RSS capture and ratio reporting, and GitHub Actions workflows now provide deterministic parser inputs and automated workspace validation across 448 passing Rust tests plus targeted UI/Tauri validation.

### M6 closeout delivered
- **Browser UI follow-through:** The Object Inspector can request live references/referrers through `window.__MNEMOSYNE_HEAP_EXPLORER_BRIDGE__`, heap explorer routes resolve selected objects back to leak IDs for cross-navigation into the leak workspace, and the shared frontend now covers the artifact loader, triage dashboard, artifact explorer, heap explorer, and leak workspace.
- **Desktop app (M16):** `tauri/` wraps the shared `ui/` build, injects both pre-M14 host bridges, and exposes native commands for `load_heap`, `unload_heap`, `query_heap`, `get_references`, `get_referrers`, `explain_leak`, `find_gc_path`, `map_to_code`, and `propose_fix`. Tagged-release CI (`build-desktop` job **configured** in `release.yml`) targets Tauri installers (`.msi`/`.exe`, `.dmg`, `.deb`/`.AppImage`/`.rpm`) on post-M16 tags — **unsigned by default** until release signing secrets are configured; Windows launch-tested locally, macOS/Linux not launch-tested; no in-app auto-updater in v1. M14's comparison/workflow bridges and `inspectObject`/`findAllGcPaths` still have no Tauri native-command wiring.
- **Ecosystem/docs:** The repo now includes the user guide, troubleshooting guide, benchmark comparison doc, CI integration guides, example projects, and the plugin/extension system design reference.

### Still in progress (post-M6 follow-on)
- **Desktop signing + M14 bridge wiring (optional follow-up):** M16 `build-desktop` job is configured in `release.yml` for post-M16 tags; tagged CI artifact upload not yet evidenced; default unsigned (no signing secrets configured). M14 comparison/workflow bridges and `inspectObject`/`findAllGcPaths` still lack Tauri native commands.
- **Post-M5 AI follow-through (narrower scope):** Broader conversation/exploration semantics, native local-provider transports beyond OpenAI-compatible endpoints, and streaming only if the current request/response transport proves insufficient.
- **Broader ecosystem follow-through:** docs.rs publication, external community hosting, and apples-to-apples benchmark reruns against external tools remain optional future work rather than hidden incomplete milestone scope.

The sections below describe the intended architecture; status callouts highlight where the current v0.3.0 build diverges so contributors know which pieces still need implementation work.

### Project Structure

The `core` crate now uses grouped module directories rather than a flat `core/src/` file list. Public API re-exports remain in `core/src/lib.rs`, while implementation details are organized by domain:

```text
core/
└── src/
   ├── lib.rs              # Public API re-exports
   ├── config.rs           # Configuration types
   ├── errors.rs           # CoreError types
   ├── hprof/              # HPROF parsing domain
   │   ├── mod.rs
   │   ├── parser.rs       # Streaming summary parser (was heap.rs)
   │   ├── binary_parser.rs # Binary HPROF -> ObjectGraph (was hprof_parser.rs)
   │   ├── tags.rs         # Shared HPROF top-level + sub-record tag constants
   │   ├── object_graph.rs
   │   └── test_fixtures.rs
   ├── graph/              # Object graph analysis domain
   │   ├── mod.rs
   │   ├── dominator.rs    # M9: DominatorTree now derives Serialize/Deserialize
   │   ├── gc_path.rs      # M8: extended with AllPathsRequest / find_all_gc_paths()
   │   └── metrics.rs      # Graph metrics / summaries (was graph.rs)
   ├── analysis/           # Leak detection + AI orchestration
   │   ├── mod.rs
   │   ├── engine.rs       # Analysis engine + analyze_heap_with_graph()
   │   ├── thread.rs       # Thread inspection + stack trace correlation; M8: FrameLocal cross-reference
   │   ├── string_analysis.rs # Duplicate strings + top strings by size
   │   ├── collection.rs   # HashMap/ArrayList/etc. waste inspection
   │   ├── top_instances.rs # Largest-instance ranking
   │   ├── referrers.rs    # M8: group-by-referrer analyzer
   │   ├── inspector.rs    # M8: single-object inspection (ObjectInspection)
   │   ├── classloader.rs  # M3 potential_leaks heuristic; M13: duplicate_classes, unique_class_count, ancestor_chain
   │   └── ai.rs
   ├── diff/               # Heap diff (class-level + M10 object-level)
   │   ├── mod.rs          # DiffMode, DiffRequest, run_diff()
   │   ├── class.rs         # Lifted class-level diff (byte-identical to pre-M10)
   │   └── object/          # Fingerprint-based object identity + diff engine
   │      ├── fingerprint.rs, dominator_chain.rs, field_signature.rs
   │      ├── reference_chain.rs, match_quality.rs, engine.rs, types.rs
   ├── policy/             # CI regression policy engine
   │   ├── mod.rs
   │   ├── eval.rs
   │   ├── input.rs
   │   ├── result.rs
   │   └── render/         # text/json/junit/github-actions outputs
   ├── mapper/             # Source code mapping
   │   ├── mod.rs
   │   └── source.rs       # Was mapper.rs
   ├── report/             # Report rendering
   │   ├── mod.rs
   │   ├── renderer.rs     # Analyze-report rendering (was report.rs)
   │   ├── inspect/         # M8: mnemosyne inspect renderer family
   │   │   ├── mod.rs, text.rs, json.rs, toon.rs
   │   └── flamegraph/     # Flame graph rendering + folded-stack projection
   │      ├── mod.rs
   │      ├── types.rs
   │      ├── budget.rs
   │      ├── collapse/    # dominator/class_hierarchy/gc_root_path
   │      └── render/      # svg/folded-stack/json outputs
   ├── fix/                # Fix generation
   │   ├── mod.rs
   │   └── generator.rs    # Was fix.rs
   ├── snapshot/           # M9: parse-once-query-many snapshot cache
   │   └── mod.rs          # SnapshotManifest, SnapshotPayload, SnapshotStore
   ├── workflow/           # M11: stateful MCP workflow orchestration
   │   ├── mod.rs           # WorkflowKind, WorkflowState, WorkflowStore (3rd
   │   │                    # McpSessionStore-shaped store), describe()/start()/advance()
   │   ├── triage_memory_leak.rs
   │   ├── tune_gc.rs
   │   ├── traverse_object_graph.rs
   │   └── compare_snapshots.rs
   └── mcp/                # MCP server
      ├── mod.rs
      ├── session.rs       # McpSessionStore -- M9's snapshot/mod.rs and M11's
      │                    # workflow/mod.rs both mirror its atomic-write +
      │                    # schema-versioning shape exactly
      └── server.rs       # Was mcp.rs; M9: open_snapshot/list_snapshots + snapshot
                           # param; M11: describe_workflow/start_workflow/next_step/
                           # get_workflow/close_workflow tool registration
```

## Browser-First UI Layer

> **Status (Sep 2026):** Shipped as M4, with M6's live-reference/cross-navigation/Tauri-scaffold follow-through, and now M14's UI backend-parity + AI-native redesign: every M8/M9/M10/M13 backend capability that lacked a browser surface now has one (comparison basket, object-inspector chip navigation, GC-path multi-view, referrer/classloader/thread panels, cached-snapshot picker), plus a new AI-guided landing layer built on M11's workflow suite. This section was last substantially updated at M6 and had drifted from the real M14 route/feature-area additions until this pass.

The `ui/` directory is a browser-first React frontend built with TypeScript and Bun. It is the primary graphical interface for Mnemosyne and is independent of the Rust CLI — it reads pre-generated JSON analysis artifacts and optionally connects to a host-side bridge for live detail. Per the project's explicit "don't dumb down the product" constraint from M14's brainstorming session, the AI-guided landing is an *accelerator* layered on top of the existing power-user surface, never a replacement for it — every power route stays one click away via the persistent `TopNav`.

### Route Map

Matches `ui/src/app/router.tsx` exactly.

| Route | Surface | Data source |
|-------|---------|-------------|
| `/` | AI-guided landing — artifact drop (unchanged since M4) + triage summary card, natural-language input bar, workflow cards, recent-heaps picker, persistent power-route nav (M14) | Artifact + Workflow Bridge |
| `/dashboard` | Triage dashboard — summary strip, leak table, histogram panel, graph metrics | Artifact |
| `/artifacts/explorer` | Artifact explorer — histogram explorer, analyzer rail, bucket detail, referrer panel, classloader panel (M14) | Artifact |
| `/compare` | Comparison basket — pick two artifacts/snapshots, ranked added/removed/retained-changed tables with a match-quality badge (M14) | Artifact (file) + Comparison Bridge |
| `/heap-explorer/dominators` | Dominator tree browser — retained-size explorer | Artifact |
| `/heap-explorer/object-inspector` | Object inspector — field values, dominator detail, live refs/referrers/dominator context as navigation chips (M14) | Artifact + Bridge |
| `/heap-explorer/query-console` | OQL query console — runs `query_heap` via host bridge | Bridge |
| `/heap-explorer/threads` | Thread explorer — per-thread stacks with per-frame local-variable tables (M14) | Artifact |
| `/leaks/:leakId/overview` | Leak overview — suspect summary backed by artifact | Artifact |
| `/leaks/:leakId/explain` | AI explanation — routed through host bridge when available | Bridge |
| `/leaks/:leakId/gc-path` | GC path visualizer — bridge-backed with object-target recall; multi-path list + truncation notice when the bridge supports `findAllGcPaths` (M14) | Bridge |
| `/leaks/:leakId/source-map` | Source mapping — bridge-backed | Bridge |
| `/leaks/:leakId/fix` | Fix suggestions — bridge-backed | Bridge |

### Feature Areas

Matches the current `ui/src/features/` tree exactly.

```text
ui/src/features/
├── artifact-loader/      # Drop zone, artifact parsing, artifact Zustand store; hosts the M14 guided landing + TopNav on "/"
├── dashboard/            # Triage dashboard components and dashboard store
├── artifact-explorer/    # Histogram explorer, analyzer rail, bucket detail, referrer panel (M14), classloader panel (M14)
├── heap-explorer/        # Dominator/object/query/thread pages + cross-nav actions; object-inspector chip navigation (M14)
├── leak-workspace/       # Leak workspace layout, subpages, live-detail bridge; GC-path multi-view (M14)
├── comparison/           # M14: /compare route — picker, match-quality badge, added/removed/retained-changed tables, comparison-store.ts
└── workflow-landing/     # M14: AI-guided landing composition — triage summary card, natural-language input bar + router, workflow cards, recent-heaps list
```

### Host Bridge Contract

Four optional host bridges can be injected by a Tauri or Electron wrapper (or MCP-backed local server), each an independent global rather than one shared bridge, since each is scoped to a genuinely different unit of work (one loaded heap, one leak, a before/after snapshot pair, or cross-cutting workflow/snapshot-cache orchestration that doesn't fit any of those shapes):

- `window.__MNEMOSYNE_HEAP_EXPLORER_BRIDGE__` — `queryHeap`, `getReferences`, `getReferrers`, and (M14) `inspectObject(objectId, retainFieldData?)`
- `window.__MNEMOSYNE_LEAK_WORKSPACE_BRIDGE__` — `explainLeak`, `findGcPath`, `mapToCode`, `proposeFix`, and (M14) `findAllGcPaths(objectId, maxPaths?)`
- `window.__MNEMOSYNE_COMPARISON_BRIDGE__` (M14, new) — `diffObjects(beforeKey, afterKey, options)`, backing the `/compare` route's live-diff path (loading a precomputed `diff --mode object --format json` file remains the primary, bridge-free path)
- `window.__MNEMOSYNE_WORKFLOW_BRIDGE__` (M14, new) — `describeWorkflow(kind)`, `startWorkflow(kind, params)`, `nextStep(workflowId, input)`, `listSnapshots()`, backing the guided landing's triage card, workflow cards, and recent-heaps list

The `tauri/` scaffold currently injects only the first two bridges (`tauri/src/bridge.ts` / `tauri/src/commands.rs`); the M14 comparison and workflow bridges, and the `inspectObject`/`findAllGcPaths` methods on the two original bridges, have no Tauri native-command equivalent yet — wiring them is scoped to M16 (desktop packaging) rather than this milestone, per M14's own explicit scope cap.

When a bridge or a specific optional method is absent, affected panels render explicit `unavailable` states instead of synthetic placeholders — this holds for every method on every bridge, old and new alike. Artifact-backed panels (dashboard, artifact explorer including the M14 referrer/classloader panels, the M14 thread explorer) always work without any bridge at all.

### Architecture Diagram

```mermaid
flowchart TD
    HD[".hprof Heap Dump"]

    subgraph CLI["CLI  (mnemosyne-cli)"]
         CMDS["parse · leaks · analyze · ci-check · flamegraph\ndiff · map · gc-path · query\nexplain · chat · fix · serve · config"]
    end

    subgraph Core["Core Library  (mnemosyne-core)"]
        PARSER["HPROF Parser\ncore::hprof"]
        GRAPH["Object Graph + Dominators\ncore::graph"]
        ANALYSIS["Analysis Engine\ncore::analysis"]
      POLICY["Policy Engine\ncore::policy"]
        AI["AI Insights\ncore::analysis::ai"]
        MCP["MCP Server\ncore::mcp"]
        REPORT["Report Generator\ncore::report"]
        PARSER --> GRAPH --> ANALYSIS --> AI
        ANALYSIS --> REPORT
      PARSER --> POLICY
      ANALYSIS --> POLICY
        ANALYSIS --> MCP
    end

    subgraph UI["Browser-First UI  (ui/)"]
        LOADER["Artifact Loader\n+ AI-Guided Landing (M14)"]
        DASH["Triage Dashboard"]
        AE["Artifact Explorer\n+ Referrer/Classloader panels (M14)"]
        HE["Heap Explorer\n+ Thread view (M14)"]
        LW["Leak Workspace\n+ GC-path multi-view (M14)"]
        CMP["Comparison Basket (M14)"]
    end

    subgraph External["External"]
        LLM["AI Provider\n(OpenAI / Anthropic / Local)"]
        MCPC["MCP Clients\n(VS Code · Cursor · JetBrains)"]
    end

    HD -->|"hprof input"| CLI
    CLI --> Core
    Core -->|"JSON artifact\n--format json --output-file"| LOADER
    LOADER --> DASH & AE & HE & LW & CMP
    AI -->|"provider call"| LLM
    MCP --> MCPC
    MCP -->|"window bridge\n(optional)"| LW & HE & CMP & LOADER
```

> **Note:** `resources/architecture-overview.svg` and `resources/architecture.svg` are pre-rendered Mermaid exports that predate the UI layer. The diagram above is the authoritative current architecture. The SVG files can be regenerated from a Mermaid source if needed for export.

Repository-level performance tooling now lives alongside the core crate: `core/benches/` holds Criterion benchmarks for parser throughput, graph construction, and dominator computation, while `scripts/measure_rss.sh` profiles `parse`, `analyze`, and `leaks`, computes RSS:dump ratios, and falls back to `/proc/PID/status` VmHWM sampling when `/usr/bin/time` is unavailable so the M3 memory-scaling decision can be grounded in measurements rather than assumptions.

## System Architecture Overview (Layered Design)

Mnemosyne's architecture is organized into clear layers, separating the concerns of user interaction, orchestration, analysis, and external integration. This layered design improves maintainability and allows independent evolution of components (for example, swapping the AI backend or parser without affecting other parts). Below is a high-level overview of the system structure:

```
┌─────────────────────────────────────────────────────────────────────────┐
│                        PRESENTATION LAYER                               │
│                                                                         │
│  ┌────────────────────────┐       ┌─────────────────────────────────┐  │
│  │    CLI  (clap-based)   │       │ MCP Server (stdio JSON lines)  │  │
│  │ parse · leaks · analyze│       │ list_tools · parse_heap        │  │
│  │ ci-check · flamegraph  │       │ detect_leaks · analyze_heap    │  │
│  │ diff · map · fix       │       │ query_heap · map_to_code       │  │
│  │ query · gc-path · serve│       │ find_gc_path · explain_leak    │  │
│  │ chat · explain · config│       │ create_ai_session ·            │  │
│  │ --format text|md|html  │       │ resume_ai_session ·            │  │
│  │   |toon|json           │       │ get_ai_session ·               │  │
│  │                        │       │ close_ai_session ·             │  │
│  │                        │       │ chat_session · propose_fix     │  │
│  └───────────┬────────────┘       └──────────────┬──────────────────┘  │
│              │                                   │                      │
└──────────────┼───────────────────────────────────┼──────────────────────┘
               │        Shared Core API            │
               │   (lib.rs public re-exports)      │
               └──────────────┬────────────────────┘
                              │
┌─────────────────────────────┼───────────────────────────────────────────┐
│                       CONTROL LAYER                                     │
│                                                                         │
│  ┌──────────────────────────┴────────────────────────────────────────┐  │
│  │                    Orchestration  (lib.rs)                        │  │
│  │  analyze_heap()  detect_leaks()  find_gc_path()  propose_fix()   │  │
│  │  parse_heap()    parse_hprof()   diff_heaps()    map_to_code()   │  │
│  └──────┬──────────────┬──────────────────┬──────────────┬──────────┘  │
│         │              │                  │              │              │
└─────────┼──────────────┼──────────────────┼──────────────┼──────────────┘
          │              │                  │              │
┌─────────┼──────────────┼──────────────────┼──────────────┼──────────────┐
│         │         ANALYSIS LAYER          │              │              │
│         ▼              ▼                  ▼              ▼              │
│  ┌──────────────┐ ┌──────────────┐ ┌──────────────┐ ┌──────────────┐  │
│  │  hprof/      │ │  graph/      │ │  analysis/   │ │  mapper/     │  │
│  │              │ │              │ │              │ │  source.rs   │  │
│  │ parser.rs    │ │ dominator.rs │ │ engine.rs    │ │  (Java/Kt    │  │
│  │  (streaming  │ │  (Lengauer-  │ │  (leak det.  │ │   git blame) │  │
│  │   summary)   │ │   Tarjan     │ │   heap anal.)│ │              │  │
│  │              │ │   retained)  │ │              │ ├──────────────┤  │
│  │ binary_      │ │              │ │ ai.rs        │ │  fix/        │  │
│  │  parser.rs   │ │ gc_path.rs   │ │  (rules/stub │ │  generator   │  │
│  │  (object     │ │  (BFS +      │ │   /provider  │ │  .rs         │  │
│  │   graph)     │ │   fallback)  │ │   AI)        │ │  (template + │  │
│  │              │ │              │ │              │ │   provider-  │  │
│  │              │ │              │ │              │ │   backed fix)│  │
│  │ object_      │ │ metrics.rs   │ └──────────────┘ │              │  │
│  │  graph.rs    │ │  (graph      │                   ├──────────────┤  │
│  │  (model)     │ │   summaries) │                   │  report/     │  │
│  │              │ └──────────────┘                   │  renderer.rs │  │
│  │ test_        │                                    │  (Text, Md,  │  │
│  │  fixtures.rs │                                    │   HTML, TOON,│  │
│  └──────────────┘                                    │   JSON)      │  │
│                                                      └──────────────┘  │
│                                                                         │
│  ┌──────────────────────────────────────────────────────────────────┐  │
│  │                   Cross-Cutting Concerns                         │  │
│  │  config.rs (AppConfig, AiConfig, ParserConfig, AnalysisConfig)  │  │
│  │  errors.rs (CoreError, CoreResult)                               │  │
│  │  ProvenanceKind / ProvenanceMarker  (Synthetic|Partial|Fallback  │  │
│  │                                      |Placeholder)               │  │
│  └──────────────────────────────────────────────────────────────────┘  │
└─────────────────────────────────────────────────────────────────────────┘
          │
┌─────────┼───────────────────────────────────────────────────────────────┐
│         │           INTEGRATION LAYER                                   │
│         ▼                                                               │
│  ┌──────────────────────┐  ┌────────────────────────────────────────┐  │
│  │  LLM Backend         │  │  External Systems                     │  │
│  │  (OpenAI-compatible  │  │  • File I/O  (HPROF dumps, reports)   │  │
│  │   / Anthropic /      │  │  • Git       (blame, commit lookup)   │  │
│  │   local providers)   │  │  • IDE       (MCP ↔ VS Code/Cursor/  │  │
│  │                      │  │               Zed/JetBrains/ChatGPT) │  │
│  └──────────────────────┘  │  • CI/CD     (JSON/TOON consumption)  │  │
│                            └────────────────────────────────────────┘  │
└─────────────────────────────────────────────────────────────────────────┘
```

### Layer Responsibilities:

**Presentation Layer**: The CLI is the entry point, handling user input (CLI arguments, commands) and displaying output or saving reports.

**Control Layer**: The Master Control Program (MCP) is the coordinator that manages the overall workflow. It invokes parsing, triggers AI analysis, and consolidates results for reporting.

**Analysis Layer**: The core logic resides here. The Heap Dump Parser processes the raw heap dump efficiently in Rust, extracting key information. The AI Analysis Engine formulates questions/tasks for the AI and interprets its responses. The Report Generator formats the final analysis for the user.

**Integration Layer**: External services and extension points. For example, the LLM API module integrates with an AI service (e.g. OpenAI's GPT-4 or a local model) to get insights. Other integration points (like CI or IDE plugins) could also interface at this layer.

This layered architecture ensures that each concern (UI, orchestration, analysis, AI integration) can be developed and tested in isolation. It also makes it easier to swap out layers (for instance, using a different AI model or adding a GUI on top of the CLI) without rewriting the entire system.

## Component Breakdown

Mnemosyne is divided into modular components, each with a focused responsibility. Below is a breakdown of all major components and their roles in the system:

### 1. Command-Line Interface (CLI)

The CLI is the user-facing component: it parses command-line arguments and provides commands such as `mnemosyne analyze <heapdump>`, `mnemosyne diff <before> <after>`, or `mnemosyne config`. Responsibilities include:

**Argument Parsing & Config**: Reading options (e.g. output format selection, AI model settings, filters) – likely using a crate like clap for ergonomic CLI design.

**User Commands**: Handling shipped subcommands for different actions: `parse`, `leaks`, `analyze`, `ci-check`, `diff`, `map`, `query`, `gc-path`, `explain`, `chat`, `fix`, `serve`, and `config`.

**Triggering Workflow**: After parsing inputs, the CLI invokes the MCP to perform the requested operation. It essentially hands off control along with user-provided parameters (file path, config flags).

**Output & UX**: Once results are ready, the CLI presents them to the user. This could mean printing a human-readable report to stdout, writing a Markdown file, or emitting TOON (our compact Token-Oriented Outline Notation) to stdout via `--format toon`. The CLI ensures the output is accessible (with coloring or section headers in terminal output, etc.).

**Rationale**: Keeping the CLI logic separate means the core analysis can be reused in other contexts (for example, as a library or in a service). The CLI is thin – it mainly delegates to the MCP and then formats output back to the user.

> **Status (Apr 2026):** The clap-based CLI is fully wired with `--output-file` on `analyze`, `--output` on `ci-check`, `--format` selection for both analysis and policy-gating surfaces (`text/markdown/html/toon/json` plus policy `text/json/junit/github-actions`), provenance display for `leaks`/`gc-path`/`fix` output, and a CLI-first `chat` command for bounded leak-focused follow-up. Richer progress UI and non-CLI conversation surfaces remain future work.

### 2. Master Control Program (Orchestrator - MCP)

The Master Control Program (MCP) is the brain of Mnemosyne's runtime. It orchestrates the end-to-end flow of data through the system:

**Initialization**: Validates inputs (e.g. checks that the heap dump file is accessible) and loads any necessary configuration (like API keys for the AI, analysis task definitions, etc.).

**Coordinating Modules**: Calls the Heap Dump Parser to process the dump and waits for the structured data results. It then passes the parsed data to the AI Analysis Engine for further interpretation.

**Workflow Management**: Ensures the steps occur in order, and handles errors at each stage (e.g. if parsing fails or the AI call encounters an error, MCP catches it and instructs the Reporter to output an error message or partial results).

**Data Passing**: Acts as the intermediary carrying data from one component to another. For example, it collects the summary statistics from the Parser and feeds those into the Analyzer. After analysis, it collects AI findings and passes them into the Report Generator.

**Configuration of Analysis**: The MCP can apply user-specified settings to the analysis. For instance, if the user wants to skip certain expensive analyses or use a local AI model, MCP adjusts the behavior of downstream components accordingly (e.g. toggling off the AI step or choosing a different LLM backend).

**Concurrency & Performance**: Since it's written in Rust, MCP can leverage async (Tokio) to run independent tasks in parallel where appropriate. For example, parsing might be I/O bound, and multiple analysis prompts could be sent to the AI concurrently. Rust's efficiency and concurrency primitives help ensure the orchestration has minimal overhead.

In essence, MCP is the central controller ensuring that Mnemosyne's components work together smoothly. This separation allows the parsing and analysis logic to remain focused, while MCP handles the sequencing and integration of results.

### 3. Heap Dump Parser (Data Collector)

The Heap Dump Parser is the component responsible for reading the JVM heap dump file (typically in `.hprof` format) and extracting meaningful data. Implemented in Rust, it emphasizes performance and low memory usage:

**Streaming Parse**: The parser processes the heap dump in a streaming fashion (without loading the entire file in memory). `core::hprof::parser` uses sequential buffered reads for summary-level record stats, `core::hprof::overview` now performs bounded-memory class-resolved streaming triage for overview mode, and `core::hprof::binary_parser` performs the deeper binary HPROF pass that builds the in-memory `ObjectGraph` used by graph-backed analysis.

**Data Extraction**: As it parses, it gathers key metrics and structures:
- **Class Histogram**: A list of classes with their instance counts and total memory usage (so we know top memory consumers).
- **Largest Objects**: Identification of individual objects consuming the most memory (by size).
- **Strings Table**: Perhaps a list of all distinct Strings in the heap (useful for spotting duplicate string issues).
- **Retained Sizes**: `analyze_heap()` and `detect_leaks()` now compute retained sizes from the dominator tree when full object-graph parsing succeeds; remaining lighter-weight paths are mainly summary-oriented surfaces such as diffing.
- **Basic Heap Stats**: Total heap size, number of objects, primitive arrays vs object arrays counts, etc.

**Output Data Format**: The parser outputs a structured representation of the heap summary. This could be in memory (Rust data structures) or serialized (like JSON) if needed. For example, an in-memory model might consist of a list of classes with their counts/sizes, a list of significant objects, and references to relationships (a simplified object graph for leak analysis).

**Performance & Efficiency**: Written in Rust for speed and safety, it avoids GC pauses and can handle large files efficiently. Memory usage is kept low (only necessary info is stored) to ensure even multi-GB dumps can be processed on moderate machines. The parser might use multithreading for certain tasks (e.g., parallel processing of distinct segments of the dump file if feasible).

**Modularity**: The parsing logic is isolated, so improvements (like supporting alternative dump formats or adding new extraction metrics) can be made independently. It is also possible to use the parser as a standalone library (without the AI analysis) if someone just needs raw heap statistics.

By the end of this stage, Mnemosyne has a concise "snapshot" of the heap's contents. This snapshot is then handed to the AI analysis component for deeper insight.

> **Status (Apr 2026):** Mnemosyne now has a dual-path analysis story inside `core::hprof/`: `binary_parser.rs` drives the deep object-graph path used by `analyze_heap()`, `detect_leaks()`, and `gc-path`, while `overview.rs` drives the bounded-memory overview path used for large-dump triage. The older `parser.rs` record scanner still powers lightweight summary parsing.

### 4. AI Analysis Engine (Insight Generator)

The AI Analysis Engine is what makes Mnemosyne "AI-powered." It takes the structured data from the parser and formulates high-level insights using an LLM. This component handles creating prompts for the AI, sending them, and interpreting responses:

**Task Formulation**: The engine defines a set of analysis tasks or questions to ask the AI. For example:
- "Identify any classes that might be leaking (e.g., growing unbounded). Here is the class histogram…"
- "Analyze the string data to see if many duplicate strings exist that could be interned."
- "Summarize the top memory consumers and what they might represent in the application (e.g., caches, large buffers, etc.)."

If multiple tasks are needed, they can be defined in a data-driven way (e.g. a YAML or JSON file listing prompts and what data to inject), similar to how KCPilot uses YAML definitions for extensibility. This allows adding new analysis queries without code changes – a powerful extension mechanism.

**Context Injection**: For each task, the engine prepares a prompt with context. It may take portions of the parsed data (like the top N classes by memory, or the details of the largest objects) and embed that into the prompt template. For example, a prompt might include a truncated class histogram or specific object details, so the LLM has the relevant facts to analyze.

**LLM Invocation**: The engine uses the LLM Integration module to call the AI. It sends the prepared prompt (possibly using a system or user message via an API) and waits for the model's answer. The tasks could be run sequentially or in parallel if independent. The LLM's answers are expected to be in a structured or easily parseable format (possibly instructing the LLM to respond in JSON or a fixed schema, to simplify parsing of results).

**Result Interpretation**: Upon receiving the LLM's response, the engine interprets it. If the model was asked to output JSON with findings, the engine will parse that JSON. For example, the AI might return something like: `{'suspected_leaks': ['com.example.FooCache'], 'duplicate_strings': 12000, 'insights': 'The application retains a large cache of Foo objects…'}`. The engine validates and cleans this data.

**Error Handling & Fallbacks**: The engine also handles cases where the AI might not return a usable answer (e.g., if the response is too vague or not structured as expected). It could retry with a simplified prompt or ultimately return an informational message that AI analysis was inconclusive. The design also allows running in a no-AI mode where the engine falls back to rule-based analysis if no LLM is available, ensuring the tool still provides value in offline or secure environments (this could simply skip AI insights and just output the raw stats with some heuristics).

**Extensibility**: New analysis tasks can be added over time as new memory anti-patterns are identified. Because prompts and task definitions are externalized (in config files or easily editable structures), developers can introduce additional AI queries (for example, analyzing thread stacks alongside the heap, or checking for specific objects known to cause trouble in certain frameworks). This modularity follows the approach of treating tasks as data that can be loaded, similar to how KCPilot lets users add tasks via YAML.

Overall, the AI Analysis Engine transforms raw data into expert insights. It's like having a knowledgeable assistant review the heap dump and point out "interesting" things. By scripting these inquiries, Mnemosyne can provide a rich analysis that goes beyond what traditional tools offer, which often require the developer to manually deduce issues from raw statistics.

> **Status (Apr 2026):** The current alpha build supports deterministic `rules`, compatibility `stub`, and provider-backed AI execution while preserving the stable `AiInsights` / `AiWireExchange` contract. A CLI-first `chat` flow reuses the same AI pipeline for bounded leak-focused follow-up, `fix` / `propose_fix` add an AI-backed one-file / one-snippet patch-generation slice with heuristic fallback, and the MCP server now persists heap-bound AI sessions for resumed chat/explain/fix follow-up.

> **Closeout note (Apr 2026):** This completes the approved M5 milestone scope. Remaining AI follow-on work is narrower: broader conversation/exploration semantics, native local-provider transports beyond OpenAI-compatible local endpoints, and streaming only if later validation shows the current request/response transport is insufficient.

### 5. LLM Integration Module (AI Service Connector)

This component handles the shipped connection to external AI models or services through a small request/response completion layer:

**Completion API**: `core::llm` exposes `LlmCompletionRequest`, `LlmCompletionResponse`, and `complete()`. The AI analysis layer builds a prompt, calls `complete()`, and receives one full response body back.

**Configurable Providers**: Through configuration, users can specify provider mode and model settings. Runtime support today is `openai`, `anthropic`, and `local`, where `local` means an OpenAI-compatible endpoint supplied via `ai.endpoint`. The default path is still offline-safe: AI is disabled by default and `AiMode::Rules` is the default mode when AI is enabled.

**Provider Dispatch**: `complete()` dispatches to an OpenAI-compatible chat-completions request for both `openai` and `local`, and to Anthropic's messages API for `anthropic`.

**Transport Model**: The current implementation is a blocking request/response transport. It does not expose a trait-based streaming abstraction in `core::llm`; streaming remains future follow-on only if later validation shows the shipped transport is insufficient.

**Security & Privacy**: Because heap dumps can contain sensitive information (like user data in memory), the integration module will document what data it might send to the AI. By default, Mnemosyne might redact or truncate extremely sensitive content before calling the API. The design also encourages the AI prompts to focus on statistical summaries and not raw data dumps, minimizing exposure of any one piece of sensitive data.

**Fallbacks**: Provider failures surface through the shared `CoreError` path so higher layers can report timeouts and provider errors without changing the stable `AiInsights` / `AiWireExchange` contracts.

In summary, the LLM Integration is the bridge between Mnemosyne and the AI. By isolating this, we make it easy to update the tool as AI technology evolves (e.g., switching to a new API or adding support for an on-prem LLM) without affecting the rest of the system. This design choice follows a flexible approach seen in similar tools like KCPilot, which abstracts LLM communication and anticipates future model integrations.

> **Status (Apr 2026):** `core::llm` now backs real OpenAI-compatible cloud execution, OpenAI-compatible local endpoints, and Anthropic provider execution through the shipped blocking completion path. Prompt-template overrides, provider-mode redaction, hashed audit logging, a minimal prompt-budget guard, and persisted MCP AI sessions are in place. Native non-OpenAI-compatible local transports, plus streaming if the transport proves it necessary, remain open work.

### 6. Report Generator (Output Formatter)

The final component takes all the gathered information – raw data from the parser and insights from the AI – and produces a coherent report or export artifact for the user. The Report Generator focuses on presenting results clearly and in the requested format:

**Terminal Report**: By default, Mnemosyne can print a nicely formatted summary to the console. This includes sections like "Top 10 Memory-Consuming Classes", "Suspected Memory Leaks", "Duplicated Strings Summary", etc., with ASCII tables or bullet points. Important items can be highlighted (using ANSI colors) – e.g. red for critical issues, yellow for warnings, green for OK – to draw attention to potential problems (if the terminal supports it).

**Markdown Report**: For deeper analysis or sharing, the tool can emit a Markdown report (optionally as a file). This README-like output would contain the same sections with simple Markdown tables or lists. The idea is that a developer can attach this report to a ticket or commit, and others can read it easily. It could even include an embedded ASCII/mermaid diagram for memory structure if relevant (or reference to external charts).

**JSON Output**: When integration with automation is needed, a JSON output mode allows the results to be machine-readable. This is useful for CI pipelines or automated regression tests: for example, a script could run Mnemosyne after a load test and parse the JSON to decide if the number of certain objects exceeds a threshold (indicating a leak). The JSON would contain structured data like the class histogram, and any flags like `suspected_leak: true` for particular classes or objects.

**Flame Graph Exports**: The dedicated `mnemosyne flamegraph` surface also lives under `core::report`. It consumes graph-backed deep analysis through `analyze_heap_with_graph()`, collapses that data into folded stacks, and renders either interactive SVG via `inferno` 0.11.x (CDDL-1.0), plain folded-stack text, or a JSON envelope with `{ tool, subcommand, version, strategy, total_weight, truncated_to_other, frame_count, stacks }`. That makes the visualization pipeline reusable without teaching the main `AnalyzeResponse` renderer about flamegraph-specific formats.

**Severity Levels**: The report tags findings with severity levels (informational, low, medium, high, critical). For instance, a minor uptick in memory usage might be informational, whereas an outright memory leak pattern is critical. These levels can be used to filter output (e.g., "show only high severity issues") and help prioritize attention.

**Contextual Details**: Where possible, the report provides context for each finding. For example, if it flags a class `com.example.FooCache` as a leak suspect, it might include a line like: "Suspected leak: FooCache -> FooItem[] retains ~500MB (500k instances) – possibly an unbounded cache that never clears." This combines data from the parser with insight from the AI in a readable sentence or two. The report generator's job is to assemble such sentences from the pieces given by the analysis engine.

**Formatting and Styles**: The code in this module is responsible for aligning tables, truncating or abbreviating excessively long class names or field data, and ensuring the output is clean. It may also manage saving the report to a file if requested, handling file I/O errors gracefully.

Because the Report Generator is modular, adding a new output format later (say, direct Slack message formatting, or a richer GUI artifact) remains straightforward. We simply plug in a new formatter without disturbing the core logic. The current implementation now covers analyze-report text/Markdown/HTML/TOON/JSON plus flamegraph SVG/folded-stack/JSON.

> **Status (Apr 2026):** Text, Markdown, HTML, TOON, and JSON analyze reports are rendered via the shared `render_report` helper with `--output-file` support, and `core::report::flamegraph` now adds SVG/folded-stack/JSON flamegraph exports through `mnemosyne-cli flamegraph`. HTML output is XSS-hardened; TOON values are properly escaped; flamegraph SVG is rendered through `inferno` 0.11.x (CDDL-1.0). GUI embedding of those artifacts remains future work.

## Execution Flow (from CLI to AI and Back)

```
 User
  │
  ▼
┌──────────────────────┐
│  1. CLI / MCP Entry  │  parse args, load config, validate input
└──────────┬───────────┘
           │
           ▼
┌──────────────────────┐
│  2. Heap Dump Parse  │  parser.rs (summary)  OR  binary_parser.rs (full graph)
│     ┌────────────┐   │
│     │ HeapSummary│   │  ← streaming summary: record histogram, class stats
│     ├────────────┤   │
│     │ObjectGraph │   │  ← full graph: objects, refs, classes, GC roots
│     └────────────┘   │
└──────────┬───────────┘
           │
           ▼
┌──────────────────────┐
│  3. Graph Analysis   │  dominator tree → retained sizes → leak ranking
│     (if graph avail) │  GC root path BFS → edge labels
│                      │  Falls back to heuristics w/ provenance markers
└──────────┬───────────┘
           │
           ▼
┌──────────────────────┐
│  4. AI Insights      │  rules / stub / provider TOON pipeline
│     + Chat Turns     │  CLI-first chat reuses the same contract
└──────────┬───────────┘
           │
           ▼
┌──────────────────────┐
│  5. Report / Output  │  Text │ Markdown │ HTML │ TOON │ JSON
│     + Provenance     │  --output-file or stdout
│                      │  ProvenanceKind markers on every surface
└──────────┬───────────┘
           │
           ▼
 User / CI / MCP client
```

This section describes how all the components work together during a typical run of Mnemosyne. The following is the execution flow for the primary use case – analyzing a heap dump via the CLI:

1. **User Invokes CLI**: A developer runs the tool in a terminal, for example:
   ```bash
   $ mnemosyne analyze ~/dumps/heapdump.hprof -o report.md --max-classes 50
   ```
   This command tells Mnemosyne to analyze the given heap dump file, output a Markdown report, and (in this hypothetical example) limit to the top 50 classes in the report.

2. **CLI Argument Processing**: The CLI parses the arguments (`analyze` command, file path, options). It checks that the file exists and loads any config (like API keys from env vars or config file). Then it prints a brief confirmation (e.g., "Analyzing heapdump.hprof...") and calls into the MCP to start the process.

3. **Heap Dump Parsing**: The MCP invokes the Heap Dump Parser module, providing the file path and any relevant settings (like maybe a filter to ignore certain package patterns, etc.). The parser begins streaming through the file, emitting progress (which MCP/CLI might use to show a progress bar).

   As the parser runs, it builds the heap summary: class histogram, big objects list, etc. For a large dump, this could take some time, but thanks to the efficient Rust implementation it avoids excessive memory use.

   Once complete, the parser returns a data structure (or writes to a temp file which is then loaded) containing the extracted information. For example, an in-memory representation might be a struct with fields: `classes: Vec<ClassSummary>`, `strings: Vec<StringEntry>`, `total_heap_size: u64`, etc. The MCP receives this.

4. **AI Analysis Phase**: The MCP now calls the AI Analysis Engine, providing it with the parsed heap data. The engine determines which analysis tasks to perform. By default, it might have a set of prompts for common issues (leaks, duplicates, etc.).

   **Prompt Preparation**: The engine prepares the prompt(s) by inserting relevant data. For instance, it might take the top 10 classes by retained size and format them into a brief summary in the prompt, asking the AI if any look like leak candidates. It might also prepare another prompt summarizing string statistics to ask if string deduplication is needed.

   **AI Request**: For each prompt, the engine calls the LLM Integration module, which sends the request to the configured LLM (e.g., OpenAI GPT-4) over the network. The requests include the prompt and perhaps instructions for the response format (like "Respond with JSON containing your findings").

   **AI Response**: The LLM processes the prompt and returns a response. Suppose the question was "Do you see any memory leak suspects?", the LLM might return: "Yes, class FooCache$Item with 1,000,000 instances (500 MB) appears to be accumulating without release." plus some reasoning.

   **Result Processing**: The Analysis Engine takes the LLM's output. If it's in natural language, it might convert it into a more structured internal form (or the prompt was crafted to already be structured). It then collects all the AI findings (possibly from multiple prompts/tasks) into a consolidated analysis result object.

   This phase might involve multiple round-trips to the AI. The engine may run tasks serially or concurrently depending on design (taking care to respect API limits).

5. **Collating Results**: The MCP receives the results from the Analysis Engine – which now include both raw data (from the parser) and insights (from the AI). MCP merges these as needed and passes them to the Report Generator.

   For example, MCP might pair up raw stats with AI comments: the parser gave a list of classes with counts, and the AI flagged one of them as a leak suspect. MCP could annotate that class entry with the AI's note before handing off to the reporter.

6. **Report Generation**: The Report Generator formats the final output. Based on user options, it might do multiple things:
   - It generates a Markdown report file (`report.md`) with full details. This could include sections like Introduction, Heap Overview (total objects, total size), Top Classes, Analysis Insights, etc. Each section combines the stats and AI commentary.
   - It also prints a brief summary to the terminal (since the user didn't specify `--quiet`). For example: "Analysis complete. 1 potential leak detected (FooCache$Item holding ~500MB). See report.md for full details." This gives immediate feedback in the console.
   - If JSON output was requested, instead it would output a JSON blob to stdout or to the specified file.

7. **Completion**: The CLI exits, returning control to the user. The user can now open the Markdown report to read the in-depth analysis or review the console output for the quick info. If integrated in a script/CI, the JSON can be parsed in the next steps.

Throughout this flow, each component logs progress and important events. For instance, the parser might log "Parsed 80%...", the AI engine might log "Querying AI for leak suspects...", etc. In case of any error (say the dump file was corrupted or the AI API failed), the tool will log an error message and attempt to proceed or abort gracefully with an explanation. This execution flow highlights how Mnemosyne automates what would otherwise be a manual, time-consuming process: it collects data, asks intelligent questions, and delivers answers. By chaining the strengths of each component (Rust for data crunching, AI for reasoning, and thoughtful presentation), it provides a powerful assistant for JVM memory analysis.

## Integration Points

Mnemosyne is designed to fit into various development and analysis workflows. Here are key integration points and usage scenarios:

**Development CI/CD**: As part of continuous integration, Mnemosyne can be run after automated tests (especially long-running or stress tests) to check for memory regressions. By using the JSON output, a CI pipeline can flag a build if, for example, the number of certain objects grows abnormally compared to a baseline. The shipped `mnemosyne diff` command already compares two heap dumps and can report both the fast record/class summary and class-level graph-backed deltas when both snapshots build object graphs.

**Automated Leak Detection**: In staging or production environments, Mnemosyne could be scheduled (via a cron or Kubernetes CronJob) to periodically take a heap dump of a running service (using jmap or other JVM tooling) and analyze it. If any leak suspects or critical issues are found, it can automatically send an alert or email with the Markdown report. This essentially provides an automated "memory health check" for live systems.

**IDE Integration (Future)**: Although Mnemosyne is a CLI tool, its core could be used in an IDE plugin. For example, an IntelliJ IDEA plugin could trigger Mnemosyne on a chosen heap dump and then show the results in an IDE panel, nicely formatted. Thanks to the modular design, the plugin could either call the Mnemosyne CLI under the hood or use the same libraries for direct integration.

**Standalone Library Usage**: The core parsing and analysis logic can be exposed as a Rust library (crate). This means other programs or tools can use Mnemosyne's functionality programmatically. For instance, a larger monitoring agent written in Rust might incorporate Mnemosyne's library to do on-the-fly heap analysis without going through CLI. Similarly, a Python script could call Mnemosyne via FFI or by invoking the CLI and parsing JSON.

**AI Configurability**: Integration with AI is flexible, but conservative by default. `rules` mode is the default offline-safe path, `provider` mode is opt-in, and provider mode supports OpenAI-compatible cloud endpoints, OpenAI-compatible local endpoints via `ai.endpoint`, and Anthropic. Model, temperature, timeout, privacy, and prompt-template overrides can all be tuned through config.

**Logging/Telemetry**: If using Mnemosyne in larger systems, its logging can integrate with system logging (e.g., outputting JSON logs or using a standard logging facade). This means an ops team could aggregate Mnemosyne's run logs to see trends over time (like how memory usage is changing across multiple analyses).

**Security and Privacy Considerations**: Given that memory dumps may contain sensitive info, organizations might integrate Mnemosyne in a way that redacts or filters data before analysis. For instance, a custom pre-processing step could remove or mask strings that match patterns (like credit card numbers) from the heap dump or from the data passed to the AI. Mnemosyne could expose hooks for such filtering (e.g., a configuration to ignore certain packages or to mask strings matching a regex).

**Output Consumption**: The Markdown report generated can be directly published or stored. For example, integration with knowledge bases: an org might automatically attach the report to a Confluence page or upload it as an artifact on a CI run for later analysis. Because it's just text, it's easy to consume. The JSON output, on the other hand, can be ingested by other monitoring tools or even fed into a dashboard (imagine a small web service that visualizes heap analysis results over time; it could use Mnemosyne outputs as input data).

In summary, Mnemosyne is not an isolated tool – it's built to play well with existing workflows and tools. Whether it's a developer running it locally, an automated job on a server, or another program using its functionality, integration is straightforward through its CLI and structured outputs.

## Future Extension Points

While the current design of Mnemosyne provides a robust foundation for JVM heap analysis, we envision many enhancements and extensions that can be built on top of it. The modular architecture makes it easier to implement these in the future:

**Interactive Analysis Mode**: Mnemosyne now ships a bounded CLI-first leak chat REPL plus persisted MCP AI sessions for resumed leak-focused conversation, explanation, and fix follow-up. Future work is broader interactive exploration: richer slash commands, wider heap-workspace sessions, and drill-down flows beyond the current leak-focused shortlist.

**Differential Heap Analysis**: Mnemosyne already ships `diff` for fast record/class comparison and, when both snapshots build object graphs, class-level instance/shallow/retained deltas. The future extension here is deeper diffing: object-identity tracking, reference-chain change summaries, richer AI commentary over the shipped diff surface, and more interactive report/UI drill-down.

**Support for Additional Formats**: Currently focused on the standard JVM HPROF format, Mnemosyne could be extended to support other heap or memory snapshot formats. For example, Android .hprof files (which are similar but not identical), or IBM/OpenJ9 heap dumps, etc. The parser component can be augmented or new parser modules added for these formats.

**Browser-First UI (shipped, M4 + M6 follow-through + M14 backend-parity/AI-native redesign)**: The `ui/` React frontend now ships artifact-backed triage, artifact explorer (with referrer and classloader panels), heap explorer (dominators, object inspector, query console, thread view), the full leak workspace route family (with GC-path multi-view), a comparison basket for object-level diffs, and an AI-guided landing page built on the M11 workflow suite. Heap explorer panes resolve selected objects back to leak IDs for cross-navigation, and the Object Inspector can drill into live references/referrers/dominator context (as clickable chips) whenever a host bridge is present. Every M8–M13 backend capability that previously lacked a browser surface now has one; see "Browser-First UI Layer" above for the full route map.

**Desktop distribution (M16, shipped with caveats)**: `tauri/` wraps the shared `ui/` React frontend and injects the two pre-M14 host bridges through native commands. M16 adds tagged-release CI packaging (`build-desktop` job **configured** in `release.yml`) — targets post-M16 GitHub Releases, **unsigned by default** until signing secrets are configured, Windows launch-tested locally, macOS/Linux not launch-tested, no in-app auto-updater in v1. M14's two further bridges (comparison, workflow) and `inspectObject`/`findAllGcPaths` on the original two still have no Tauri native-command equivalent — optional follow-up wiring.

**Deeper JVM Integration**: In the future, Mnemosyne might integrate with live JVMs via JMX or JVMTI. Instead of requiring a heap dump file, it could connect to a running application (given proper credentials) and trigger a heap dump or even query memory structures in real-time. This would make it more of a live monitoring tool. Combined with the AI, it could act as a continuous memory assistant, not just post-mortem analysis.

**Custom Analysis Plugins**: M15 Slice 15.F shipped Phase-2 static registration (`core::plugin`: `AnalyzerPlugin`, `ReportFormatterPlugin`, `PluginRegistry`) — any Rust project depending on `mnemosyne-core` can register custom analyzers/formatters at compile time via `analyze_heap_with_plugins` / `render_report_with_plugins`. Phase 3 dynamic `cdylib` loading remains deferred per `docs/design/m6-plugin-extension-system.md`. Alternatively, extending the AI prompts: allow users to add their own prompt templates for domain-specific analysis.

**Local LLM Integration**: As local open-source LLMs become more capable, Mnemosyne could integrate a lightweight model for offline use. In the future, one could imagine shipping a small model fine-tuned for analyzing memory patterns. While it might not be as powerful as GPT-4, it could handle simpler analyses without an internet connection. The architecture already separates the AI service, so plugging in a local inference (perhaps via llama-rs or similar crates) is feasible.

**Performance Improvements**: Continuous profiling and improvement of the parsing speed and memory overhead. For instance, parallelizing the parsing of certain sections of the heap dump, or using memory-mapped IO for faster data access. As Rust and hardware evolve, Mnemosyne can adopt new techniques to remain extremely fast (goal: parse a multi-GB dump in seconds if possible).

**Broader Language Support**: While JVM is the first target, the concept of AI-assisted memory analysis can extend to other runtimes. In the long term, Mnemosyne might inspire or include analysis for Python memory snapshots, .NET CLR dumps, or even C/C++ process snapshots. Each would have its own parser, but the AI analysis engine could be reused with different prompt templates. This is speculative, but it shows the potential of the approach.

**Community and Knowledge Base**: Over time, as more analyses are done, Mnemosyne could build a knowledge base of common memory issues and their resolutions. This could be used to enhance the AI prompts (giving it more context about known issues) or to provide direct recommendations. For example, if a certain pattern of objects is detected, the tool might directly link to a knowledge base article or GitHub issue describing that memory leak scenario in a popular library. This turns Mnemosyne into not just a tool, but a learning resource for memory management.

All these extensions would be facilitated by Mnemosyne's clean separation of concerns. New capabilities can often be added as new modules or plugins, leaving existing code largely untouched. The roadmap for Mnemosyne will prioritize the features that bring the most value to users (likely focusing on leak detection and developer quality-of-life improvements first). We welcome contributions from the community to help implement these ideas as the project grows.

## Modular Design Rationale

From the ground up, Mnemosyne's design emphasizes modularity and separation of concerns. This section explains the reasoning behind that approach and how it benefits both developers of Mnemosyne and the end users:

**Maintainability**: Each module (CLI, Parser, Analyzer, LLM integration, Reporter) has a well-defined responsibility. This makes the codebase easier to understand and maintain. If a bug arises in how reports are formatted, we know it's in the Reporter. If the AI returns odd results, we inspect the Analyzer or LLM module. This compartmentalization prevents unrelated changes from affecting other parts (reducing regression risk).

**Focused Expertise**: Different aspects of the problem are handled with tools best suited for them. Rust excels at efficient file processing and memory safety, making it ideal for the Parser. LLMs excel at pattern recognition and language generation, which we harness in the Analyzer. By keeping these parts decoupled, we let each do what it does best without one constraint undermining the other.

**Extensibility and Innovation**: A modular design allows adding or replacing components without rewriting the whole system. For example, if a new, better heap parsing library comes out, we can swap out the Parser module. Or if a different AI approach (like a rule-based engine or a different ML model) is desired, the Analyzer could be adjusted. The existence of clearly defined interfaces between modules (e.g., the data structure that Parser outputs and Analyzer consumes) means as long as those contracts are respected, internal improvements or changes are possible. This was influenced by designs like KCPilot, where modules for collection, analysis, reporting are separate.

**Parallel Development**: In a team setting (or with AI agents cooperating on implementation), different modules can be developed in parallel. One engineer (or agent) can work on the parsing logic while another works on the AI prompt crafting, and a third on the CLI UX. They only need to agree on the interface (data formats, function calls) between their components. This parallelism speeds up development and allows specialization.

**Reusability**: Some modules of Mnemosyne could be useful in other contexts. For example, the Heap Dump Parser might be a generally useful library for any Rust program that needs to read .hprof files (even outside of Mnemosyne). By designing it as an independent module with minimal coupling, we enable such reuse. Similarly, the LLM integration module is basically a generic piece of code to query LLMs; it could potentially be reused in other developer tools.

**Performance Optimization**: When performance issues arise, a modular design helps pinpoint them. If heap parsing is slow, we optimize that module (maybe using profiling tools on just that part). If the AI calls are the bottleneck, we can introduce caching or prompt adjustments in the Analyzer. Because each piece can be tested and profiled in isolation, we can iteratively improve the overall performance. The use of Rust further ensures that the core logic runs at near-metal speed and is safe from common memory errors, which is crucial for a tool dealing with large data.

**User Customization**: A modular design can sometimes allow advanced users to plug in their own implementations. For instance, if Mnemosyne provides an interface for the AI module, a user could conceivably write a custom analyzer that uses a completely different approach (like a rules engine) and configure Mnemosyne to use that instead of the default LLM engine. This kind of customization is only possible when components are loosely coupled through clear interfaces.

**Inspiration from Prior Art**: We looked at other diagnostic tools and their architectures. Tools like Eclipse MAT (Memory Analyzer) have a rich GUI but also a clear pipeline: parse, analyze (queries), report. Our design modernizes this by adding AI, but keeps a similar separation. Additionally, the success of KCPilot's approach to define AI tasks in YAML files showed that having a flexible, data-driven analysis stage is powerful. We incorporated that philosophy, which naturally leads to a modular design (where the YAML or config driving the AI analysis is separate from the core logic that executes it).

**Single Responsibility Principle**: Each module adheres to the single responsibility principle, meaning it does one thing well. This not only aids correctness but also testing. We can unit test the parser with sample heap dumps, unit test the analyzer with mocked data and a dummy LLM that returns known answers, etc. The overall integration is then tested in integration tests. This approach yields more reliable software – important for a tool that developers will rely on to diagnose tricky issues.

In conclusion, the modular design of Mnemosyne is a deliberate choice to create a robust, flexible, and future-proof tool. It sets a solid foundation such that as Java evolves, as heap dump formats change, or as AI technology advances, Mnemosyne can adapt without needing a complete rewrite. Developers using Mnemosyne can trust that under the hood, each part of the system is built for clarity and purpose, which ultimately translates to a better experience in solving memory problems.

---

Happy memory debugging with Mnemosyne! 🚀

## References

The design and architecture draw inspiration from industry practices and tools:
- **hprof-slurp**: JVM heap dump analysis CLI for efficient heap parsing
- **KCPilot**: AI-powered diagnostic tool pattern for workflow design
- **AI-driven debugging approaches**: Modern techniques using LLMs to provide insights on complex data

These influences have guided Mnemosyne's blueprint as a cutting-edge JVM heap analysis assistant.

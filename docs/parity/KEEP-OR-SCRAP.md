# Keep, rewrite or scrap

Approved by the unattended-run rule (see QUESTIONS.md). Nothing is deleted until
its replacement is verified; each deletion is its own commit.

- **keep**: stays, adapted to the new engine where needed
- **rewrite**: the feature stays, the implementation is replaced
- **scrap**: removed, not replaced (or covered by a different feature)

## Core modules (core/src)

| Module | Verdict | Reason | Rows |
|---|---|---|---|
| hprof/binary_parser, object_graph, tags | rewrite | Wrong field order, no class objects, wrong sizes; compact index replaces the maps | P0, P1-01 |
| hprof/parser (summary), overview | rewrite | Second and third reading of the same file, with approximate sizes | P1-01, P2-07 |
| hprof/test_fixtures | rewrite | Synthetic fixtures pass with either field order | P0-04 |
| graph/dominator | rewrite | petgraph copy of the whole heap; needs the compact graph | P1-04 |
| graph/metrics | rewrite | Group retained size is summed wrongly | P0-07 |
| graph/gc_path | rewrite | Keep one BFS; scrap the synthetic and budget-limited fallbacks | P0-08, P2-17 |
| graph/gc_root_path | rewrite | Folds into the single path engine | P2-19 |
| analysis/engine: heuristic leak fallback | scrap | Invents results when filters find nothing | P0-08 |
| analysis/engine: rest | rewrite | Becomes registry queries over the Snapshot API | P1-05, P1-07 |
| analysis/inspector, referrers, top_instances | rewrite | Registry queries | P2-10 to P2-13 |
| analysis/thread, classloader, collection, string_analysis, array_analysis | rewrite | Rebuilt from MAT behaviour specs | P4 |
| analysis/ai, mode | keep | AI differentiator; mode reviewed with the index | P6 |
| query/ (OQL) | rewrite | Must run on ObjectSets and match MAT syntax | P5-01 to P5-03 |
| snapshot/ (serialized cache) | scrap | Replaced by the memory-mapped index | P1-02 |
| diff/ (class and object) | keep | Object diff is a Mnemosyne feature | P6-04 |
| policy/ | keep | ci-check | P6-04 |
| report/flamegraph | keep | Flame graphs | P6-04 |
| report/ (renderer, diff, inspect) | keep | Output formats, fed by the new result types | P1-08 |
| mcp/ | keep | Differentiator; tools move onto the registry | P6-01 |
| workflow/ | keep | Built on MCP; moves onto the registry | P6-01 |
| llm, prompts, fix, mapper | keep | AI and source mapping; no new features before phase 6 | P6 |
| plugin/ | scrap | Compile-time only; the query registry is the extension point | P1-07 |
| config, errors, operation | keep | Plumbing; operation gains progress and cancel | P1-13 |

## CLI commands

| Command | Verdict | Reason |
|---|---|---|
| parse, analyze, leaks, inspect, query, diff | rewrite | Same names and flags, running registry queries |
| gc-path | rewrite | Must report not-found instead of inventing |
| ci-check, flamegraph, serve, config | keep | Mnemosyne features |
| map, explain, chat, fix | keep | AI features |
| snapshot | rewrite | Manages index files instead of the old cache |

## MCP tools

| Tools | Verdict | Reason |
|---|---|---|
| list_tools, read_artifact, delete_artifact | keep | Plumbing |
| create/resume/get/close_ai_session, chat_session, explain_leak, propose_fix, map_to_code | keep | AI sessions |
| describe/start/get/close_workflow, next_step | keep | Workflows |
| parse_heap, detect_leaks, analyze_heap, diff_heaps, query_heap, find_gc_path, inspect_object, detect_classloader_leaks | rewrite | Same names, served by the registry |
| ci_check, generate_flamegraph | keep | Mnemosyne features |
| open/list/save/remove_snapshot | rewrite | Same names, backed by the index |

## UI features (ui/src)

| Feature | Verdict | Reason |
|---|---|---|
| Tauri host, ui/src/host | keep | Desktop host and bridge |
| Stacked panels (HeapSessionBar, FindingsAdvisoryPane, ComparisonWorkbenchPanel, breadcrumbs) | scrap | They push every table off screen |
| Perspective presets | scrap | Tabs replace them |
| TopNav and router.tsx pages | rewrite | New shell with tabs, inspector and status bar |
| DashboardPage | rewrite | Becomes Overview |
| ArtifactLoaderPage, RecentHeapsList | rewrite | Becomes Start |
| ArtifactExplorerPage | scrap | Duplicates the dashboard and heap explorer |
| Heap explorer: dominators, object inspector, query console, threads | rewrite | Workbench views |
| ComparisonPage and picker | rewrite | Compare view |
| Leak workspace: overview, gc-path | scrap | Suspects and Paths views cover them |
| Leak workspace: explain, fix, source map | rewrite | Move into the AI panel |
| InvestigationAssistantPage | rewrite | Right-hand AI panel |
| FlamegraphPage | keep | Mnemosyne feature, opened as a tab |
| PolicyCheckPage | keep | ci-check in the UI |
| SnapshotManagerPage | scrap | Start screen lists recent dumps |
| GuidedLanding, workflow cards, natural-language bar, triage card | scrap | A second front door; command palette and AI panel replace it |
| WorkbenchPlaceholderPage | scrap | Placeholder |

## Proposed-drop ledger rows

| Row | Capability | Verdict |
|---|---|---|
| X-01 | IBM dump formats | dropped |
| X-02 | OSGi bundle explorer | dropped |
| X-03 | JRuby, Jetty / WildFly names | dropped |
| X-04 | Open source file in Eclipse | dropped |
| X-05 | Eclipse docking, cheat sheets, update site | dropped |
| X-06 | Acquire a dump from a running JVM | dropped |

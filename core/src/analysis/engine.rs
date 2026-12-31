use super::ai::{generate_ai_insights_async, AiInsights};
use super::{
    analyze_by_referrer, analyze_classloaders, analyze_duplicate_arrays, analyze_strings,
    find_top_instances, inspect_collections, inspect_threads, AnalysisMode, ArrayReport,
    ClassLoaderReport, CollectionReport, ReferrerReport, StringReport, ThreadReport,
    TopInstancesReport,
};
use crate::analysis::{smallest, LIST_CEILING};
use crate::{
    config::{AnalysisConfig, AppConfig},
    errors::{CoreError, CoreResult},
    graph::{
        build_dominator_tree_controlled, build_graph_metrics_from_dominator, build_histogram,
        DominatorTree, GraphMetrics, HistogramGroupBy, HistogramResult, UnreachableSet,
        VIRTUAL_ROOT_ID,
    },
    hprof::{
        parse_heap, parse_hprof_file_with_options_controlled, ClassStat, HeapDiff, HeapParseJob,
        HeapSummary, ObjectGraph, ObjectId, OverviewSummary, ParseOptions, DUMP_UNAVAILABLE,
    },
    operation::{
        self, NoopOperationObserver, OperationObserver, OperationPhase, OperationProgressSnapshot,
    },
    plugin::{AnalyzerResult, PluginRegistry},
    snapshot::Snapshot,
};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::{
    collections::{hash_map::DefaultHasher, HashMap},
    hash::{Hash, Hasher},
    str::FromStr,
    time::{Duration, Instant},
};
use tracing::info;

/// Options that drive leak detection heuristics.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LeakDetectionOptions {
    /// Lowest severity that should be reported (candidates below are filtered out).
    pub min_severity: LeakSeverity,
    /// Optional package hints used when synthesizing class names.
    pub package_filters: Vec<String>,
    /// Explicit leak kinds to emit. Empty = auto-detect a single kind.
    pub leak_types: Vec<LeakKind>,
    /// Minimum retained/shallow ratio to flag accumulation points.
    pub accumulation_threshold: f64,
}

/// High-level request for the multi-stage `analyze` workflow.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyzeRequest {
    pub heap_path: String,
    pub config: AppConfig,
    pub leak_options: LeakDetectionOptions,
    pub enable_ai: bool,
    pub histogram_group_by: HistogramGroupBy,
    pub enable_classloaders: bool,
    pub enable_threads: bool,
    pub enable_strings: bool,
    pub enable_collections: bool,
    pub enable_top_instances: bool,
    pub enable_by_referrer: bool,
    /// Attach duplicate primitive-array content detection (M15 Slice
    /// 15.A). ADDITIVE: default `false`, so existing `analyze` callers are
    /// unaffected until they opt in.
    pub enable_duplicate_arrays: bool,
    pub top_n: usize,
    pub min_collection_capacity: usize,
    pub min_duplicate_count: usize,
    /// Keep the objects no GC root leads to. Default `false`: they are
    /// removed from every result. Ignored when the graph comes from a snapshot.
    pub keep_unreachable: bool,
}

impl Default for AnalyzeRequest {
    fn default() -> Self {
        Self {
            heap_path: String::new(),
            config: AppConfig::default(),
            leak_options: LeakDetectionOptions::default(),
            enable_ai: false,
            histogram_group_by: HistogramGroupBy::Class,
            enable_classloaders: false,
            enable_threads: false,
            enable_strings: false,
            enable_collections: false,
            enable_top_instances: false,
            enable_by_referrer: false,
            enable_duplicate_arrays: false,
            top_n: 10,
            min_collection_capacity: 16,
            min_duplicate_count: 2,
            keep_unreachable: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProvenanceKind {
    /// Data was synthesized from aggregate summaries, not from class-level analysis.
    Synthetic,
    /// The result is a partial / preview snapshot and may change once full analysis completes.
    Partial,
    /// A fallback path was taken because the preferred data source was unavailable.
    Fallback,
    /// The output is a placeholder stub; real implementation is not wired yet.
    Placeholder,
}

/// A single provenance marker attached to a response surface.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProvenanceMarker {
    pub kind: ProvenanceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl ProvenanceMarker {
    /// Marker with an explanatory detail string.
    pub fn new(kind: ProvenanceKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: Some(detail.into()),
        }
    }

    /// Marker without extra detail.
    pub fn bare(kind: ProvenanceKind) -> Self {
        Self { kind, detail: None }
    }
}

/// Response payload returned to callers (CLI, MCP, etc.).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyzeResponse {
    #[serde(
        default = "default_response_mode",
        skip_serializing_if = "is_deep_response_mode"
    )]
    pub mode: AnalysisMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overview: Option<OverviewSummary>,
    pub summary: HeapSummary,
    pub leaks: Vec<LeakInsight>,
    pub recommendations: Vec<String>,
    pub elapsed: Duration,
    pub graph: GraphMetrics,
    pub ai: Option<AiInsights>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub histogram: Option<HistogramResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unreachable: Option<UnreachableSet>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_report: Option<ThreadReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classloader_report: Option<ClassLoaderReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collection_report: Option<CollectionReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub string_report: Option<StringReport>,
    /// Duplicate primitive-array content report (M15 Slice 15.A).
    /// ADDITIVE: only populated when `enable_duplicate_arrays` is
    /// requested, so today's `analyze` output stays byte-identical.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub array_report: Option<ArrayReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_instances: Option<TopInstancesReport>,
    /// Group-by-referrer ranking (M8 Slice 8.B). ADDITIVE: only populated
    /// when `enable_by_referrer` is requested, so today's `analyze` (no
    /// `--by-referrer`) output stays byte-identical.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub referrer_report: Option<ReferrerReport>,
    /// Output of every registered [`crate::plugin::AnalyzerPlugin`], in
    /// registration order (M15 Slice 15.F). ADDITIVE: only populated by
    /// [`analyze_heap_with_plugins`], never by `analyze_heap` /
    /// `analyze_heap_with_graph` / `analyze_heap_capturing_graph` /
    /// `analyze_heap_from_graph` (all of which pass no registry and so
    /// always leave this empty). `skip_serializing_if = "Vec::is_empty"`
    /// means an empty `plugin_results` is omitted from the JSON entirely,
    /// so today's `analyze` output stays byte-identical for every existing
    /// caller -- see `analyze_heap_back_compat_byte_identical` below,
    /// unmodified by this slice.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plugin_results: Vec<AnalyzerResult>,
    /// Provenance markers for the response as a whole (e.g. partial / preview).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provenance: Vec<ProvenanceMarker>,
}

fn default_response_mode() -> AnalysisMode {
    AnalysisMode::Deep
}

fn is_deep_response_mode(mode: &AnalysisMode) -> bool {
    *mode == AnalysisMode::Deep
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeakSuspect {
    pub object_id: ObjectId,
    pub class_name: String,
    pub shallow_size: u64,
    pub retained_size: u64,
    pub ratio: f64,
    pub is_accumulation_point: bool,
    pub dominated_count: u64,
    pub reference_chain: Vec<String>,
    pub score: f64,
}

/// Machine- and human-readable leak record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeakInsight {
    pub id: String,
    pub class_name: String,
    pub leak_kind: LeakKind,
    pub severity: LeakSeverity,
    pub retained_size_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shallow_size_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspect_score: Option<f64>,
    /// The one object this record is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_id: Option<u64>,
    /// Objects in that object's retained set, itself included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained_objects: Option<u64>,
    /// How many objects matched the leak filters; a result lists only the
    /// first ten.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspects_total: Option<u64>,
    pub description: String,
    /// Provenance markers for this individual leak (e.g. synthetic / fallback).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provenance: Vec<ProvenanceMarker>,
}

impl LeakInsight {
    /// The retained object count as report text.
    pub fn retained_objects_text(&self) -> String {
        self.retained_objects
            .map_or_else(|| "not available".into(), |count| count.to_string())
    }
}

/// Enumeration of leak flavors supported by the orchestrator.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, Hash, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LeakKind {
    #[default]
    Unknown,
    Cache,
    Coroutine,
    Thread,
    HttpResponse,
    ClassLoader,
    Collection,
    Listener,
}

impl FromStr for LeakKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "unknown" => Ok(LeakKind::Unknown),
            "cache" => Ok(LeakKind::Cache),
            "coroutine" => Ok(LeakKind::Coroutine),
            "thread" => Ok(LeakKind::Thread),
            "httpresponse" | "http_response" | "http-response" => Ok(LeakKind::HttpResponse),
            "classloader" | "class_loader" | "class-loader" => Ok(LeakKind::ClassLoader),
            "collection" => Ok(LeakKind::Collection),
            "listener" => Ok(LeakKind::Listener),
            other => Err(format!("unsupported leak kind '{other}'")),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LeakSeverity {
    Low,
    Medium,
    #[default]
    High,
    Critical,
}

impl FromStr for LeakSeverity {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "low" => Ok(LeakSeverity::Low),
            "medium" | "med" => Ok(LeakSeverity::Medium),
            "high" => Ok(LeakSeverity::High),
            "critical" | "crit" => Ok(LeakSeverity::Critical),
            other => Err(format!("unsupported leak severity '{other}'")),
        }
    }
}

/// Execute the core analysis workflow.
///
/// Attempts graph-backed analysis via HPROF object graph + dominator tree.
/// Falls back to heuristic leak detection when HPROF parsing fails.
struct AnalysisArtifacts {
    response: AnalyzeResponse,
    object_graph: Option<ObjectGraph>,
    dominator_tree: Option<DominatorTree>,
}

/// Tuple assembled by [`assemble_graph_backed_analysis`]: the graph-backed
/// half of an [`AnalyzeResponse`], everything except `ai`/`elapsed`/mode
/// bookkeeping that the caller (parse-based or snapshot-based) owns.
type GraphBackedAssembly = (
    GraphMetrics,
    Vec<LeakInsight>,
    Option<HistogramResult>,
    Option<UnreachableSet>,
    Option<ThreadReport>,
    Option<ClassLoaderReport>,
    Option<CollectionReport>,
    Option<StringReport>,
    Option<ArrayReport>,
    Option<TopInstancesReport>,
    Option<ReferrerReport>,
    Vec<ProvenanceMarker>,
);

/// Build the graph-backed half of an `AnalyzeResponse` from an already
/// loaded `(ObjectGraph, DominatorTree)` pair.
///
/// Pure extraction of `analyze_heap_internal`'s pre-existing graph-backed
/// branch -- no behavior change for `analyze_heap`/`analyze_heap_with_graph`
/// callers. Shared with [`analyze_heap_from_graph`] (M9 Slice 9.C), which
/// receives an already-loaded pair from a snapshot cache instead of calling
/// building the dump itself.
fn assemble_graph_backed_analysis(
    obj_graph: &ObjectGraph,
    dom: &DominatorTree,
    request: &AnalyzeRequest,
    observer: &dyn OperationObserver,
) -> CoreResult<GraphBackedAssembly> {
    // Progress counts the sections below: none done before the first, all
    // done after the last.
    const SECTIONS: u64 = 11;
    let started = Instant::now();
    let _sections = operation::quiet();
    let mut done = 0;
    let mut step = || {
        ensure_not_cancelled(observer)?;
        operation::report_step(observer, OperationPhase::Analyzing, started, done, SECTIONS);
        done += 1;
        CoreResult::Ok(())
    };
    step()?;
    let graph_metrics = build_graph_metrics_from_dominator(dom, obj_graph);
    step()?;
    let graph_leaks = graph_backed_leaks(dom, obj_graph, &request.leak_options);
    step()?;
    let histogram = Some(build_histogram(obj_graph, request.histogram_group_by));
    step()?;
    let unreachable = Some(obj_graph.unreachable().clone());
    step()?;
    // Thread names, strings, array contents and collection sizes are values.
    // Without them these sections would hold made-up names and zeros.
    let top_n = request.top_n.min(LIST_CEILING);
    let asks_values = request.enable_threads
        || request.enable_strings
        || request.enable_collections
        || request.enable_duplicate_arrays;
    let values = asks_values && obj_graph.values_available();
    let thread_report =
        (values && request.enable_threads).then(|| inspect_threads(obj_graph, Some(dom), top_n));
    step()?;
    let classloader_report = request
        .enable_classloaders
        .then(|| analyze_classloaders(obj_graph, Some(dom)));
    step()?;
    let mut collection_report = (values && request.enable_collections)
        .then(|| inspect_collections(obj_graph, Some(dom), request.min_collection_capacity));
    step()?;
    let mut string_report = (values && request.enable_strings)
        .then(|| analyze_strings(obj_graph, Some(dom), top_n, request.min_duplicate_count));
    step()?;
    let mut array_report = (values && request.enable_duplicate_arrays)
        .then(|| analyze_duplicate_arrays(obj_graph, request.min_duplicate_count));
    step()?;
    let top_instances = request
        .enable_top_instances
        .then(|| find_top_instances(obj_graph, Some(dom), top_n));
    step()?;
    let referrer_report = request
        .enable_by_referrer
        .then(|| analyze_by_referrer(obj_graph, Some(dom), top_n));
    step()?;

    // The totals beside each list still count everything.
    let mut cut = Vec::new();
    let mut ceiling = |name: &'static str, length: usize| {
        if length > LIST_CEILING {
            cut.push(name);
        }
    };
    if let Some(report) = &mut string_report {
        if request.top_n > LIST_CEILING {
            ceiling("largest strings", report.total_strings);
        }
        ceiling("duplicate strings", report.duplicate_groups.len());
        report.duplicate_groups.truncate(LIST_CEILING);
    }
    if let Some(report) = &mut collection_report {
        ceiling("oversized collections", report.oversized_collections.len());
        report.oversized_collections.truncate(LIST_CEILING);
    }
    if let Some(report) = &mut array_report {
        ceiling("duplicate arrays", report.duplicate_groups.len());
        report.duplicate_groups.truncate(LIST_CEILING);
    }
    if request.top_n > LIST_CEILING {
        if let Some(report) = &top_instances {
            ceiling("largest objects", report.total_count);
        }
        if let Some(report) = &referrer_report {
            ceiling("most referred to objects", report.total_objects_considered);
        }
    }

    Ok((
        graph_metrics,
        graph_leaks,
        histogram,
        unreachable,
        thread_report,
        classloader_report,
        collection_report,
        string_report,
        array_report,
        top_instances,
        referrer_report,
        obj_graph
            .heap_note()
            .into_iter()
            .chain(
                (asks_values && !values).then(|| {
                    format!("threads, strings, arrays and collections {DUMP_UNAVAILABLE}")
                }),
            )
            .chain(
                cut.into_iter().map(|list| {
                    format!("the {list} list holds the first {LIST_CEILING} entries only")
                }),
            )
            .map(|note| ProvenanceMarker::new(ProvenanceKind::Partial, note))
            .collect(),
    ))
}

/// Core analysis pipeline. `registry` is `None` for every pre-M15.F caller
/// (`analyze_heap`, `analyze_heap_with_graph`, `analyze_heap_capturing_graph`)
/// and `Some` only when called from [`analyze_heap_with_plugins`] -- see
/// that function and `AnalyzeResponse::plugin_results` for the M15 Slice
/// 15.F plugin-runtime wiring.
async fn analyze_heap_internal(
    request: AnalyzeRequest,
    registry: Option<&PluginRegistry>,
    observer: &dyn OperationObserver,
) -> CoreResult<AnalysisArtifacts> {
    info!(heap = %request.heap_path, "starting analysis pipeline");
    let start = Instant::now();
    ensure_not_cancelled(observer)?;
    report_indeterminate_phase(observer, OperationPhase::Parsing, start);

    let parse_job = HeapParseJob {
        path: request.heap_path.clone(),
        include_strings: false,
        max_objects: request.config.parser.max_objects,
    };
    let mut summary = parse_heap(&parse_job)?;
    ensure_not_cancelled(observer)?;
    // Attempt graph-backed analysis
    let dominator_result = try_build_dominator_controlled(
        &request.heap_path,
        request.keep_unreachable,
        observer,
        start,
    )?;
    report_indeterminate_phase(observer, OperationPhase::Analyzing, start);
    ensure_not_cancelled(observer)?;
    if let Ok((graph, dom)) = &dominator_result {
        set_graph_totals(&mut summary, graph, dom);
    }

    let (
        graph,
        leaks,
        histogram,
        unreachable,
        thread_report,
        classloader_report,
        collection_report,
        string_report,
        array_report,
        top_instances,
        referrer_report,
        provenance,
    ) = match dominator_result {
        Ok((ref obj_graph, ref dom)) => {
            assemble_graph_backed_analysis(obj_graph, dom, &request, observer)?
        }
        Err(ref reason) => (
            GraphMetrics::default(),
            Vec::new(),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            no_graph_provenance(reason),
        ),
    };

    ensure_not_cancelled(observer)?;
    let ai = if request.enable_ai || request.config.ai.enabled {
        info!(model = %request.config.ai.model, "generating synthetic AI insights");
        Some(generate_ai_insights_async(&summary, &leaks, &request.config.ai).await?)
    } else {
        None
    };
    ensure_not_cancelled(observer)?;

    // M15 Slice 15.F: run registered AnalyzerPlugins over the graph-backed
    // pipeline's own (ObjectGraph, DominatorTree) pair. Only possible when
    // both a registry was supplied AND graph-backed analysis (not the
    // heuristic summary-only fallback) succeeded -- a plugin has no
    // ObjectGraph to inspect otherwise. `registry` is `None` for every
    // caller except `analyze_heap_with_plugins`, so this is a no-op
    // (`Vec::new()`) for `analyze_heap`/`analyze_heap_with_graph`/
    // `analyze_heap_capturing_graph`, preserving their byte-identical
    // output.
    let plugin_results = match (registry, &dominator_result) {
        (Some(registry), Ok((obj_graph, dom))) => registry.run_analyzers(obj_graph, Some(dom)),
        _ => Vec::new(),
    };
    ensure_not_cancelled(observer)?;

    let has_graph = dominator_result.is_ok();
    let response = AnalyzeResponse {
        mode: AnalysisMode::Deep,
        overview: None,
        summary,
        leaks,
        recommendations: if has_graph {
            vec![
                "Graph-backed analysis complete. Retained sizes are computed from dominator tree."
                    .into(),
            ]
        } else {
            vec![
                "Integrate dominator-based retained size computation".into(),
                "Add AI insights pipeline".into(),
            ]
        },
        elapsed: start.elapsed(),
        graph,
        ai,
        histogram,
        unreachable,
        thread_report,
        classloader_report,
        collection_report,
        string_report,
        array_report,
        top_instances,
        referrer_report,
        plugin_results,
        provenance,
    };

    let (object_graph, dominator_tree) = match dominator_result {
        Ok((graph, dom)) => (Some(graph), Some(dom)),
        Err(_) => (None, None),
    };

    ensure_not_cancelled(observer)?;
    Ok(AnalysisArtifacts {
        response,
        object_graph,
        dominator_tree,
    })
}

pub async fn analyze_heap(request: AnalyzeRequest) -> CoreResult<AnalyzeResponse> {
    analyze_heap_controlled(request, &NoopOperationObserver).await
}

/// Execute the analysis workflow with dependency-neutral progress observation.
pub async fn analyze_heap_controlled(
    request: AnalyzeRequest,
    observer: &dyn OperationObserver,
) -> CoreResult<AnalyzeResponse> {
    Ok(analyze_heap_internal(request, None, observer)
        .await?
        .response)
}

/// Like [`analyze_heap`], but runs every [`crate::plugin::AnalyzerPlugin`]
/// registered in `registry` over the same graph-backed pipeline and
/// attaches their output to [`AnalyzeResponse::plugin_results`] (M15 Slice
/// 15.F). When `registry` is empty (`PluginRegistry::new()`, the state
/// Mnemosyne's own binaries ship in today), the returned `AnalyzeResponse`
/// is byte-identical to what [`analyze_heap`] would return for the same
/// request -- see `analyze_heap_with_plugins_empty_registry_byte_identical_to_analyze_heap`
/// in this module's test suite.
pub async fn analyze_heap_with_plugins(
    request: AnalyzeRequest,
    registry: &PluginRegistry,
) -> CoreResult<AnalyzeResponse> {
    Ok(
        analyze_heap_internal(request, Some(registry), &NoopOperationObserver)
            .await?
            .response,
    )
}

/// Like [`analyze_heap`], but also returns the `(ObjectGraph,
/// DominatorTree)` pair whenever graph-backed analysis succeeded, so
/// callers (the CLI's write-through snapshot cache, M9 Slice 9.C) can
/// populate a snapshot cache entry from the same parse pass instead of
/// paying for a second one. Unlike [`analyze_heap_with_graph`], this never
/// errors when analysis falls back to the heuristic (summary-only) path --
/// it simply returns `None` for the graph, since there is nothing to
/// cache in that case. The returned `AnalyzeResponse` is byte-identical to
/// what [`analyze_heap`] would return for the same request in both cases.
pub async fn analyze_heap_capturing_graph(
    request: AnalyzeRequest,
) -> CoreResult<(AnalyzeResponse, Option<ObjectGraph>, Option<DominatorTree>)> {
    analyze_heap_capturing_graph_controlled(request, &NoopOperationObserver).await
}

/// Like [`analyze_heap_capturing_graph`], with progress observation.
pub async fn analyze_heap_capturing_graph_controlled(
    request: AnalyzeRequest,
    observer: &dyn OperationObserver,
) -> CoreResult<(AnalyzeResponse, Option<ObjectGraph>, Option<DominatorTree>)> {
    let AnalysisArtifacts {
        response,
        object_graph,
        dominator_tree,
    } = analyze_heap_internal(request, None, observer).await?;
    Ok((response, object_graph, dominator_tree))
}

pub async fn analyze_heap_with_graph(
    request: AnalyzeRequest,
) -> CoreResult<(AnalyzeResponse, ObjectGraph, DominatorTree)> {
    analyze_heap_with_graph_controlled(request, &NoopOperationObserver).await
}

/// Like [`analyze_heap_with_graph`], with progress observation.
pub async fn analyze_heap_with_graph_controlled(
    request: AnalyzeRequest,
    observer: &dyn OperationObserver,
) -> CoreResult<(AnalyzeResponse, ObjectGraph, DominatorTree)> {
    let AnalysisArtifacts {
        response,
        object_graph,
        dominator_tree,
    } = analyze_heap_internal(request, None, observer).await?;

    match (object_graph, dominator_tree) {
        (Some(graph), Some(dom)) => Ok((response, graph, dom)),
        _ => Err(CoreError::Unsupported(
            "analyze_heap_with_graph requires graph-backed deep analysis".into(),
        )),
    }
}

/// Build an `AnalyzeResponse` from an already-loaded `(ObjectGraph,
/// DominatorTree)` pair instead of parsing `request.heap_path` from
/// scratch (M9 Slice 9.C: the CLI's `--snapshot`/auto-discovery seam --
/// see `docs/archive/design/milestone-9-snapshot-persistence.md` §5's architecture
/// diagram, which shows a snapshot-loaded graph feeding directly into this
/// analysis layer instead of a fresh binary parse).
///
/// Still performs the cheap record-level `HeapSummary` scan (`parse_heap`):
/// `HeapSummary` (header, record-tag stats) is deliberately not part of a
/// snapshot payload (§6.2 of the design doc: only `ObjectGraph` /
/// `DominatorTree` are cached, every analyzer output -- including this
/// summary -- is re-derived on load). That scan is a streaming byte pass
/// over the HPROF file's record tags/lengths, not the expensive part this
/// seam skips -- the full object-graph parse plus dominator
/// computation that would otherwise be
/// performed on every invocation.
pub async fn analyze_heap_from_graph(
    request: AnalyzeRequest,
    obj_graph: &ObjectGraph,
    dom: &DominatorTree,
) -> CoreResult<AnalyzeResponse> {
    info!(heap = %request.heap_path, "starting analysis pipeline from cached snapshot graph");
    let start = Instant::now();

    let parse_job = HeapParseJob {
        path: request.heap_path.clone(),
        include_strings: false,
        max_objects: request.config.parser.max_objects,
    };
    let mut summary = parse_heap(&parse_job)?;
    set_graph_totals(&mut summary, obj_graph, dom);

    let (
        graph,
        leaks,
        histogram,
        unreachable,
        thread_report,
        classloader_report,
        collection_report,
        string_report,
        array_report,
        top_instances,
        referrer_report,
        provenance,
    ) = assemble_graph_backed_analysis(obj_graph, dom, &request, &NoopOperationObserver)?;

    let ai = if request.enable_ai || request.config.ai.enabled {
        info!(model = %request.config.ai.model, "generating synthetic AI insights (from cached graph)");
        Some(generate_ai_insights_async(&summary, &leaks, &request.config.ai).await?)
    } else {
        None
    };

    Ok(AnalyzeResponse {
        mode: AnalysisMode::Deep,
        overview: None,
        summary,
        leaks,
        recommendations: vec![
            "Graph-backed analysis complete. Retained sizes are computed from dominator tree."
                .into(),
        ],
        elapsed: start.elapsed(),
        graph,
        ai,
        histogram,
        unreachable,
        thread_report,
        classloader_report,
        collection_report,
        string_report,
        array_report,
        top_instances,
        referrer_report,
        // `analyze_heap_from_graph` (the snapshot-cache seam) is not
        // plugin-registry-aware -- see `analyze_heap_with_plugins` for the
        // entry point that is. Named exclusion, not a silent gap: no
        // caller of this function passes a registry today.
        plugin_results: Vec::new(),
        provenance,
    })
}

/// The object count and used heap, which only an object graph can give.
pub(crate) fn set_graph_totals(
    summary: &mut HeapSummary,
    graph: &impl Snapshot,
    dom: &DominatorTree,
) {
    summary.total_objects = Some(dom.node_count() as u64);
    summary.total_size_bytes = Some(graph.total_shallow_size());
}

fn derive_snapshot_summary(heap_path: &str, graph: &impl Snapshot) -> HeapSummary {
    let mut classes_by_name: HashMap<String, (u64, u64)> = HashMap::new();
    let mut total_size_bytes = 0_u64;

    for object in graph.objects() {
        let shallow_size = object.shallow_size();
        total_size_bytes = total_size_bytes.saturating_add(shallow_size);
        let class_name = graph
            .class_name(object.class_id())
            .unwrap_or("<unknown>")
            .to_string();
        let entry = classes_by_name.entry(class_name).or_insert((0, 0));
        entry.0 = entry.0.saturating_add(1);
        entry.1 = entry.1.saturating_add(shallow_size);
    }

    let mut classes = classes_by_name
        .into_iter()
        .map(|(name, (instances, class_bytes))| ClassStat {
            name,
            instances,
            total_size_bytes: class_bytes,
            percentage: if total_size_bytes == 0 {
                0.0
            } else {
                ((class_bytes as f64 / total_size_bytes as f64) * 100.0) as f32
            },
        })
        .collect::<Vec<_>>();
    classes.sort_by(|left, right| {
        right
            .total_size_bytes
            .cmp(&left.total_size_bytes)
            .then_with(|| left.name.cmp(&right.name))
    });

    let display_name = std::path::Path::new(heap_path)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("snapshot.hprof")
        .to_string();

    HeapSummary {
        heap_path: display_name,
        total_objects: None,
        total_size_bytes: None,
        file_size_bytes: None,
        classes,
        generated_at: std::time::SystemTime::now(),
        header: None,
        total_records: 0,
        record_stats: Vec::new(),
    }
}

/// Build display-safe analysis facts entirely from a cached snapshot graph.
///
/// Unlike [`analyze_heap_from_graph`], this entry point never reopens the
/// original HPROF. Raw record/header facts are therefore unavailable and the
/// response carries explicit partial provenance.
pub async fn analyze_snapshot_from_graph_controlled(
    request: AnalyzeRequest,
    obj_graph: &ObjectGraph,
    dom: &DominatorTree,
    observer: &dyn OperationObserver,
) -> CoreResult<AnalyzeResponse> {
    info!(
        heap = %request.heap_path,
        "starting source-independent analysis from cached snapshot graph"
    );
    let start = Instant::now();
    ensure_not_cancelled(observer)?;
    report_indeterminate_phase(observer, OperationPhase::Analyzing, start);
    let mut summary = derive_snapshot_summary(&request.heap_path, obj_graph);
    set_graph_totals(&mut summary, obj_graph, dom);

    let (
        graph,
        leaks,
        histogram,
        unreachable,
        thread_report,
        classloader_report,
        collection_report,
        string_report,
        array_report,
        top_instances,
        referrer_report,
        mut provenance,
    ) = assemble_graph_backed_analysis(obj_graph, dom, &request, observer)?;

    ensure_not_cancelled(observer)?;
    let ai = if request.enable_ai || request.config.ai.enabled {
        Some(generate_ai_insights_async(&summary, &leaks, &request.config.ai).await?)
    } else {
        None
    };
    ensure_not_cancelled(observer)?;
    provenance.push(ProvenanceMarker::new(
        ProvenanceKind::Partial,
        "snapshot-backed summary totals use cached object shallow sizes; raw HPROF header, \
         record counts, and record statistics are unavailable without re-reading the source",
    ));

    Ok(AnalyzeResponse {
        mode: AnalysisMode::Deep,
        overview: None,
        summary,
        leaks,
        recommendations: vec![
            "Snapshot-backed graph analysis complete. Retained sizes are computed from the cached dominator tree."
                .into(),
        ],
        elapsed: start.elapsed(),
        graph,
        ai,
        histogram,
        unreachable,
        thread_report,
        classloader_report,
        collection_report,
        string_report,
        array_report,
        top_instances,
        referrer_report,
        plugin_results: Vec::new(),
        provenance,
    })
}

/// Compare two heap snapshots and produce a structured diff of their dominant classes.
pub async fn diff_heaps(before_path: &str, after_path: &str) -> CoreResult<HeapDiff> {
    match crate::diff::run_diff(crate::diff::DiffRequest::class(before_path, after_path)).await? {
        crate::diff::DiffResult::Class(diff) => Ok(diff),
        crate::diff::DiffResult::Object(report) => {
            let _ = report;
            Err(CoreError::Unsupported(
                "class diff requested but object diff report was returned".into(),
            ))
        }
    }
}

pub(crate) async fn diff_heaps_class(before_path: &str, after_path: &str) -> CoreResult<HeapDiff> {
    info!(%before_path, %after_path, "computing heap diff");

    let (before, after) = operation::both(
        || class_diff_side(before_path),
        || class_diff_side(after_path),
    );
    let (before, after) = (before?, after?);

    let (Some(before), Some(after)) = (before, after) else {
        // No totals without both graphs. A missing or unreadable file says so
        // itself.
        let parse = |path: &str| {
            parse_heap(&HeapParseJob {
                path: path.into(),
                include_strings: false,
                max_objects: None,
            })
        };
        return Ok(build_heap_diff(parse(before_path)?, parse(after_path)?));
    };
    // The note on a file of several heaps is about the second dump.
    crate::hprof::remember_heaps(&after.heaps);

    let classes = crate::diff::class::diff_class_stats(before.classes, after.classes);
    Ok(HeapDiff {
        before: before_path.into(),
        after: after_path.into(),
        delta_bytes: size_delta(Some(before.bytes), Some(after.bytes)),
        delta_objects: object_delta(Some(before.objects), Some(after.objects)),
        changed_classes: Some(classes.changed),
        changed_class_total: Some(classes.changed_total),
        class_diff: Some(classes.deltas),
        class_diff_total: Some(classes.deltas_total),
        object_diff: None,
    })
}

/// One dump of a class diff.
struct ClassDiffSide {
    objects: u64,
    bytes: u64,
    heaps: crate::hprof::Heaps,
    classes: crate::diff::class::ClassStats,
}

/// `None` if no object graph could be built. No dominator tree is needed.
fn class_diff_side(heap_path: &str) -> CoreResult<Option<ClassDiffSide>> {
    let Ok(graph) = try_build_graph_controlled(heap_path, false, &NoopOperationObserver)? else {
        return Ok(None);
    };
    let _stages = operation::stages(crate::diff::class::CLASS_STATS_STAGES);
    Ok(Some(ClassDiffSide {
        objects: graph.object_count() as u64,
        bytes: graph.total_shallow_size(),
        heaps: graph.heaps.clone(),
        classes: crate::diff::class::ClassStats::of(&graph),
    }))
}

/// Kick off leak detection without the rest of the analysis pipeline. A dump
/// with no object graph is an error: an empty list would read as "no leaks".
pub async fn detect_leaks(
    heap_path: &str,
    options: LeakDetectionOptions,
) -> CoreResult<Vec<LeakInsight>> {
    Ok(detect_leaks_with_graph(heap_path, options, false).await?.0)
}

/// Leak detection on an already loaded graph (snapshot cache).
pub fn detect_leaks_from_graph(
    obj_graph: &impl Snapshot,
    dom: &DominatorTree,
    options: &LeakDetectionOptions,
) -> Vec<LeakInsight> {
    graph_backed_leaks(dom, obj_graph, options)
}

/// Like [`detect_leaks`], but also returns the graph so the CLI can cache it.
pub async fn detect_leaks_with_graph(
    heap_path: &str,
    options: LeakDetectionOptions,
    keep_unreachable: bool,
) -> CoreResult<(Vec<LeakInsight>, (ObjectGraph, DominatorTree))> {
    info!(%heap_path, ?options, "detecting leaks");

    let built = try_build_dominator_controlled(
        heap_path,
        keep_unreachable,
        &NoopOperationObserver,
        Instant::now(),
    )?;
    let Ok((obj_graph, dom)) = built else {
        // A missing or unreadable file says so itself.
        parse_heap(&HeapParseJob {
            path: heap_path.into(),
            include_strings: false,
            max_objects: None,
        })?;
        return Err(CoreError::Unsupported(format!(
            "leak suspects are not available: no object graph could be built for '{heap_path}'"
        )));
    };
    let leaks = graph_backed_leaks(&dom, &obj_graph, &options);
    Ok((leaks, (obj_graph, dom)))
}

impl From<&AnalysisConfig> for LeakDetectionOptions {
    fn from(value: &AnalysisConfig) -> Self {
        let mut options = LeakDetectionOptions::new(value.min_severity);
        options.package_filters = value.packages.clone();
        options.leak_types = value.leak_types.clone();
        options.accumulation_threshold = value.accumulation_threshold;
        options
    }
}

impl AnalyzeResponse {
    /// An error when the dump gave no object graph: without one an empty
    /// `leaks` list means "unknown", not "none".
    pub fn require_leak_suspects(&self) -> CoreResult<()> {
        if self.histogram.is_some() {
            return Ok(());
        }
        Err(CoreError::Unsupported(
            "leak suspects are not available: no object graph could be built for this dump".into(),
        ))
    }

    pub fn is_successful(&self) -> bool {
        !self.leaks.is_empty()
    }
}

impl From<LeakSeverity> for CoreError {
    fn from(_: LeakSeverity) -> Self {
        CoreError::Unsupported("converting severity into error is not meaningful".into())
    }
}

impl LeakDetectionOptions {
    pub fn new(min_severity: LeakSeverity) -> Self {
        Self {
            min_severity,
            package_filters: Vec::new(),
            leak_types: Vec::new(),
            accumulation_threshold: 10.0,
        }
    }
}

/// The object graph and dominator tree alone, for what needs no analysis
/// report. A dump with no object graph is an error.
pub async fn load_graph_and_dominator(heap_path: &str) -> CoreResult<(ObjectGraph, DominatorTree)> {
    let built =
        try_build_dominator_controlled(heap_path, false, &NoopOperationObserver, Instant::now())?;
    let Ok(built) = built else {
        // A missing or unreadable file says so itself.
        parse_heap(&HeapParseJob {
            path: heap_path.into(),
            include_strings: false,
            max_objects: None,
        })?;
        return Err(CoreError::Unsupported(format!(
            "no object graph could be built for '{heap_path}'"
        )));
    };
    Ok(built)
}

fn try_build_dominator_controlled(
    heap_path: &str,
    keep_unreachable: bool,
    observer: &dyn OperationObserver,
    started: Instant,
) -> CoreResult<Result<(ObjectGraph, DominatorTree), String>> {
    let graph = match try_build_graph_controlled(heap_path, keep_unreachable, observer)? {
        Ok(graph) => graph,
        Err(reason) => return Ok(Err(reason)),
    };
    ensure_not_cancelled(observer)?;
    report_indeterminate_phase(observer, OperationPhase::BuildingGraph, started);
    ensure_not_cancelled(observer)?;
    report_indeterminate_phase(observer, OperationPhase::ComputingDominators, started);
    let dom = build_dominator_tree_controlled(&graph, observer)?;
    if dom.node_count() == 0 {
        return Ok(Err(NO_OBJECTS.to_string()));
    }
    ensure_not_cancelled(observer)?;
    Ok(Ok((graph, dom)))
}

const NO_OBJECTS: &str = "the dump holds no objects";

/// The object graph, or why there is none.
fn try_build_graph_controlled(
    heap_path: &str,
    keep_unreachable: bool,
    observer: &dyn OperationObserver,
) -> CoreResult<Result<ObjectGraph, String>> {
    match parse_hprof_file_with_options_controlled(
        heap_path,
        ParseOptions {
            keep_unreachable,
            ..Default::default()
        },
        observer,
    ) {
        Ok(graph) if graph.object_count() == 0 => Ok(Err(NO_OBJECTS.to_string())),
        Ok(graph) => Ok(Ok(graph)),
        Err(
            e @ (CoreError::OperationCancelled
            | CoreError::NoSuchHeap { .. }
            | CoreError::ConfigError { .. }),
        ) => Err(e),
        Err(e) => {
            info!(error = %e, "HPROF object graph parsing failed");
            Ok(Err(e.to_string()))
        }
    }
}

fn ensure_not_cancelled(observer: &dyn OperationObserver) -> CoreResult<()> {
    if observer.is_cancelled() {
        Err(CoreError::OperationCancelled)
    } else {
        Ok(())
    }
}

fn report_indeterminate_phase(
    observer: &dyn OperationObserver,
    phase: OperationPhase,
    started: Instant,
) {
    observer.progress(OperationProgressSnapshot {
        phase,
        completed: None,
        total: None,
        unit: None,
        indeterminate: true,
        elapsed_ms: started.elapsed().as_millis() as u64,
    });
}

/// Produce leak insights from the dominator tree's top retained objects.
fn graph_backed_leaks(
    dom: &DominatorTree,
    graph: &impl Snapshot,
    options: &LeakDetectionOptions,
) -> Vec<LeakInsight> {
    let (suspects, total) = build_leak_suspects(dom, graph, options);
    let mut leaks: Vec<LeakInsight> = suspects.iter().map(leak_insight_from_suspect).collect();
    for leak in &mut leaks {
        leak.suspects_total = Some(total);
    }
    number_repeated_ids(&mut leaks);
    leaks
}

/// The first record of a class keeps the plain id, which does not change from
/// one dump to the next, so a policy can name it. Later ones add `-2`, `-3`.
fn number_repeated_ids(leaks: &mut [LeakInsight]) {
    let mut seen: HashMap<String, u32> = HashMap::new();
    for leak in leaks {
        let count = seen.entry(leak.id.clone()).or_default();
        *count += 1;
        if *count > 1 {
            leak.id = format!("{}-{count}", leak.id);
        }
    }
}

fn build_leak_suspects(
    dom: &DominatorTree,
    graph: &impl Snapshot,
    options: &LeakDetectionOptions,
) -> (Vec<LeakSuspect>, u64) {
    let ids = graph.object_ids().0;
    let retained = dom.retained_sizes_by_number();
    let mut total = 0;
    // Only the key of each object that passes is kept, and of those the best
    // ten: a low severity lets millions through.
    let ranked = retained
        .iter()
        .enumerate()
        .filter_map(|(number, &retained_size)| {
            // Severity first: it rules out most objects.
            if severity_from_size(retained_size) < options.min_severity {
                return None;
            }
            let obj_id = ids[number];
            // All by number: building an object reads its columns back.
            let class_id = graph.class_of(number as u32);
            let class_name = graph.class_name(class_id).unwrap_or("<unknown>");
            if !matches_package_filters(class_name, &options.package_filters) {
                return None;
            }

            let leak_kind = infer_kind_from_class_name(class_name);
            if !options.leak_types.is_empty() && !options.leak_types.contains(&leak_kind) {
                return None;
            }

            total += 1;
            let shallow_size = graph.shallow_size(number as u32);
            let ratio = retained_size as f64 / shallow_size.max(1) as f64;
            let score = retained_size as f64 * (ratio + 1.0_f64).log2();
            // A score is never negative, so its bits are in its order.
            Some((
                Reverse(score.to_bits()),
                Reverse(retained_size),
                class_name,
                obj_id,
            ))
        });
    let mut suspects: Vec<LeakSuspect> = smallest(10, ranked)
        .into_iter()
        .map(
            |(Reverse(score), Reverse(retained_size), class_name, obj_id)| {
                let shallow_size = graph
                    .object(obj_id)
                    .expect("the tree numbers these objects")
                    .shallow_size();
                LeakSuspect {
                    object_id: obj_id,
                    class_name: class_name.to_string(),
                    shallow_size,
                    retained_size,
                    ratio: retained_size as f64 / shallow_size.max(1) as f64,
                    is_accumulation_point: false,
                    dominated_count: 0,
                    reference_chain: build_reference_chain(dom, graph, obj_id),
                    score: f64::from_bits(score),
                }
            },
        )
        .collect();

    fill_dominated_counts(dom, &mut suspects, options.accumulation_threshold);
    (suspects, total)
}

fn leak_insight_from_suspect(suspect: &LeakSuspect) -> LeakInsight {
    let leak_kind = infer_kind_from_class_name(&suspect.class_name);
    let accumulation_note = if suspect.is_accumulation_point {
        " accumulation point"
    } else {
        ""
    };
    let reference_chain = if suspect.reference_chain.is_empty() {
        String::from("reference chain unavailable")
    } else {
        suspect.reference_chain.join(" -> ")
    };

    LeakInsight {
        id: make_leak_id(&suspect.class_name, leak_kind),
        class_name: suspect.class_name.clone(),
        leak_kind,
        severity: severity_from_size(suspect.retained_size),
        retained_size_bytes: suspect.retained_size,
        shallow_size_bytes: Some(suspect.shallow_size),
        suspect_score: Some(suspect.score),
        object_id: Some(suspect.object_id),
        retained_objects: Some(suspect.dominated_count + 1),
        suspects_total: None,
        description: format!(
            "{} retains {} bytes with shallow size {} (ratio {:.2}, score {:.2}, {} dominated objects,{}). Chain: {}",
            suspect.class_name,
            suspect.retained_size,
            suspect.shallow_size,
            suspect.ratio,
            suspect.score,
            suspect.dominated_count,
            accumulation_note,
            reference_chain
        ),
        provenance: Vec::new(),
    }
}

fn matches_package_filters(class_name: &str, package_filters: &[String]) -> bool {
    if package_filters.is_empty() {
        return true;
    }

    package_filters
        .iter()
        .any(|pkg| class_name.starts_with(&pkg.replace('/', ".")))
}

/// Counts only for the reported suspects, smallest first, so that a suspect
/// reuses the counts of the suspects below it instead of walking them again.
fn fill_dominated_counts(dom: &DominatorTree, suspects: &mut [LeakSuspect], threshold: f64) {
    let mut order: Vec<&mut LeakSuspect> = suspects.iter_mut().collect();
    order.sort_by_key(|suspect| suspect.retained_size);
    let mut counted: HashMap<ObjectId, u64> = HashMap::new();

    for suspect in order {
        let mut count = 0_u64;
        let mut stack = dom.dominated_by(suspect.object_id).collect::<Vec<_>>();
        while let Some(obj_id) = stack.pop() {
            count += 1;
            match counted.get(&obj_id) {
                Some(below) => count += below,
                None => stack.extend(dom.dominated_by(obj_id)),
            }
        }
        counted.insert(suspect.object_id, count);
        suspect.dominated_count = count;
        suspect.is_accumulation_point = suspect.ratio > threshold && count > 1;
    }
}

fn build_reference_chain(
    dom: &DominatorTree,
    graph: &impl Snapshot,
    obj_id: ObjectId,
) -> Vec<String> {
    let mut chain = vec![class_name_for_object(graph, obj_id)];
    let mut current = obj_id;
    let mut ancestors = 0_usize;

    while ancestors < 3 {
        let Some(parent_id) = dom.immediate_dominator(current) else {
            break;
        };
        if parent_id == VIRTUAL_ROOT_ID {
            chain.push(String::from("GC Root"));
            break;
        }
        chain.push(class_name_for_object(graph, parent_id));
        current = parent_id;
        ancestors += 1;
    }

    chain.reverse();
    chain
}

fn class_name_for_object(graph: &impl Snapshot, obj_id: ObjectId) -> String {
    graph
        .object(obj_id)
        .and_then(|obj| graph.class_name(obj.class_id()))
        .unwrap_or("<unknown>")
        .to_string()
}

/// Provenance for the analysis response of a dump with no object graph.
fn no_graph_provenance(reason: &str) -> Vec<ProvenanceMarker> {
    vec![ProvenanceMarker::new(
        ProvenanceKind::Partial,
        format!("No object graph could be built for this dump ({reason}): leak suspects, dominators and retained sizes are not available."),
    )]
}

fn make_leak_id(class_name: &str, kind: LeakKind) -> String {
    let mut hasher = DefaultHasher::new();
    class_name.hash(&mut hasher);
    kind.hash(&mut hasher);
    format!("{}::{:08x}", class_name, hasher.finish())
}

fn infer_kind_from_class_name(name: &str) -> LeakKind {
    let lower = name.to_ascii_lowercase();
    if lower.contains("cache") {
        LeakKind::Cache
    } else if lower.contains("thread") || lower.contains("executor") {
        LeakKind::Thread
    } else if lower.contains("http") || lower.contains("response") {
        LeakKind::HttpResponse
    } else if lower.contains("loader") {
        LeakKind::ClassLoader
    } else if lower.contains("listener") || lower.contains("handler") {
        LeakKind::Listener
    } else if lower.contains("array")
        || lower.contains("collection")
        || lower.contains("map")
        || lower.contains("list")
    {
        LeakKind::Collection
    } else if lower.contains("coroutine") || lower.contains("continuation") {
        LeakKind::Coroutine
    } else {
        LeakKind::Unknown
    }
}

fn severity_from_size(bytes: u64) -> LeakSeverity {
    const GB: u64 = 1024 * 1024 * 1024;
    match bytes {
        b if b >= 8 * GB => LeakSeverity::Critical,
        b if b >= 4 * GB => LeakSeverity::High,
        b if b >= 2 * GB => LeakSeverity::Medium,
        _ => LeakSeverity::Low,
    }
}

fn build_heap_diff(before: HeapSummary, after: HeapSummary) -> HeapDiff {
    HeapDiff {
        before: before.heap_path,
        after: after.heap_path,
        delta_bytes: size_delta(before.total_size_bytes, after.total_size_bytes),
        delta_objects: object_delta(before.total_objects, after.total_objects),
        changed_classes: None,
        changed_class_total: None,
        class_diff_total: None,
        class_diff: None,
        object_diff: None,
    }
}

pub(crate) fn size_delta(before: Option<u64>, after: Option<u64>) -> Option<i64> {
    Some(after? as i64 - before? as i64)
}

pub(crate) fn object_delta(before: Option<u64>, after: Option<u64>) -> Option<i64> {
    Some(after? as i64 - before? as i64)
}

// Additional helper methods live closer to their call sites for clarity.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hprof::{ClassInfo, ClassStat, RecordStat};
    use std::io::Write;
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Mutex,
    };
    use std::time::{Duration, SystemTime};

    #[test]
    fn sections_that_read_values_say_not_available_without_the_dump() {
        let mut graph = ObjectGraph::new(8);
        let gone = std::env::temp_dir().join("mnemosyne-no-such-dump.hprof");
        graph.objects.values = crate::hprof::values::Values::file(&gone, None, 1);
        let dominator = crate::graph::build_dominator_tree(&graph);
        let request = AnalyzeRequest {
            enable_threads: true,
            enable_strings: true,
            enable_collections: true,
            enable_duplicate_arrays: true,
            ..AnalyzeRequest::default()
        };

        let (_, _, _, _, threads, _, collections, strings, arrays, _, _, notes) =
            assemble_graph_backed_analysis(&graph, &dominator, &request, &NoopOperationObserver)
                .unwrap();

        assert!(threads.is_none() && strings.is_none());
        assert!(collections.is_none() && arrays.is_none());
        assert!(notes[0]
            .detail
            .as_deref()
            .unwrap()
            .contains(DUMP_UNAVAILABLE));
    }

    #[derive(Default)]
    struct RecordingOperationObserver {
        events: Mutex<Vec<crate::OperationProgressSnapshot>>,
    }

    impl crate::OperationObserver for RecordingOperationObserver {
        fn progress(&self, event: crate::OperationProgressSnapshot) {
            self.events.lock().unwrap().push(event);
        }

        fn is_cancelled(&self) -> bool {
            false
        }
    }

    impl RecordingOperationObserver {
        fn events(&self) -> Vec<crate::OperationProgressSnapshot> {
            self.events.lock().unwrap().clone()
        }
    }

    #[derive(Default)]
    struct AnalysisCancellingObserver {
        cancelled: AtomicBool,
        checks: AtomicUsize,
    }

    impl crate::OperationObserver for AnalysisCancellingObserver {
        fn progress(&self, event: crate::OperationProgressSnapshot) {
            if event.phase == crate::OperationPhase::Analyzing {
                self.cancelled.store(true, Ordering::Release);
            }
        }

        fn is_cancelled(&self) -> bool {
            self.checks.fetch_add(1, Ordering::AcqRel);
            self.cancelled.load(Ordering::Acquire)
        }
    }

    fn summary_with_size(bytes: u64) -> HeapSummary {
        HeapSummary {
            heap_path: "heap.hprof".into(),
            total_objects: Some(10),
            total_size_bytes: Some(bytes),
            file_size_bytes: None,
            classes: Vec::new(),
            generated_at: SystemTime::UNIX_EPOCH,
            header: None,
            total_records: 1,
            record_stats: vec![RecordStat {
                tag: 0x21,
                name: "INSTANCE_DUMP".into(),
                count: 1,
                bytes,
            }],
        }
    }

    fn summary_with_classes(
        path: &str,
        total_size_bytes: u64,
        total_objects: u64,
        classes: Vec<ClassStat>,
        record_stats: Vec<RecordStat>,
    ) -> HeapSummary {
        HeapSummary {
            heap_path: path.into(),
            total_objects: Some(total_objects),
            total_size_bytes: Some(total_size_bytes),
            file_size_bytes: None,
            classes,
            generated_at: SystemTime::UNIX_EPOCH,
            header: None,
            total_records: record_stats.len() as u64,
            record_stats,
        }
    }

    fn sample_analyze_response(
        mode: AnalysisMode,
        overview: Option<OverviewSummary>,
    ) -> AnalyzeResponse {
        AnalyzeResponse {
            mode,
            overview,
            summary: summary_with_size(0),
            leaks: Vec::new(),
            recommendations: Vec::new(),
            elapsed: Duration::from_secs(0),
            graph: GraphMetrics::default(),
            ai: None,
            histogram: None,
            unreachable: None,
            thread_report: None,
            classloader_report: None,
            collection_report: None,
            string_report: None,
            array_report: None,
            top_instances: None,
            referrer_report: None,
            plugin_results: Vec::new(),
            provenance: Vec::new(),
        }
    }

    fn write_graph_fixture_file() -> tempfile::NamedTempFile {
        let fixture = crate::test_fixtures::build_graph_fixture();
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(&fixture).unwrap();
        file.flush().unwrap();
        file
    }

    fn request_for_fixture(path: &str) -> AnalyzeRequest {
        AnalyzeRequest {
            heap_path: path.into(),
            ..AnalyzeRequest::default()
        }
    }

    fn normalized_analysis_bytes(response: &AnalyzeResponse) -> Vec<u8> {
        let mut normalized = response.clone();
        normalized.elapsed = Duration::ZERO;
        normalized.summary.heap_path = String::from("<fixture>");
        normalized.summary.generated_at = SystemTime::UNIX_EPOCH;
        serde_json::to_vec(&normalized).unwrap()
    }

    #[tokio::test]
    async fn analyze_heap_with_graph_returns_consistent_response_and_graph() {
        let fixture = write_graph_fixture_file();
        let request = request_for_fixture(fixture.path().to_str().unwrap());
        let response = analyze_heap(request.clone()).await.unwrap();

        let (response_with_graph, graph, dom) = analyze_heap_with_graph(request).await.unwrap();

        assert_eq!(
            normalized_analysis_bytes(&response),
            normalized_analysis_bytes(&response_with_graph)
        );
        assert!(graph.object_count() > 0);
        assert!(dom.node_count() > 0);
        assert_eq!(response_with_graph.graph.node_count, dom.node_count());
    }

    #[tokio::test]
    async fn snapshot_analysis_survives_missing_source_heap() {
        let bytes = crate::test_fixtures::build_graph_fixture();
        let graph =
            crate::hprof::parse_hprof_with_options(&bytes, ParseOptions::default()).unwrap();
        let dominator = crate::build_dominator_tree(&graph);
        let request = AnalyzeRequest {
            heap_path: "/missing/private/fixture.hprof".into(),
            enable_classloaders: true,
            enable_top_instances: true,
            ..AnalyzeRequest::default()
        };

        let response = analyze_snapshot_from_graph_controlled(
            request,
            &graph,
            &dominator,
            &NoopOperationObserver,
        )
        .await
        .expect("cached graph must hydrate without reopening the HPROF");

        assert_eq!(response.mode, AnalysisMode::Deep);
        assert_eq!(response.summary.heap_path, "fixture.hprof");
        // One count: what the overview says is what the dominator tree holds.
        assert_eq!(
            response.summary.total_objects,
            Some(response.graph.node_count as u64)
        );
        assert!(response.histogram.is_some());
        assert!(response.classloader_report.is_some());
        assert!(response.top_instances.is_some());
        assert!(response
            .provenance
            .iter()
            .any(|marker| marker.kind == ProvenanceKind::Partial));
    }

    #[tokio::test]
    async fn operation_progress_orders_graph_dominator_and_analysis_phases() {
        let fixture = write_graph_fixture_file();
        let request = request_for_fixture(fixture.path().to_str().unwrap());
        let observer = RecordingOperationObserver::default();

        let (controlled, graph, dominator) =
            analyze_heap_capturing_graph_controlled(request.clone(), &observer)
                .await
                .unwrap();
        let legacy = analyze_heap(request).await.unwrap();
        let phases = observer
            .events()
            .into_iter()
            .map(|event| {
                if event.total.is_none() {
                    assert!(
                        event.indeterminate,
                        "phases without totals must be explicitly indeterminate"
                    );
                }
                event.phase
            })
            .collect::<Vec<_>>();

        let phase_index = |phase| {
            phases
                .iter()
                .position(|candidate| *candidate == phase)
                .unwrap_or_else(|| panic!("missing operation phase {phase:?}: {phases:?}"))
        };
        assert!(
            phase_index(crate::OperationPhase::Parsing)
                < phase_index(crate::OperationPhase::BuildingGraph)
        );
        assert!(
            phase_index(crate::OperationPhase::BuildingGraph)
                < phase_index(crate::OperationPhase::ComputingDominators)
        );
        assert!(
            phase_index(crate::OperationPhase::ComputingDominators)
                < phase_index(crate::OperationPhase::Analyzing)
        );
        assert!(graph.is_some());
        assert!(dominator.is_some());
        assert_eq!(
            normalized_analysis_bytes(&controlled),
            normalized_analysis_bytes(&legacy)
        );
    }

    #[tokio::test]
    async fn operation_cancelled_between_analysis_stages_returns_no_success_payload() {
        let fixture = write_graph_fixture_file();
        let request = request_for_fixture(fixture.path().to_str().unwrap());
        let observer = AnalysisCancellingObserver::default();

        let error = analyze_heap_controlled(request, &observer)
            .await
            .expect_err("cancelled analysis must not return a response");

        assert!(matches!(error, CoreError::OperationCancelled));
        assert!(
            observer.checks.load(Ordering::Acquire) > 0,
            "analysis must consult cancellation between expensive stages"
        );
    }

    #[tokio::test]
    async fn analyze_heap_with_plugins_empty_registry_byte_identical_to_analyze_heap() {
        // Hard regression gate (M15 Slice 15.F): a caller that constructs
        // `analyze_heap_with_plugins` with an empty `PluginRegistry` --
        // the state Mnemosyne's own CLI/MCP binaries ship in today, since
        // this milestone ships zero built-in analyzer plugins -- must get
        // byte-identical output to plain `analyze_heap`.
        let fixture = write_graph_fixture_file();
        let request = request_for_fixture(fixture.path().to_str().unwrap());
        let baseline = analyze_heap(request.clone()).await.unwrap();

        let registry = PluginRegistry::new();
        let via_plugins = analyze_heap_with_plugins(request, &registry).await.unwrap();

        assert!(via_plugins.plugin_results.is_empty());
        assert_eq!(
            normalized_analysis_bytes(&baseline),
            normalized_analysis_bytes(&via_plugins)
        );
    }

    #[tokio::test]
    async fn analyze_heap_with_plugins_surfaces_registered_analyzer_output() {
        // M15 Slice 15.F validation gate: a test-only `AnalyzerPlugin`
        // registers and its `analyze()` output appears in a full
        // `analyze_heap_with_plugins` pipeline run.
        use crate::plugin::test_support::DemoLeakNameAnalyzer;

        let fixture = write_graph_fixture_file();
        let request = request_for_fixture(fixture.path().to_str().unwrap());
        let baseline = analyze_heap(request.clone()).await.unwrap();

        let mut registry = PluginRegistry::new();
        registry.register_analyzer(Box::new(DemoLeakNameAnalyzer));
        let response = analyze_heap_with_plugins(request, &registry).await.unwrap();

        assert_eq!(response.plugin_results.len(), 1);
        assert_eq!(response.plugin_results[0].name, "demo-leak-name-analyzer");

        // Every other field must match the no-plugin baseline exactly --
        // registering an analyzer must not perturb the rest of the
        // pipeline's output.
        let mut without_plugin_results = response.clone();
        without_plugin_results.plugin_results = Vec::new();
        assert_eq!(
            normalized_analysis_bytes(&baseline),
            normalized_analysis_bytes(&without_plugin_results)
        );
    }

    #[tokio::test]
    async fn analyze_heap_back_compat_byte_identical() {
        const EXPECTED: &str = r#"{"summary":{"heap_path":"<fixture>","total_objects":2,"total_size_bytes":24,"file_size_bytes":314,"classes":[],"generated_at":{"secs_since_epoch":0,"nanos_since_epoch":0},"header":{"format":"JAVA PROFILE 1.0.2","identifier_size":4,"timestamp_millis":0},"total_records":6,"record_stats":[{"tag":12,"name":"HEAP_DUMP","count":1,"bytes":142},{"tag":1,"name":"STRING_IN_UTF8","count":3,"bytes":55},{"tag":2,"name":"LOAD_CLASS","count":2,"bytes":32}]},"leaks":[],"recommendations":["Graph-backed analysis complete. Retained sizes are computed from dominator tree."],"elapsed":{"secs":0,"nanos":0},"graph":{"node_count":2,"edge_count":1,"dominators":[{"name":"com.example.BigCache","class_name":"com.example.BigCache","object_id":"0x00001000","dominates":1,"immediate_dominator":null,"retained_size":24,"shallow_size":16}],"dominator_root_count":1},"ai":null,"histogram":{"group_by":"class","entries":[{"key":"com.example.BigCache","instance_count":1,"shallow_size":16,"retained_size":24},{"key":"java.lang.Object","instance_count":1,"shallow_size":8,"retained_size":8}],"total_instances":2,"total_shallow_size":24},"unreachable":{"total_count":0,"total_shallow_size":0,"by_class":[]}}"#;

        let fixture = write_graph_fixture_file();
        let request = request_for_fixture(fixture.path().to_str().unwrap());
        let response = analyze_heap(request).await.unwrap();
        let actual = String::from_utf8(normalized_analysis_bytes(&response)).unwrap();

        assert_eq!(actual, EXPECTED);
    }

    #[test]
    fn analyze_response_json_back_compat() {
        let mut value = serde_json::to_value(sample_analyze_response(
            AnalysisMode::Overview,
            Some(OverviewSummary::default()),
        ))
        .expect("sample response should serialize");
        let object = value
            .as_object_mut()
            .expect("serialized response should be an object");
        object.remove("mode");
        object.remove("overview");

        let response: AnalyzeResponse =
            serde_json::from_value(value).expect("should deserialize old JSON");
        assert_eq!(
            response.mode,
            AnalysisMode::Deep,
            "missing mode must default to Deep"
        );
        assert!(response.overview.is_none(), "missing overview must be None");
    }

    #[test]
    fn analyze_response_deep_mode_omits_new_fields() {
        let value = serde_json::to_value(sample_analyze_response(AnalysisMode::Deep, None))
            .expect("sample response should serialize");
        let object = value
            .as_object()
            .expect("serialized response should be an object");

        assert!(
            !object.contains_key("mode"),
            "deep mode should not add a new serialized field in slice A"
        );
        assert!(
            !object.contains_key("overview"),
            "missing overview should remain omitted"
        );
    }

    #[test]
    fn no_graph_provenance_is_partial() {
        let markers = no_graph_provenance("reason");
        assert_eq!(markers.len(), 1);
        assert_eq!(markers[0].kind, ProvenanceKind::Partial);
        assert!(markers[0]
            .detail
            .as_deref()
            .unwrap_or_default()
            .contains("not available"));
    }

    #[test]
    fn heap_diff_prefers_class_stats() {
        let before = summary_with_classes(
            "before.hprof",
            1_000,
            100,
            vec![ClassStat {
                name: "com.example.Cache".into(),
                instances: 10,
                total_size_bytes: 400,
                percentage: 40.0,
            }],
            Vec::new(),
        );

        let after = summary_with_classes(
            "after.hprof",
            1_600,
            120,
            vec![
                ClassStat {
                    name: "com.example.Cache".into(),
                    instances: 12,
                    total_size_bytes: 800,
                    percentage: 50.0,
                },
                ClassStat {
                    name: "com.example.New".into(),
                    instances: 4,
                    total_size_bytes: 400,
                    percentage: 25.0,
                },
            ],
            Vec::new(),
        );

        let diff = build_heap_diff(before, after);
        assert_eq!(Some(600), diff.delta_bytes);
        assert_eq!(Some(20), diff.delta_objects);
        // Summaries say nothing about classes; only object graphs do.
        assert!(diff.changed_classes.is_none());
    }

    // -- graph-backed leak tests -------------------------------------------

    use crate::graph::build_dominator_tree;
    use crate::hprof::{GcRoot, GcRootType, HeapObject, ObjectGraph, ObjectKind};

    /// Helper: build a programmatic ObjectGraph from a compact description.
    fn make_test_graph(objects: &[(u64, u64, u64, &[u64])], gc_roots: &[u64]) -> ObjectGraph {
        let mut graph = ObjectGraph::new(8);
        for &(id, class_id, size, refs) in objects {
            graph.objects.insert(
                id,
                HeapObject {
                    id,
                    class_id,
                    shallow_size: size,
                    references: refs.to_vec(),
                    field_data: Vec::new(),
                    kind: ObjectKind::Instance,
                },
            );
        }
        for &root_id in gc_roots {
            graph.gc_roots.push(GcRoot {
                object_id: root_id,
                root_type: GcRootType::StickyClass,
            });
        }
        graph
    }

    fn add_class(graph: &mut ObjectGraph, class_id: u64, name: &str) {
        graph.classes.insert(
            class_id,
            ClassInfo {
                class_obj_id: class_id,
                super_class_id: 0,
                class_loader_id: 0,
                instance_size: 16,
                name: Some(name.into()),
                instance_fields: Vec::new(),
                static_references: Vec::new(),
            },
        );
    }

    #[test]
    fn graph_backed_leaks_uses_retained_sizes() {
        // Root(1) → A(2) → B(3); shallow sizes: 10, 20, 30
        // Retained: 1=60, 2=50, 3=30
        let obj_graph = make_test_graph(
            &[
                (1, 0x100, 10, &[2]),
                (2, 0x100, 20, &[3]),
                (3, 0x100, 30, &[]),
            ],
            &[1],
        );
        let mut obj_graph = obj_graph;
        add_class(&mut obj_graph, 0x100, "com.example.CacheNode");
        let dom = build_dominator_tree(&obj_graph);
        let options = LeakDetectionOptions {
            min_severity: LeakSeverity::Low,
            package_filters: Vec::new(),
            leak_types: Vec::new(),
            accumulation_threshold: 10.0,
        };

        let leaks = graph_backed_leaks(&dom, &obj_graph, &options);
        assert!(!leaks.is_empty());
        // The top leak should have retained_size matching the dominator tree
        assert_eq!(leaks[0].retained_size_bytes, 60);
        assert_eq!(leaks[1].retained_size_bytes, 50);
        assert_eq!(leaks[2].retained_size_bytes, 30);
        assert!(leaks[0].suspect_score.is_some());
        assert_eq!(leaks[0].shallow_size_bytes, Some(10));
    }

    #[test]
    fn graph_backed_leaks_respects_package_filter() {
        let mut obj_graph = make_test_graph(&[(1, 0x100, 10, &[2]), (2, 0x200, 20, &[])], &[1]);
        add_class(&mut obj_graph, 0x100, "com.example.Cache");
        add_class(&mut obj_graph, 0x200, "byte[]");
        let dom = build_dominator_tree(&obj_graph);

        // Either separator names the package; a class outside it does not pass.
        for filter in ["com.example", "com/example"] {
            let options = LeakDetectionOptions {
                min_severity: LeakSeverity::Low,
                package_filters: vec![filter.into()],
                leak_types: Vec::new(),
                accumulation_threshold: 10.0,
            };
            let leaks = graph_backed_leaks(&dom, &obj_graph, &options);
            assert_eq!(leaks.len(), 1);
            assert_eq!(leaks[0].class_name, "com.example.Cache");
        }
    }

    #[test]
    fn graph_backed_leaks_have_empty_provenance() {
        let mut obj_graph = make_test_graph(&[(1, 0x100, 10, &[])], &[1]);
        add_class(&mut obj_graph, 0x100, "com.example.CacheRoot");
        let dom = build_dominator_tree(&obj_graph);
        let options = LeakDetectionOptions {
            min_severity: LeakSeverity::Low,
            package_filters: Vec::new(),
            leak_types: Vec::new(),
            accumulation_threshold: 10.0,
        };

        let leaks = graph_backed_leaks(&dom, &obj_graph, &options);
        assert!(!leaks.is_empty());
        assert!(
            leaks[0].provenance.is_empty(),
            "graph-backed leaks must have empty provenance (real data)"
        );
    }

    #[tokio::test]
    async fn detect_leaks_tries_graph_path() {
        use crate::test_fixtures::{HeapDumpBuilder, HprofBuilder};
        use std::io::Write;

        // Build an HPROF where the GC root IS an object in the heap.
        let mut builder = HprofBuilder::new(4);
        builder
            .add_string(1, "java/lang/Object")
            .add_string(2, "com/example/BigCache")
            .add_load_class(1, 0x100, 0, 1)
            .add_load_class(2, 0x200, 0, 2);

        let mut heap = HeapDumpBuilder::new(4);
        // Class dumps
        heap.add_class_dump(0x100, 0, 0, &[])
            .add_class_dump(0x200, 0x100, 0, &[]);
        // Root object that is also an instance
        heap.add_gc_root_java_frame(0x1000, 1, 0)
            .add_instance_dump(0x1000, 0x200, &[])
            .add_instance_dump(0x2000, 0x200, &[]);

        builder.add_heap_dump(heap.build());

        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(&builder.build()).unwrap();
        file.flush().unwrap();

        let options = LeakDetectionOptions {
            min_severity: LeakSeverity::Low,
            package_filters: Vec::new(),
            leak_types: Vec::new(),
            accumulation_threshold: 10.0,
        };

        let leaks = detect_leaks(file.path().to_str().unwrap(), options)
            .await
            .unwrap();
        // The fixture produces a valid HPROF with objects and a GC root that
        // is also in the objects map, so graph-backed path should succeed.
        assert!(!leaks.is_empty(), "detect_leaks should return results");
        // Graph-backed leaks have empty provenance (real data)
        for leak in &leaks {
            assert!(
                !leak
                    .provenance
                    .iter()
                    .any(|m| m.kind == ProvenanceKind::Synthetic),
                "graph-backed leaks must not have Synthetic provenance"
            );
        }
    }

    #[tokio::test]
    async fn detect_leaks_without_a_graph_is_an_error() {
        use std::io::Write;

        // No heap dump records, so there is no object graph
        let mut file = tempfile::NamedTempFile::new().unwrap();
        // Valid HPROF header but no heap dump records
        file.write_all(b"JAVA PROFILE 1.0.2\0").unwrap();
        file.write_all(&4u32.to_be_bytes()).unwrap();
        file.write_all(&0u64.to_be_bytes()).unwrap();
        file.flush().unwrap();

        let options = LeakDetectionOptions {
            min_severity: LeakSeverity::Low,
            package_filters: Vec::new(),
            leak_types: Vec::new(),
            accumulation_threshold: 10.0,
        };

        let result = detect_leaks(file.path().to_str().unwrap(), options).await;
        let message = result.expect_err("no graph means no answer").to_string();
        assert!(message.contains("not available"), "{message}");
    }

    #[test]
    fn suspect_scoring_orders_by_score() {
        let mut obj_graph = make_test_graph(
            &[
                (1, 0x100, 100, &[2]),
                (2, 0x200, 10, &[3, 4]),
                (3, 0x300, 200, &[]),
                (4, 0x300, 200, &[]),
            ],
            &[1],
        );
        add_class(&mut obj_graph, 0x100, "com.example.Root");
        add_class(&mut obj_graph, 0x200, "com.example.Accumulator");
        add_class(&mut obj_graph, 0x300, "com.example.Payload");
        let dom = build_dominator_tree(&obj_graph);
        let (suspects, _) = build_leak_suspects(
            &dom,
            &obj_graph,
            &LeakDetectionOptions::new(LeakSeverity::Low),
        );

        assert!(!suspects.is_empty());
        assert_eq!(suspects[0].class_name, "com.example.Accumulator");
        assert!(suspects[0].score > suspects[1].score);
    }

    #[test]
    fn suspect_marks_accumulation_points() {
        let mut obj_graph = make_test_graph(
            &[
                (1, 0x100, 64, &[2]),
                (2, 0x200, 4, &[3, 4]),
                (3, 0x300, 128, &[]),
                (4, 0x300, 128, &[]),
            ],
            &[1],
        );
        add_class(&mut obj_graph, 0x100, "com.example.Root");
        add_class(&mut obj_graph, 0x200, "com.example.BufferOwner");
        add_class(&mut obj_graph, 0x300, "com.example.Payload");
        let dom = build_dominator_tree(&obj_graph);
        let (suspects, _) = build_leak_suspects(
            &dom,
            &obj_graph,
            &LeakDetectionOptions::new(LeakSeverity::Low),
        );

        let accumulation = suspects
            .iter()
            .find(|suspect| suspect.class_name == "com.example.BufferOwner")
            .unwrap();
        assert!(accumulation.is_accumulation_point);
        assert!(accumulation.ratio > 10.0);
        assert!(accumulation.dominated_count > 1);
    }

    #[test]
    fn suspect_counts_are_right_when_suspects_are_nested() {
        let mut obj_graph = make_test_graph(
            &[
                (1, 0x100, 8, &[2]),
                (2, 0x100, 8, &[3, 5]),
                (3, 0x100, 8, &[4]),
                (4, 0x100, 8, &[]),
                (5, 0x100, 8, &[]),
            ],
            &[1],
        );
        add_class(&mut obj_graph, 0x100, "com.example.Node");
        let dom = build_dominator_tree(&obj_graph);
        let (suspects, _) = build_leak_suspects(
            &dom,
            &obj_graph,
            &LeakDetectionOptions::new(LeakSeverity::Low),
        );

        let mut counts: Vec<(ObjectId, u64)> = suspects
            .iter()
            .map(|suspect| (suspect.object_id, suspect.dominated_count))
            .collect();
        counts.sort_unstable();
        assert_eq!(counts, [(1, 4), (2, 3), (3, 1), (4, 0), (5, 0)]);
    }

    #[test]
    fn suspect_extracts_reference_chain() {
        let mut obj_graph = make_test_graph(
            &[
                (1, 0x100, 64, &[2]),
                (2, 0x200, 32, &[3]),
                (3, 0x300, 16, &[]),
            ],
            &[1],
        );
        add_class(&mut obj_graph, 0x100, "com.example.Root");
        add_class(&mut obj_graph, 0x200, "com.example.Manager");
        add_class(&mut obj_graph, 0x300, "com.example.Leak");
        let dom = build_dominator_tree(&obj_graph);
        let (suspects, _) = build_leak_suspects(
            &dom,
            &obj_graph,
            &LeakDetectionOptions::new(LeakSeverity::Low),
        );

        let leak = suspects
            .iter()
            .find(|suspect| suspect.class_name == "com.example.Leak")
            .unwrap();
        assert_eq!(
            leak.reference_chain,
            vec![
                "GC Root",
                "com.example.Root",
                "com.example.Manager",
                "com.example.Leak"
            ]
        );
    }

    #[test]
    fn class_level_diff_computes_graph_deltas() {
        let mut before_graph = make_test_graph(&[(1, 0x100, 10, &[2]), (2, 0x200, 20, &[])], &[1]);
        add_class(&mut before_graph, 0x100, "com.example.Root");
        add_class(&mut before_graph, 0x200, "com.example.Cache");

        let mut after_graph = make_test_graph(
            &[
                (1, 0x100, 10, &[2, 3]),
                (2, 0x200, 25, &[]),
                (3, 0x200, 25, &[]),
            ],
            &[1],
        );
        add_class(&mut after_graph, 0x100, "com.example.Root");
        add_class(&mut after_graph, 0x200, "com.example.Cache");

        let diff = crate::diff::class::compute_class_level_diff(&before_graph, &after_graph).deltas;

        assert_eq!(diff.len(), 2);
        let cache = diff
            .iter()
            .find(|entry| entry.class_name == "com.example.Cache")
            .unwrap();
        assert_eq!(cache.before_instances, 1);
        assert_eq!(cache.after_instances, 2);
        assert_eq!(cache.before_shallow_bytes, 20);
        assert_eq!(cache.after_shallow_bytes, 50);
        assert_eq!(cache.before_retained_bytes, 20);
        assert_eq!(cache.after_retained_bytes, 50);
    }
}

//! Core library for the Mnemosyne JVM memory debugging toolkit.
//!
//! This crate hosts the domain logic shared between the CLI
//! application and future MCP / IDE integrations.

// The MCP method catalogue is one large `json!` value.
#![recursion_limit = "256"]

pub mod analysis;
pub mod config;
pub mod diff;
pub mod errors;
pub mod fix;
pub mod graph;
pub mod hprof;
pub mod llm;
pub mod mapper;
pub mod mcp;
pub mod operation;
pub mod plugin;
pub mod policy;
pub mod prompts;
pub mod query;
pub mod report;
pub mod snapshot;
pub mod workflow;

pub use analysis::{
    focus_leaks, generate_ai_insights, generate_ai_insights_async, AiInsights, AiWireExchange,
    AiWireFormat, AnalysisMode, AnalyzeRequest, AnalyzeResponse, LeakDetectionOptions, LeakSuspect,
    ProvenanceKind, ProvenanceMarker, OVERVIEW_AUTO_THRESHOLD_BYTES,
};
pub use config::{
    AiConfig, AiMode, AiPromptConfig, AiProvider, AiSessionConfig, AiTaskDefinition, AiTaskKind,
    AnalysisConfig, AnalysisProfile, AppConfig, OutputFormat, ParserConfig,
};
pub use diff::{
    DiffMode, DiffRequest, IdentityStrategy, MatchQuality, ObjectDelta, ObjectDeltaKind,
    ObjectDiffReport, ObjectDiffTotals, ObjectFingerprint, Risk,
};
pub use errors::{CoreError, CoreResult};
pub use fix::{
    propose_fix, propose_fix_with_config, FixRequest, FixResponse, FixStyle, FixSuggestion,
};
pub use graph::{
    build_dominator_tree, build_histogram, depth_limit, enumerate_gc_paths, find_all_gc_paths,
    find_gc_path, resolve_live_instances_by_class, AllPathsRequest, DominatorNode, DominatorTree,
    GcPathNode, GcPathRequest, GcPathResult, GraphMetrics, HistogramEntry, HistogramGroupBy,
    HistogramResult, UnreachableClassEntry, UnreachableSet, VIRTUAL_ROOT_ID,
};
pub use hprof::{
    parse_heap, parse_hprof, parse_hprof_file, parse_hprof_file_controlled,
    parse_hprof_file_with_options, parse_hprof_file_with_options_controlled, parse_hprof_overview,
    parse_hprof_overview_file, parse_hprof_with_options, ClassLevelDelta, GcRootKind, HeapDiff,
    HeapParseJob, HeapSummary, HprofHeader, OverviewClassStat, OverviewClassStats,
    OverviewInstanceStat, OverviewOptions, OverviewSummary, OverviewThreadFrame, ParseOptions,
    DEFAULT_MAX_CLASS_TABLE_SIZE, DEFAULT_MAX_THREAD_FRAMES, DEFAULT_TOP_N_CLASSES,
    DEFAULT_TOP_N_INSTANCES,
};
pub use mapper::{CodeLocation, GitMetadata, MapToCodeRequest, SourceMapResult};
pub use operation::{
    cancellable, cancellable_future, observe_process, CancellationToken, NoopOperationObserver,
    OperationObserver, OperationPhase, OperationProgressSnapshot,
};
pub use plugin::{
    AnalyzerFinding, AnalyzerPlugin, AnalyzerResult, PluginRegistry, ReportFormatterPlugin,
};
pub use policy::{
    evaluate, evaluate_with_graph, Comparison, Evaluation, ModeRequirement, Policy, PolicyInput,
    PolicyResult, PolicyRule, Predicate, Severity, SkipReason, SkippedRule, Violation,
};
pub use report::{
    escape_controls, render_extra_reports, render_report, render_report_with_plugins,
    render_text_before_tables, ReportArtifact, ReportRequest,
};

#[cfg(any(test, feature = "test-fixtures"))]
pub use hprof::test_fixtures;

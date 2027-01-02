/// `println!` and friends panic when the reader of a pipe has gone, as in
/// `mnemosyne ... | head`. These drop the output instead, so the command still
/// finishes its work and keeps its exit code.
macro_rules! print {
    ($($arg:tt)*) => {
        write_or_ignore_closed_pipe(std::io::stdout(), format_args!($($arg)*))
    };
}
macro_rules! println {
    () => { print!("\n") };
    ($($arg:tt)*) => { print!("{}\n", format_args!($($arg)*)) };
}
macro_rules! eprintln {
    ($($arg:tt)*) => {
        write_or_ignore_closed_pipe(
            std::io::stderr(),
            format_args!("{}\n", format_args!($($arg)*)),
        )
    };
}

fn write_or_ignore_closed_pipe(mut stream: impl std::io::Write, text: std::fmt::Arguments<'_>) {
    if let Err(error) = stream.write_fmt(text) {
        if error.kind() != std::io::ErrorKind::BrokenPipe {
            panic!("failed to write output: {error}");
        }
    }
}

use mnemosyne_core::hprof::{last_heap_note, select_heap};
use std::{
    fs,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    process,
    sync::Mutex,
    time::Duration,
};

use anyhow::{Context, Result};
use clap::{Args, Parser, Subcommand, ValueEnum};
use comfy_table::{
    presets::ASCII_BORDERS_ONLY_CONDENSED, Attribute, Cell, CellAlignment, ContentArrangement,
    Table,
};
use console::{style, StyledObject};
mod config_loader;
use config_loader::{load_app_config, ConfigOrigin, LoadedConfig};
use indicatif::{ProgressBar, ProgressStyle};
use mnemosyne_core::snapshot::Snapshot;
use mnemosyne_core::{
    analysis::{
        analyze_heap, analyze_heap_capturing_graph, analyze_heap_from_graph,
        detect_leaks_from_graph, detect_leaks_with_graph, focus_leaks, generate_ai_chat_turn_async,
        generate_ai_insights_async, inspect_object_with_limit, load_graph_and_dominator,
        validate_leak_id, AnalysisMode, AnalyzeRequest, AnalyzeResponse, LeakDetectionOptions,
        LeakInsight, LeakKind, LeakSeverity, ProvenanceKind, OVERVIEW_AUTO_THRESHOLD_BYTES,
        REFERENCE_LIMIT,
    },
    config::{AnalysisProfile, AppConfig, OutputFormat},
    fix::{propose_fix_with_config, FixRequest, FixStyle},
    graph::{
        depth_limit, enumerate_gc_paths, find_all_gc_paths, find_all_gc_paths_in_graph,
        find_gc_path, AllPathsRequest, DominatorTree, GcPathRequest, GcPathResult,
        HistogramGroupBy,
    },
    hprof::{
        parse_heap, parse_hprof_overview_file, HeapParseJob, HeapSummary, ObjectGraph,
        OverviewOptions,
    },
    mapper::{map_to_code, MapToCodeRequest},
    mcp::{serve, McpServerOptions},
    observe_process, parse_hprof_file_with_options,
    policy::{
        render_github_actions_report, render_json_envelope, render_junit_report,
        render_text_report, PolicyRenderContext,
    },
    query::{
        answer_query, expand, html_report, open_row, parse_query, run_query, Answer, Arrange,
        CellValue, FlagValue, Objects, QueryError, ReportKind, QUERIES,
    },
    report::{
        cut_note,
        diff::{render as render_diff_report, Format as DiffRenderFormat},
        escape_controls,
        flamegraph::{
            collapse as collapse_flamegraph, render as render_flamegraph, CollapseOptions,
            FlameFormat, FlameRoot, FRAME_CEILING,
        },
        format_size,
        inspect::{render as render_inspect_report, Format as InspectRenderFormat},
        render_extra_reports, render_overview_report, render_report, render_text_before_tables,
        ReportArtifact, ReportRequest,
    },
    snapshot::{SnapshotManifest, SnapshotPayload, SnapshotStore, SNAPSHOT_SCHEMA_VERSION},
    CoreError, CoreResult, DiffMode, DiffRequest, IdentityStrategy, OperationObserver,
    OperationPhase, OperationProgressSnapshot, ParseOptions, Policy, PolicyInput, Predicate,
    Severity as PolicySeverity,
};
use tokio::signal;
use tracing::{info, warn};
use tracing_subscriber::util::SubscriberInitExt;

#[derive(Parser, Debug)]
#[command(author, version, about = "Mnemosyne JVM memory debugging copilot")]
struct Cli {
    #[command(subcommand)]
    command: Commands,

    /// Increase verbosity (can be passed multiple times)
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    verbose: u8,

    /// Explicit config file path
    #[arg(short = 'c', long = "config", value_name = "FILE", global = true)]
    config: Option<PathBuf>,

    /// In a file that holds several heaps, the one to read, from 1 [default: 1]
    #[arg(long, value_name = "N", global = true, value_parser = clap::value_parser!(u32).range(1..))]
    heap_number: Option<u32>,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Parse a heap dump and print a summary.
    Parse(ParseArgs),
    /// Detect potential memory leaks in a heap dump.
    Leaks(LeakArgs),
    /// Run the full AI-assisted analysis pipeline.
    Analyze(AnalyzeArgs),
    /// Evaluate a heap dump against a TOML policy and emit a CI result.
    CiCheck(CiCheckArgs),
    /// Render a flame graph from a heap dump (deep mode required).
    Flamegraph(FlameGraphArgs),
    /// Compare two heap dumps and highlight changes.
    Diff(DiffArgs),
    /// Map a leak candidate to likely source files.
    Map(MapArgs),
    /// Find a path from an object to its GC root.
    GcPath(GcPathArgs),
    /// Inspect a single object: fields, refs in/out, dominator context.
    Inspect(InspectArgs),
    /// Execute an OQL-style query against the heap graph, including retained instance fields on query paths.
    Query(QueryArgs),
    /// Run a named query on the heap or on a set of objects.
    Run(RunArgs),
    /// Write a report of the heap as one HTML file to send to someone.
    HtmlReport(HtmlReportArgs),
    /// Generate AI explanations for a leak candidate.
    Explain(ExplainArgs),
    /// Start a bounded leak-focused chat session.
    Chat(ChatArgs),
    /// Generate patch suggestions for a leak candidate.
    Fix(FixArgs),
    /// Start the Model Context Protocol (MCP) server.
    Serve(ServeArgs),
    /// Manage the parse-once-query-many snapshot cache.
    #[command(subcommand)]
    Snapshot(SnapshotCommand),
    /// Show the effective configuration.
    Config,
}

#[derive(Debug, Parser)]
struct ParseArgs {
    heap: PathBuf,
    #[arg(long, value_enum, default_value_t = ModeArg::Auto)]
    mode: ModeArg,
}

/// `--snapshot`/`--refresh` flags shared by every command that currently
/// calls the binary HPROF parser directly (`analyze`, `leaks`, `gc-path`,
/// `inspect`, `query`). Flattened into each command's args so the flags
/// have identical names/help text everywhere (M9 Slice 9.C).
#[derive(Args, Debug, Clone)]
struct SnapshotFlags {
    /// Load exactly this cached snapshot (SHA-256 hash or direct snapshot
    /// file path) instead of parsing the heap dump. Errors loudly if the
    /// entry is missing, corrupt, schema-mismatched, or stale relative to
    /// the given heap file -- never silently falls back to a fresh parse.
    #[arg(long = "snapshot", value_name = "HASH_OR_PATH")]
    snapshot: Option<String>,
    /// Always re-parse the heap dump and overwrite its snapshot cache
    /// entry, even if a fresh cached snapshot is already available.
    #[arg(long = "refresh")]
    refresh: bool,
    /// Keep the objects no GC root leads to; they are removed by default.
    /// Such a run reads and writes no snapshot.
    #[arg(long = "keep-unreachable", conflicts_with = "snapshot")]
    keep_unreachable: bool,
}

#[derive(Debug, Parser)]
struct LeakArgs {
    heap: PathBuf,
    #[arg(long, value_enum)]
    min_severity: Option<LeakSeverityArg>,
    #[arg(long = "package", value_name = "PKG", value_delimiter = ',')]
    packages: Vec<String>,
    #[arg(long = "leak-kind", value_enum, value_delimiter = ',')]
    leak_kind: Vec<LeakKindArg>,
    #[command(flatten)]
    snapshot_flags: SnapshotFlags,
}

#[derive(Debug, Parser)]
struct AnalyzeArgs {
    heap: PathBuf,
    #[arg(long, value_enum, default_value_t = ModeArg::Auto)]
    mode: ModeArg,
    #[arg(long, value_enum, default_value_t = OutputFormatArg::Text)]
    format: OutputFormatArg,
    #[arg(long)]
    profile: Option<ProfileArg>,
    #[arg(long = "group-by", value_enum, default_value_t = GroupByArg::Class)]
    group_by: GroupByArg,
    #[arg(short = 'o', long = "output-file", value_name = "FILE")]
    output: Option<PathBuf>,
    #[arg(long)]
    ai: bool,
    /// Enable thread inspection
    #[arg(long)]
    threads: bool,
    /// Enable string analysis (duplicate detection, waste quantification)
    #[arg(long)]
    strings: bool,
    /// Enable collection inspection (fill ratio, waste detection)
    #[arg(long)]
    collections: bool,
    /// Enable classloader analysis
    #[arg(long = "classloaders")]
    classloaders: bool,
    /// Show top-N largest instances
    #[arg(long = "top-instances")]
    top_instances: bool,
    /// Rank objects by incoming reference count ("group by referrer")
    #[arg(long = "by-referrer")]
    by_referrer: bool,
    /// Enable duplicate primitive-array content detection (byte[], char[],
    /// int[], ...; wasted-memory report, same shape as `--strings`)
    #[arg(long = "duplicate-arrays")]
    duplicate_arrays: bool,
    /// Number of results for top-N queries (threads, strings, top-instances)
    #[arg(long = "top-n", default_value_t = 10)]
    top_n: usize,
    /// Minimum collection backing capacity to report
    #[arg(long = "min-capacity", default_value_t = 16)]
    min_capacity: usize,
    #[arg(long = "package", value_name = "PKG", value_delimiter = ',')]
    packages: Vec<String>,
    #[arg(long = "leak-kind", value_enum, value_delimiter = ',')]
    leak_kind: Vec<LeakKindArg>,
    #[command(flatten)]
    snapshot_flags: SnapshotFlags,
}

#[derive(Args, Debug)]
struct CiCheckArgs {
    heap: PathBuf,
    #[arg(long)]
    policy: PathBuf,
    #[arg(long, value_enum, default_value_t = ModeArg::Auto)]
    mode: ModeArg,
    #[arg(long, value_enum, default_value_t = CiCheckFormat::Text)]
    format: CiCheckFormat,
    #[arg(long)]
    output: Option<PathBuf>,
    #[arg(long, value_enum, default_value_t = SeverityArg::Error)]
    fail_on: SeverityArg,
    /// Before-heap for `object_growth_threshold` rules (M10-B). Required
    /// when the loaded policy contains such a rule; otherwise unused.
    #[arg(long)]
    baseline: Option<PathBuf>,
}

#[derive(Args, Debug)]
struct FlameGraphArgs {
    heap: PathBuf,
    #[arg(short = 'o', long)]
    output: PathBuf,
    #[arg(long, value_enum, default_value_t = FlameRootArg::Dominator)]
    root: FlameRootArg,
    #[arg(long, value_enum, default_value_t = FlameFormatArg::Svg)]
    format: FlameFormatArg,
    #[arg(long, default_value_t = 0.001)]
    min_fraction: f64,
    #[arg(long)]
    title: Option<String>,
    /// Frames in the graph, at most 100000
    #[arg(long, default_value_t = 5000)]
    max_frames: usize,
    #[arg(long, value_enum, default_value_t = ModeArg::Auto)]
    mode: ModeArg,
}

#[derive(Debug, Parser)]
struct DiffArgs {
    before: PathBuf,
    after: PathBuf,
    #[arg(long, value_enum, default_value_t = DiffFormatArg::Text)]
    format: DiffFormatArg,
    #[arg(long, value_enum, default_value_t = DiffModeArg::Class)]
    mode: DiffModeArg,
    #[arg(long, value_enum, default_value_t = IdentityStrategyArg::ClassDominator)]
    identity_strategy: IdentityStrategyArg,
    #[arg(long, default_value_t = 10)]
    retained_bucket_bits: u8,
    #[arg(long, default_value_t = 1_048_576)]
    retained_change_threshold: u64,
    #[arg(long = "top", default_value_t = 50)]
    top: usize,
    #[arg(long = "object-diff-min-retained", default_value_t = 4 * 1024, hide_short_help = true)]
    object_diff_min_retained: u64,
    /// Accepted and ignored: field values are read from the dump.
    #[arg(long, hide = true)]
    #[allow(dead_code)]
    retain_field_data: bool,
    /// Cross-reference `--mode object` deltas against `detect_leaks()` on
    /// the after-heap, annotating matches with their leak severity
    /// (M10-B). Default off; every existing invocation is unaffected.
    #[arg(long)]
    cross_reference_leaks: bool,
}

#[derive(Debug, Parser)]
struct MapArgs {
    leak_id: String,
    #[arg(long)]
    class: Option<String>,
    #[arg(long = "project-root")]
    project_root: PathBuf,
    #[arg(long = "no-git", action = clap::ArgAction::SetTrue)]
    disable_git: bool,
}

#[derive(Debug, Parser)]
struct GcPathArgs {
    heap: PathBuf,
    #[arg(long = "object-id")]
    object_id: Option<String>,
    #[arg(long)]
    max_depth: Option<u32>,
    /// Return every enumerated GC root path (bounded by `--max-paths`)
    /// instead of only the shortest one.
    #[arg(long = "all-paths")]
    all_paths: bool,
    /// Find all GC root paths for every live instance of this class
    /// instead of a single `--object-id`. Mutually exclusive with
    /// `--object-id`.
    #[arg(long = "by-class", value_name = "CLASS_NAME")]
    by_class: Option<String>,
    /// Shared path-enumeration budget across the whole `--all-paths` /
    /// `--by-class` query (not per-path, not per-instance). At most 100000
    /// paths and a million objects on them; the list says when it is cut.
    #[arg(long = "max-paths", default_value_t = 20)]
    max_paths: usize,
    #[command(flatten)]
    snapshot_flags: SnapshotFlags,
}

#[derive(Debug, Parser)]
struct InspectArgs {
    heap: PathBuf,
    #[arg(long = "object-id")]
    object_id: String,
    /// Accepted and ignored: field values are read from the dump.
    #[arg(long, hide = true)]
    #[allow(dead_code)]
    retain_field_data: bool,
    #[arg(long, value_enum, default_value_t = InspectFormatArg::Text)]
    format: InspectFormatArg,
    /// List every reference, referrer and dominator child, not the first 100
    #[arg(long)]
    all_references: bool,
    #[command(flatten)]
    snapshot_flags: SnapshotFlags,
}

#[derive(Debug, Parser)]
struct QueryArgs {
    heap: PathBuf,
    query: String,
    /// Write every @gcRootPath whole and every row. By default long paths show
    /// only their ends and rows stop at a total size; this can be gigabytes.
    #[arg(long)]
    full_paths: bool,
    #[command(flatten)]
    snapshot_flags: SnapshotFlags,
}

#[derive(Debug, Parser)]
#[command(after_help = run_help())]
struct RunArgs {
    heap: PathBuf,
    #[command(flatten)]
    snapshot_flags: SnapshotFlags,
    /// List the objects that row N (from 1) of the result stands for.
    #[arg(long, value_name = "N")]
    row: Option<usize>,
    /// With --row on `immediate_dominators`: list the row's dominated objects,
    /// not its dominators.
    #[arg(long, requires = "row")]
    dominated: bool,
    /// Show the level under a row of a tree: one row number (from 1) per
    /// level, such as `2,1`.
    #[arg(long, value_name = "N,N", value_delimiter = ',')]
    expand: Vec<usize>,
    /// Sort by a column: numbers descending and text ascending, unless
    /// `:asc` or `:desc` follows the name.
    #[arg(long, value_name = "COLUMN[:asc|:desc]")]
    sort: Option<String>,
    /// Keep the rows whose column matches, once per column. Text: a regular
    /// expression found in the value. Numbers: n, >n, >=n, <n, <=n, !=n,
    /// lo..hi, lo.., ..hi; `!` before it inverts.
    #[arg(long, value_name = "COLUMN=CRITERIA")]
    filter: Vec<String>,
    /// Skip this many rows.
    #[arg(long, value_name = "N", default_value_t = 0)]
    offset: usize,
    /// Show at most this many rows, and say what comes after them.
    #[arg(long, value_name = "N")]
    limit: Option<usize>,
    /// The query name, then its objects (class name patterns, addresses
    /// (0x…), OQL selects ending in `;`) and its flags. Options of `run`
    /// itself go before the query name.
    #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
    command: Vec<String>,
}

#[derive(Debug, Parser)]
struct HtmlReportArgs {
    heap: PathBuf,
    /// Which report.
    #[arg(value_parser = ReportKind::NAMES)]
    report: String,
    #[arg(short = 'o', long = "output-file", value_name = "FILE")]
    output: PathBuf,
    /// Write the same data as JSON instead.
    #[arg(long)]
    json: bool,
    #[command(flatten)]
    snapshot_flags: SnapshotFlags,
}

#[derive(Debug, Parser)]
struct ExplainArgs {
    heap: PathBuf,
    #[arg(long = "leak-id")]
    leak_id: Option<String>,
    #[arg(long, value_enum)]
    min_severity: Option<LeakSeverityArg>,
    #[arg(long = "package", value_name = "PKG", value_delimiter = ',')]
    packages: Vec<String>,
    #[arg(long = "leak-kind", value_enum, value_delimiter = ',')]
    leak_kind: Vec<LeakKindArg>,
}

#[derive(Debug, Parser)]
struct ChatArgs {
    heap: PathBuf,
}

#[derive(Debug, Parser)]
struct FixArgs {
    heap: PathBuf,
    #[arg(long = "leak-id")]
    leak_id: Option<String>,
    #[arg(long = "project-root")]
    project_root: Option<PathBuf>,
    #[arg(long, value_enum, default_value_t = FixStyleArg::Minimal)]
    style: FixStyleArg,
}

#[derive(Debug, Parser)]
struct ServeArgs {
    #[arg(long, default_value = "127.0.0.1")]
    host: String,
    #[arg(long, default_value_t = 0)]
    port: u16,
}

/// `mnemosyne snapshot save|load|list|rm` -- direct management of the
/// parse-once-query-many snapshot cache (M9 Slice 9.C), separate from the
/// additive `--snapshot`/`--refresh` flags on `analyze`/`leaks`/`gc-path`/
/// `inspect`/`query`.
#[derive(Subcommand, Debug)]
enum SnapshotCommand {
    /// Parse a heap dump and cache its object graph + dominator tree for
    /// fast re-open by later commands.
    Save(SnapshotSaveArgs),
    /// Load a cached snapshot by hash or file path and print its manifest.
    /// Does not run any analysis -- pairs with `--snapshot` on other
    /// commands.
    Load(SnapshotLoadArgs),
    /// List every snapshot currently in the cache.
    List,
    /// Remove a cached snapshot by hash.
    Rm(SnapshotRmArgs),
}

#[derive(Debug, Parser)]
struct SnapshotSaveArgs {
    heap: PathBuf,
    /// Override the default cache root for this save only.
    #[arg(short = 'o', long = "output", value_name = "DIR")]
    output: Option<PathBuf>,
}

#[derive(Debug, Parser)]
struct SnapshotLoadArgs {
    /// SHA-256 hash or direct snapshot file path.
    key: String,
}

#[derive(Debug, Parser)]
struct SnapshotRmArgs {
    /// SHA-256 hash of the snapshot to remove.
    key: String,
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum LeakSeverityArg {
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum CiCheckFormat {
    Text,
    Json,
    Junit,
    #[value(name = "github-actions")]
    GithubActions,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum SeverityArg {
    Info,
    Warning,
    Error,
    Critical,
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum OutputFormatArg {
    Text,
    Toon,
    Markdown,
    Html,
    Json,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
enum DiffFormatArg {
    Text,
    Json,
    Toon,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
enum InspectFormatArg {
    Text,
    Json,
    Toon,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum ModeArg {
    Auto,
    Deep,
    Overview,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum DiffModeArg {
    Class,
    Object,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum IdentityStrategyArg {
    #[value(name = "class+retained")]
    ClassRetained,
    #[value(name = "class+dominator")]
    ClassDominator,
    #[value(name = "full-fingerprint")]
    FullFingerprint,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum FlameRootArg {
    Dominator,
    ClassHierarchy,
    GcRootPath,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum FlameFormatArg {
    Svg,
    FoldedStack,
    Json,
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum FixStyleArg {
    Minimal,
    Defensive,
    Comprehensive,
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum LeakKindArg {
    Unknown,
    Cache,
    Coroutine,
    Thread,
    HttpResponse,
    ClassLoader,
    Collection,
    Listener,
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum GroupByArg {
    Class,
    Package,
    #[value(name = "classloader")]
    Classloader,
    Superclass,
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum ProfileArg {
    #[value(name = "overview")]
    Overview,
    #[value(name = "incident-response")]
    IncidentResponse,
    #[value(name = "ci-regression")]
    CiRegression,
}

impl From<LeakSeverityArg> for LeakSeverity {
    fn from(value: LeakSeverityArg) -> Self {
        match value {
            LeakSeverityArg::Low => LeakSeverity::Low,
            LeakSeverityArg::Medium => LeakSeverity::Medium,
            LeakSeverityArg::High => LeakSeverity::High,
            LeakSeverityArg::Critical => LeakSeverity::Critical,
        }
    }
}

impl From<SeverityArg> for PolicySeverity {
    fn from(value: SeverityArg) -> Self {
        match value {
            SeverityArg::Info => PolicySeverity::Info,
            SeverityArg::Warning => PolicySeverity::Warning,
            SeverityArg::Error => PolicySeverity::Error,
            SeverityArg::Critical => PolicySeverity::Critical,
        }
    }
}

impl From<OutputFormatArg> for OutputFormat {
    fn from(value: OutputFormatArg) -> Self {
        match value {
            OutputFormatArg::Text => OutputFormat::Text,
            OutputFormatArg::Toon => OutputFormat::Toon,
            OutputFormatArg::Markdown => OutputFormat::Markdown,
            OutputFormatArg::Html => OutputFormat::Html,
            OutputFormatArg::Json => OutputFormat::Json,
        }
    }
}

impl From<DiffFormatArg> for DiffRenderFormat {
    fn from(value: DiffFormatArg) -> Self {
        match value {
            DiffFormatArg::Text => DiffRenderFormat::Text,
            DiffFormatArg::Json => DiffRenderFormat::Json,
            DiffFormatArg::Toon => DiffRenderFormat::Toon,
        }
    }
}

impl From<InspectFormatArg> for InspectRenderFormat {
    fn from(value: InspectFormatArg) -> Self {
        match value {
            InspectFormatArg::Text => InspectRenderFormat::Text,
            InspectFormatArg::Json => InspectRenderFormat::Json,
            InspectFormatArg::Toon => InspectRenderFormat::Toon,
        }
    }
}

impl From<ModeArg> for AnalysisMode {
    fn from(value: ModeArg) -> Self {
        match value {
            ModeArg::Auto => AnalysisMode::Auto,
            ModeArg::Deep => AnalysisMode::Deep,
            ModeArg::Overview => AnalysisMode::Overview,
        }
    }
}

impl From<FlameRootArg> for FlameRoot {
    fn from(value: FlameRootArg) -> Self {
        match value {
            FlameRootArg::Dominator => FlameRoot::Dominator,
            FlameRootArg::ClassHierarchy => FlameRoot::ClassHierarchy,
            FlameRootArg::GcRootPath => FlameRoot::GcRootPath,
        }
    }
}

impl From<FlameFormatArg> for FlameFormat {
    fn from(value: FlameFormatArg) -> Self {
        match value {
            FlameFormatArg::Svg => FlameFormat::Svg,
            FlameFormatArg::FoldedStack => FlameFormat::FoldedStack,
            FlameFormatArg::Json => FlameFormat::Json,
        }
    }
}

impl From<FixStyleArg> for FixStyle {
    fn from(value: FixStyleArg) -> Self {
        match value {
            FixStyleArg::Minimal => FixStyle::Minimal,
            FixStyleArg::Defensive => FixStyle::Defensive,
            FixStyleArg::Comprehensive => FixStyle::Comprehensive,
        }
    }
}

impl From<LeakKindArg> for LeakKind {
    fn from(value: LeakKindArg) -> Self {
        match value {
            LeakKindArg::Unknown => LeakKind::Unknown,
            LeakKindArg::Cache => LeakKind::Cache,
            LeakKindArg::Coroutine => LeakKind::Coroutine,
            LeakKindArg::Thread => LeakKind::Thread,
            LeakKindArg::HttpResponse => LeakKind::HttpResponse,
            LeakKindArg::ClassLoader => LeakKind::ClassLoader,
            LeakKindArg::Collection => LeakKind::Collection,
            LeakKindArg::Listener => LeakKind::Listener,
        }
    }
}

impl From<GroupByArg> for HistogramGroupBy {
    fn from(value: GroupByArg) -> Self {
        match value {
            GroupByArg::Class => HistogramGroupBy::Class,
            GroupByArg::Package => HistogramGroupBy::Package,
            GroupByArg::Classloader => HistogramGroupBy::ClassLoader,
            GroupByArg::Superclass => HistogramGroupBy::Superclass,
        }
    }
}

impl From<DiffModeArg> for DiffMode {
    fn from(value: DiffModeArg) -> Self {
        match value {
            DiffModeArg::Class => DiffMode::Class,
            DiffModeArg::Object => DiffMode::Object,
        }
    }
}

impl From<IdentityStrategyArg> for IdentityStrategy {
    fn from(value: IdentityStrategyArg) -> Self {
        match value {
            IdentityStrategyArg::ClassRetained => IdentityStrategy::ClassRetained,
            IdentityStrategyArg::ClassDominator => IdentityStrategy::ClassDominator,
            IdentityStrategyArg::FullFingerprint => IdentityStrategy::FullFingerprint,
        }
    }
}

impl From<ProfileArg> for AnalysisProfile {
    fn from(value: ProfileArg) -> Self {
        match value {
            ProfileArg::Overview => AnalysisProfile::Overview,
            ProfileArg::IncidentResponse => AnalysisProfile::IncidentResponse,
            ProfileArg::CiRegression => AnalysisProfile::CiRegression,
        }
    }
}

#[tokio::main]
async fn main() {
    if let Err(err) = run().await {
        print_cli_error(&err);

        process::exit(1);
    }
}

async fn run() -> Result<()> {
    install_tracing();

    let cli = Cli::parse();
    observe_process(Box::new(StderrProgress {
        json: std::env::var(PROGRESS_ENV).is_ok_and(|value| value == "json"),
    }));
    let loaded_config = load_app_config(cli.config.as_deref()).map_err(map_config_error)?;

    if let Some(number) = cli.heap_number {
        select_heap(number);
    }

    match cli.command {
        Commands::Parse(args) => handle_parse(args, &loaded_config.data).await?,
        Commands::Leaks(args) => handle_leaks(args, &loaded_config.data).await?,
        Commands::Analyze(args) => handle_analyze(args, &loaded_config.data).await?,
        Commands::CiCheck(args) => handle_ci_check(args, &loaded_config.data).await?,
        Commands::Flamegraph(args) => handle_flamegraph(args).await?,
        Commands::Diff(args) => handle_diff(args).await?,
        Commands::Map(args) => handle_map(args).await?,
        Commands::GcPath(args) => handle_gc_path(args).await?,
        Commands::Inspect(args) => handle_inspect(args).await?,
        Commands::Query(args) => handle_query(args).await?,
        Commands::HtmlReport(args) => handle_html_report(args)?,
        Commands::Run(args) => handle_run(args)?,
        Commands::Explain(args) => handle_explain(args, &loaded_config.data).await?,
        Commands::Chat(args) => handle_chat(args, &loaded_config.data).await?,
        Commands::Fix(args) => handle_fix(args, &loaded_config.data).await?,
        Commands::Serve(args) => handle_serve(args, &loaded_config.data).await?,
        Commands::Snapshot(cmd) => handle_snapshot(cmd).await?,
        Commands::Config => handle_config(&loaded_config)?,
    }

    if let Some(note) = last_heap_note() {
        eprintln!("note: {note}");
    }

    Ok(())
}

async fn handle_parse(args: ParseArgs, cfg: &AppConfig) -> Result<()> {
    validate_heap_file(&args.heap)?;

    let resolved_mode = resolve_cli_mode(&args.heap, args.mode)?;

    if resolved_mode == AnalysisMode::Overview {
        let pb = start_spinner("Parsing heap dump in overview mode...");
        let summary = parse_hprof_overview_file(&args.heap, &OverviewOptions::default())
            .with_context(|| format!("Failed to parse heap dump: {}", args.heap.display()))?;
        finish_spinner(&pb, "Parsed heap dump overview.");
        let report = render_overview_report(&summary, OutputFormat::Text)?;
        println!("{}", report.contents);
        return Ok(());
    }

    let job = HeapParseJob {
        path: args.heap.to_string_lossy().into(),
        include_strings: false,
        max_objects: cfg.parser.max_objects,
    };
    let pb = start_spinner("Parsing heap dump...");
    let summary = parse_heap(&job)
        .with_context(|| format!("Failed to parse heap dump: {}", args.heap.display()))?;
    finish_spinner(&pb, "Parsed heap dump.");
    print_summary(&summary);
    Ok(())
}

async fn handle_leaks(args: LeakArgs, cfg: &AppConfig) -> Result<()> {
    validate_heap_file(&args.heap)?;

    let mut options = LeakDetectionOptions::from(&cfg.analysis);
    if let Some(sev) = args.min_severity {
        options.min_severity = sev.into();
    }
    if !args.packages.is_empty() {
        options.package_filters = args.packages.clone();
    }
    if !args.leak_kind.is_empty() {
        options.leak_types = args.leak_kind.iter().copied().map(LeakKind::from).collect();
    }

    let pb = start_spinner("Detecting leaks...");
    let heap_path_str = args.heap.to_string_lossy().into_owned();
    let leaks = match resolve_leaks(
        &heap_path_str,
        args.snapshot_flags.snapshot.as_deref(),
        args.snapshot_flags.refresh,
        args.snapshot_flags.keep_unreachable,
        options,
    )
    .await
    {
        Ok(leaks) => leaks,
        Err(err) => {
            if snapshot_exit_code(&err).is_some() {
                exit_snapshot_with_error(err);
            }
            return Err(err).with_context(|| {
                format!(
                    "Failed to detect leaks from heap dump: {}",
                    args.heap.display()
                )
            });
        }
    };
    finish_spinner(&pb, "Leak detection complete.");
    if !leaks.is_empty() {
        println!("{}", bold_label("Potential leaks:"));
        let (table, truncated_leak_ids, truncated_class_names) = build_leaks_table(&leaks);
        println!("{table}");
        print_leak_cut(&leaks);
        print_full_value_section("Full leak IDs for truncated rows:", &truncated_leak_ids);
        print_full_value_section(
            "Full class names for truncated leak rows:",
            &truncated_class_names,
        );
        for leak in &leaks {
            println!("  {} {}", bold_label("Leak:"), leak.id);
            println!(
                "    {} {}",
                bold_label("Description:"),
                leak.description.trim()
            );
            if !leak.provenance.is_empty() {
                println!("    {}", bold_label("Provenance:"));
                for marker in &leak.provenance {
                    let detail = marker.detail.as_deref().unwrap_or("");
                    println!("      [{}] {detail}", styled_provenance(marker.kind));
                }
            }
            println!();
        }
    } else {
        println!("{}", bold_label("No leak suspects detected."));
    }
    Ok(())
}

async fn handle_analyze(args: AnalyzeArgs, base_config: &AppConfig) -> Result<()> {
    validate_heap_file(&args.heap)?;

    let mut config = base_config.clone();
    config.output = args.format.into();
    let resolved_mode = resolve_cli_mode(&args.heap, args.mode)?;
    let profile = args.profile.map(AnalysisProfile::from);
    let use_ai = args.ai || config.ai.enabled;
    config.ai.enabled = use_ai;
    if !args.packages.is_empty() {
        config.analysis.packages = args.packages.clone();
    }
    if !args.leak_kind.is_empty() {
        config.analysis.leak_types = args.leak_kind.iter().copied().map(LeakKind::from).collect();
    }
    let leak_options = LeakDetectionOptions::from(&config.analysis);

    let mut enable_threads = args.threads;
    let mut enable_strings = args.strings;
    let mut enable_collections = args.collections;
    let mut enable_classloaders = args.classloaders;
    let mut enable_top_instances = args.top_instances;
    let enable_by_referrer = args.by_referrer;
    let mut enable_duplicate_arrays = args.duplicate_arrays;
    let mut top_n = args.top_n;
    let mut min_capacity = args.min_capacity;

    if let Some(profile) = profile {
        match profile {
            AnalysisProfile::Overview => {
                enable_threads = false;
                enable_strings = false;
                enable_collections = false;
                enable_classloaders = false;
                enable_top_instances = false;
                enable_duplicate_arrays = false;
                top_n = 10;
                min_capacity = 16;
            }
            AnalysisProfile::IncidentResponse => {
                enable_threads = true;
                enable_strings = true;
                enable_collections = true;
                enable_classloaders = true;
                enable_top_instances = true;
                enable_duplicate_arrays = true;
                top_n = top_n.max(15);
                min_capacity = min_capacity.max(32);
            }
            AnalysisProfile::CiRegression => {
                enable_threads = false;
                enable_strings = false;
                enable_collections = false;
                enable_classloaders = false;
                enable_top_instances = true;
                enable_duplicate_arrays = false;
                top_n = 5;
                min_capacity = 64;
            }
        }
    }

    if resolved_mode == AnalysisMode::Overview {
        let pb = start_spinner("Analyzing heap dump in overview mode...");
        if use_ai {
            warn!(
                "AI insights requested in overview mode; skipping AI because overview mode does not build the object graph"
            );
        }

        let not_shown: Vec<&str> = [
            (enable_threads, "--threads"),
            (enable_strings, "--strings"),
            (enable_collections, "--collections"),
            (enable_classloaders, "--classloaders"),
            (enable_top_instances, "--top-instances"),
            (enable_by_referrer, "--by-referrer"),
            (enable_duplicate_arrays, "--duplicate-arrays"),
        ]
        .into_iter()
        .filter_map(|(enabled, flag)| enabled.then_some(flag))
        .collect();
        if !not_shown.is_empty() {
            eprintln!(
                "Not shown in overview mode: {}. Use --mode deep.",
                not_shown.join(", ")
            );
        }

        let overview_options = OverviewOptions {
            top_n_classes: top_n,
            top_n_instances: top_n,
            ..OverviewOptions::default()
        };
        let summary = parse_hprof_overview_file(&args.heap, &overview_options)
            .with_context(|| format!("Failed to analyze heap dump: {}", args.heap.display()))?;
        finish_spinner(&pb, "Overview analysis complete.");

        let report = render_overview_report(&summary, config.output.clone())?;
        if emit_report(&report, args.output.as_deref())? {
            println!("{}", report.contents);
        }
        return Ok(());
    }

    let pb = start_spinner("Analyzing heap dump...");
    if use_ai {
        pb.println("AI insights enabled...");
    }

    let heap_path_str = args.heap.to_string_lossy().into_owned();
    let analyze_request = AnalyzeRequest {
        heap_path: heap_path_str.clone(),
        config: config.clone(),
        leak_options,
        enable_ai: use_ai,
        histogram_group_by: args.group_by.into(),
        enable_classloaders,
        enable_threads,
        enable_strings,
        enable_collections,
        enable_top_instances,
        enable_by_referrer,
        enable_duplicate_arrays,
        keep_unreachable: args.snapshot_flags.keep_unreachable,
        top_n,
        min_collection_capacity: min_capacity,
        min_duplicate_count: 2,
    };
    let response = match resolve_analyze_response(
        &heap_path_str,
        args.snapshot_flags.snapshot.as_deref(),
        args.snapshot_flags.refresh,
        analyze_request,
    )
    .await
    {
        Ok(response) => response,
        Err(err) => {
            if snapshot_exit_code(&err).is_some() {
                exit_snapshot_with_error(err);
            }
            return Err(err)
                .with_context(|| format!("Failed to analyze heap dump: {}", args.heap.display()));
        }
    };
    finish_spinner(&pb, "Analysis complete.");

    let output_format = config.output.clone();
    // On the terminal the tables below show some of the sections.
    let tables_follow = args.output.is_none()
        && matches!(output_format, OutputFormat::Text)
        && !matches!(response.mode, AnalysisMode::Overview);
    let mut report = if tables_follow {
        ReportArtifact {
            mime_type: "text/plain".into(),
            contents: render_text_before_tables(&response),
        }
    } else {
        render_report(&ReportRequest {
            analysis: response.clone(),
            format: output_format.clone(),
        })?
    };
    if args.output.is_some() && matches!(output_format, OutputFormat::Text) {
        report
            .contents
            .push_str(&render_extra_reports(&response, &OutputFormat::Text));
    }

    if emit_report(&report, args.output.as_deref())? {
        println!("{}", report.contents);
        if matches!(output_format, OutputFormat::Text) {
            if let Some(histogram) = &response.histogram {
                println!();
                println!(
                    "{}",
                    bold_label(&format!("Histogram (grouped by {:?}):", histogram.group_by))
                );
                println!("{}", build_histogram_table(histogram));
                print_cut(histogram.entries.len(), "groups");
            }

            if let Some(top_instances) = &response.top_instances {
                println!();
                println!("{}", bold_label("Top Instances by Size:"));
                println!("{}", build_top_instances_table(top_instances));
                let shown = top_instances.instances.len();
                if let Some(note) = cut_note(shown, top_instances.total_count as u64, "objects") {
                    println!("{note}");
                }
            }

            if let Some(referrers) = &response.referrer_report {
                println!();
                println!(
                    "{}",
                    bold_label(&format!(
                        "Top referenced objects (by incoming reference count, {} considered):",
                        referrers.total_objects_considered
                    ))
                );
                println!("{}", build_referrer_table(referrers));
                let total = referrers.total_objects_considered as u64;
                if let Some(note) = cut_note(referrers.entries.len(), total, "objects") {
                    println!("{note}");
                }
            }

            if let Some(threads) = &response.thread_report {
                println!();
                println!(
                    "{}",
                    bold_label(&format!(
                        "Thread Report ({} threads):",
                        threads.total_thread_count
                    ))
                );
                println!(
                    "  {} {}",
                    bold_label("Total retained:"),
                    format_size(threads.total_thread_retained)
                );
                println!("{}", build_thread_table(threads));
                let total = threads.total_thread_count as u64;
                if let Some(note) = cut_note(threads.top_retainers.len(), total, "threads") {
                    println!("{note}");
                }
                print_thread_stacks(threads);
            }

            if let Some(classloaders) = &response.classloader_report {
                println!();
                println!("{}", bold_label("ClassLoader Report:"));
                println!("{}", build_classloader_table(classloaders));
                print_cut(classloaders.loaders.len(), "class loaders");
                print_classloader_duplicates(classloaders);
                if let Some(note) = classloaders.same_loader_note() {
                    println!("\n{note}");
                }
                print_classloader_leak_candidates(classloaders);
            }

            if let Some(strings) = &response.string_report {
                println!();
                println!(
                    "{}",
                    bold_label(&format!(
                        "String Analysis ({} strings, {} unique):",
                        strings.total_strings, strings.unique_strings
                    ))
                );
                println!(
                    "  {} {}",
                    bold_label("Total duplicate waste:"),
                    format_size(strings.total_duplicate_waste)
                );
                println!("{}", build_string_duplicates_table(strings));
                print_cut(strings.duplicate_groups.len(), "duplicate groups");
            }

            if let Some(arrays) = &response.array_report {
                print_array_duplicates(arrays);
            }

            if let Some(collections) = &response.collection_report {
                println!();
                println!(
                    "{}",
                    bold_label(&format!(
                        "Collection Report ({} HashMap, HashSet, ArrayList and ConcurrentHashMap \
                         with capacity {} or more; subclasses are not counted):",
                        collections.total_collections, collections.min_capacity
                    ))
                );
                if collections.unread_collections > 0 {
                    println!(
                        "  {} {} (left out of the numbers below)",
                        bold_label("Size not available:"),
                        collections.unread_collections
                    );
                }
                println!(
                    "  {} {}",
                    bold_label("Total waste:"),
                    format_size(collections.total_waste_bytes)
                );
                println!(
                    "  {} {}",
                    bold_label("Empty collections:"),
                    collections.empty_collections
                );
                println!(
                    "  Listed: {} of the {} at most 25% full, most waste first.",
                    collections.oversized_collections.len().min(10),
                    collections.oversized_collections.len()
                );
                println!("{}", build_collection_table(collections));
            }
        }
    }
    Ok(())
}

async fn handle_flamegraph(args: FlameGraphArgs) -> Result<()> {
    validate_heap_file(&args.heap)?;

    let file_size_bytes = fs::metadata(&args.heap)?.len();
    let requested_mode = AnalysisMode::from(args.mode);
    let resolved_mode = requested_mode.resolve(file_size_bytes);

    info!(
        heap_path = %args.heap.display(),
        requested_mode = ?requested_mode,
        resolved_mode = ?resolved_mode,
        file_size_bytes,
        "Resolved flamegraph CLI mode"
    );

    match requested_mode {
        AnalysisMode::Overview => {
            exit_flamegraph_with_error("flame graph requires deep mode; received --mode overview");
        }
        AnalysisMode::Auto if resolved_mode == AnalysisMode::Overview => {
            exit_flamegraph_with_error(
                "flame graph requires deep mode; current heap size triggers auto-overview; pass --mode deep to override",
            );
        }
        AnalysisMode::Deep if file_size_bytes > OVERVIEW_AUTO_THRESHOLD_BYTES => {
            warn!(
                heap_path = %args.heap.display(),
                file_size_bytes,
                "deep-mode flame graph on a large dump may exhaust host memory"
            );
        }
        _ => {}
    }

    if resolved_mode != AnalysisMode::Deep {
        exit_flamegraph_with_error(
            "flame graph requires deep mode; analysis did not resolve to deep mode",
        );
    }

    let strategy = FlameRoot::from(args.root);
    let format = FlameFormat::from(args.format);
    let collapse_options = CollapseOptions {
        min_fraction: args.min_fraction,
        max_frames: args.max_frames,
    };

    let pb = start_spinner("Building flame graph...");
    let (graph, dom) = load_graph_and_dominator(&args.heap.to_string_lossy())
        .await
        .with_context(|| format!("Failed to analyze heap dump: {}", args.heap.display()))?;

    let stacks = collapse_flamegraph(strategy, &graph, &dom, &collapse_options);
    let output_file = fs::File::create(&args.output)
        .with_context(|| format!("Failed to create output file: {}", args.output.display()))?;
    let mut writer = BufWriter::new(output_file);
    render_flamegraph(&stacks, format, args.title.as_deref(), &mut writer)
        .with_context(|| format!("Failed to render flame graph: {}", args.output.display()))?;
    writer
        .flush()
        .with_context(|| format!("Failed to flush output file: {}", args.output.display()))?;
    finish_spinner(&pb, "Flame graph complete.");

    println!(
        "flame graph written: {} (strategy={}, format={}, frames={}, total_bytes={}, truncated_to_other={}, heap_bytes={}, not_shown={})",
        args.output.display(),
        flame_root_label(stacks.strategy),
        flame_format_label(format),
        stacks.frame_count,
        stacks.total_weight,
        stacks.truncated_to_other,
        stacks.heap_bytes,
        stacks.not_shown(),
    );
    if args.max_frames > FRAME_CEILING {
        println!("--max-frames was cut to {FRAME_CEILING}, the most a flame graph holds");
    }

    Ok(())
}

async fn handle_diff(args: DiffArgs) -> Result<()> {
    let diff = match async {
        validate_heap_file(&args.before)?;
        validate_heap_file(&args.after)?;

        let pb = start_spinner("Diffing heap dumps...");
        let result = mnemosyne_core::diff::run_diff(DiffRequest {
            before_path: args.before.to_string_lossy().into_owned(),
            after_path: args.after.to_string_lossy().into_owned(),
            mode: args.mode.into(),
            identity_strategy: args.identity_strategy.into(),
            retained_bucket_bits: args.retained_bucket_bits,
            min_retained_bytes: args.object_diff_min_retained,
            retained_change_threshold: args.retained_change_threshold,
            top_n: args.top,
            cross_reference_leaks: args.cross_reference_leaks,
        })
        .await
        .with_context(|| {
            format!(
                "Failed to diff heap dumps: {} -> {}",
                args.before.display(),
                args.after.display()
            )
        });

        match result {
            Ok(diff_result) => {
                finish_spinner(&pb, "Heap diff complete.");
                Ok(diff_result)
            }
            Err(err) => {
                finish_spinner(&pb, "Heap diff failed.");
                Err(err)
            }
        }
    }
    .await
    {
        Ok(mnemosyne_core::diff::DiffResult::Class(diff))
        | Ok(mnemosyne_core::diff::DiffResult::Object(diff)) => diff,
        Err(err) => exit_diff_with_error(err),
    };

    let rendered = render_diff_report(&diff, args.format.into())?;
    println!("{rendered}");

    Ok(())
}

async fn handle_map(args: MapArgs) -> Result<()> {
    let subject = args.class.clone().unwrap_or_else(|| args.leak_id.clone());
    let root = args.project_root.display().to_string();
    let response = map_to_code(&MapToCodeRequest {
        leak_id: args.leak_id,
        class_name: args.class,
        project_root: args.project_root,
        include_git_info: !args.disable_git,
    })?;

    if response.locations.is_empty() {
        println!("not available: no source file for {subject} under {root}");
        return Ok(());
    }

    println!("Source candidates for `{}`:", response.leak_id);
    for location in response.locations {
        println!(
            "- {}:{} ({})",
            location.file.display(),
            location.line,
            location.symbol
        );
        for line in location.code_snippet.lines() {
            println!("    {}", line.trim_end());
        }
        if let Some(git) = &location.git {
            println!(
                "    Git: {} @ {} ({}) — {}",
                git.author, git.commit, git.date, git.message
            );
        }
    }

    Ok(())
}

async fn handle_gc_path(args: GcPathArgs) -> Result<()> {
    validate_heap_file(&args.heap)?;

    // A kept graph comes from no snapshot, so `--refresh` has nothing to do.
    let flags = &args.snapshot_flags;
    if flags.snapshot.is_some() || (flags.refresh && !flags.keep_unreachable) {
        return handle_gc_path_snapshot(args);
    }

    if args.all_paths || args.by_class.is_some() {
        if args.object_id.is_some() && args.by_class.is_some() {
            anyhow::bail!("--object-id and --by-class are mutually exclusive");
        }
        if args.object_id.is_none() && args.by_class.is_none() {
            anyhow::bail!("--all-paths requires either --object-id or --by-class");
        }

        let pb = start_spinner("Tracing GC paths...");
        let request = AllPathsRequest {
            heap_path: args.heap.to_string_lossy().into(),
            object_id: args.object_id.clone(),
            by_class: args.by_class.clone(),
            max_paths: args.max_paths,
            max_depth: args.max_depth,
            keep_unreachable: args.snapshot_flags.keep_unreachable,
        };

        match find_all_gc_paths(&request) {
            Ok(response) => {
                finish_spinner(&pb, "GC path trace complete.");
                print_all_gc_paths(&response);
            }
            Err(err) => {
                finish_spinner(&pb, "GC path trace failed.");
                exit_gc_path_with_error(err);
            }
        }

        return Ok(());
    }

    let object_id = args
        .object_id
        .clone()
        .ok_or_else(|| anyhow::anyhow!("--object-id is required"))?;

    let pb = start_spinner("Tracing GC path...");
    let response = find_gc_path(&GcPathRequest {
        heap_path: args.heap.to_string_lossy().into(),
        object_id,
        max_depth: args.max_depth,
        keep_unreachable: args.snapshot_flags.keep_unreachable,
    })
    .with_context(|| {
        format!(
            "Failed to trace GC path from heap dump: {}",
            args.heap.display()
        )
    })?;
    finish_spinner(&pb, "GC path trace complete.");

    print_single_gc_path(&response);

    Ok(())
}

/// `gc-path` with `--snapshot <key>` / `--refresh` (M9 Slice 9.C): resolves
/// an `(ObjectGraph, DominatorTree)` pair via [`resolve_object_graph`]
/// instead of delegating to [`find_gc_path`]/[`find_all_gc_paths`] (which
/// always re-parse `heap_path` internally with their own tiered
/// parse/budget/synthetic-fallback strategy -- not applicable once a graph
/// is already loaded). Only
/// ever entered when `--snapshot`/`--refresh` is passed, so it cannot
/// affect the byte-identical no-flags regression path above.
fn handle_gc_path_snapshot(args: GcPathArgs) -> Result<()> {
    if args.object_id.is_some() && args.by_class.is_some() {
        anyhow::bail!("--object-id and --by-class are mutually exclusive");
    }
    if args.all_paths && args.object_id.is_none() && args.by_class.is_none() {
        anyhow::bail!("--all-paths requires either --object-id or --by-class");
    }

    let pb = start_spinner("Tracing GC path...");
    let (graph, _dominator) = match resolve_object_graph(
        &args.heap,
        args.snapshot_flags.snapshot.as_deref(),
        args.snapshot_flags.refresh,
        ParseOptions::default(),
    ) {
        Ok(pair) => pair,
        Err(err) => {
            finish_spinner(&pb, "GC path trace failed.");
            if snapshot_exit_code(&err).is_some() {
                exit_snapshot_with_error(err);
            }
            return Err(err).with_context(|| {
                format!(
                    "Failed to trace GC path from heap dump: {}",
                    args.heap.display()
                )
            });
        }
    };

    let depth_limit = depth_limit(args.max_depth);

    if args.all_paths || args.by_class.is_some() {
        let request = AllPathsRequest {
            heap_path: args.heap.to_string_lossy().into(),
            object_id: args.object_id.clone(),
            by_class: args.by_class.clone(),
            max_paths: args.max_paths,
            max_depth: args.max_depth,
            keep_unreachable: false,
        };
        let result = match find_all_gc_paths_in_graph(&graph, &request) {
            Ok(result) => result,
            Err(err) => {
                finish_spinner(&pb, "GC path trace failed.");
                exit_gc_path_with_error(err);
            }
        };

        finish_spinner(&pb, "GC path trace complete.");
        print_all_gc_paths(&result);
        return Ok(());
    }

    let object_id = args
        .object_id
        .clone()
        .ok_or_else(|| anyhow::anyhow!("--object-id is required"))?;
    let target_id = parse_inspect_object_id(&object_id).filter(|id| graph.object(*id).is_some());
    let Some(target_id) = target_id else {
        finish_spinner(&pb, "GC path trace failed.");
        exit_gc_path_with_error(CoreError::Unsupported(format!(
            "gc_path_object_id_not_found: object id '{object_id}' was not found in heap dump '{}'",
            args.heap.display()
        )));
    };

    let (paths, _truncated) = enumerate_gc_paths(&graph, target_id, depth_limit, 1);
    let Some(path) = paths.into_iter().next() else {
        finish_spinner(&pb, "GC path trace failed.");
        exit_gc_path_with_error(CoreError::Unsupported(format!(
            "gc_path_object_id_not_found: object id '{object_id}' has no path to a GC root in heap dump '{}'",
            args.heap.display()
        )));
    };
    finish_spinner(&pb, "GC path trace complete.");

    let response = GcPathResult {
        object_id: path
            .last()
            .map(|node| node.object_id.clone())
            .unwrap_or(object_id),
        path_length: path.len(),
        path,
        provenance: Vec::new(),
        all_paths: None,
        truncated: false,
    };
    print_single_gc_path(&response);

    Ok(())
}

fn print_single_gc_path(response: &GcPathResult) {
    println!("{} {}:", section_label("GC path for"), response.object_id);
    for (idx, node) in response.path.iter().enumerate() {
        let marker = if node.is_root {
            style("ROOT").bold().to_string()
        } else {
            format!("#{idx}")
        };
        println!(
            "{} -> {} [{}] via {}",
            marker,
            style(node.class_name.as_str()).cyan(),
            node.object_id,
            node.field
                .as_deref()
                .unwrap_or("(field name not available)")
        );
    }

    if !response.provenance.is_empty() {
        println!();
        for marker in &response.provenance {
            let detail = marker.detail.as_deref().unwrap_or("");
            println!("  [{}] {}", styled_provenance(marker.kind), detail);
        }
    }
}

fn print_all_gc_paths(response: &GcPathResult) {
    let paths = response.all_paths.as_deref().unwrap_or_default();
    let truncated_note = if response.truncated {
        ", truncated"
    } else {
        ""
    };
    println!(
        "{} {} ({} found{truncated_note}):",
        section_label("GC root paths for"),
        response.object_id,
        paths.len()
    );

    if paths.is_empty() {
        println!("  (no paths found)");
        return;
    }

    for (path_idx, path) in paths.iter().enumerate() {
        println!("  Path {} (depth {}):", path_idx + 1, path.len());
        for (idx, node) in path.iter().enumerate() {
            let marker = if node.is_root {
                style("ROOT").bold().to_string()
            } else {
                format!("#{idx}")
            };
            println!(
                "    {} -> {} [{}] via {}",
                marker,
                style(node.class_name.as_str()).cyan(),
                node.object_id,
                node.field.clone().unwrap_or_else(|| "<direct>".into())
            );
        }
    }
}

async fn handle_inspect(args: InspectArgs) -> Result<()> {
    validate_heap_file(&args.heap)?;

    let pb = start_spinner("Inspecting object...");
    let (graph, dominator) = match resolve_object_graph(
        &args.heap,
        args.snapshot_flags.snapshot.as_deref(),
        args.snapshot_flags.refresh,
        ParseOptions {
            keep_unreachable: args.snapshot_flags.keep_unreachable,
            ..Default::default()
        },
    ) {
        Ok(pair) => pair,
        Err(err) => {
            finish_spinner(&pb, "Object inspection failed.");
            if snapshot_exit_code(&err).is_some() {
                exit_snapshot_with_error(err);
            }
            return Err(err)
                .with_context(|| format!("Failed to parse heap dump: {}", args.heap.display()));
        }
    };

    let target_id =
        parse_inspect_object_id(&args.object_id).filter(|id| graph.object(*id).is_some());

    let limit = if args.all_references {
        usize::MAX
    } else {
        REFERENCE_LIMIT
    };
    let inspection =
        target_id.and_then(|id| inspect_object_with_limit(&graph, Some(&dominator), id, limit));

    let Some(inspection) = inspection else {
        finish_spinner(&pb, "Object inspection failed.");
        exit_inspect_with_error(inspect_object_id_not_found(&args.object_id, &args.heap));
    };
    finish_spinner(&pb, "Object inspection complete.");

    let rendered = render_inspect_report(&inspection, args.format.into())?;
    println!("{rendered}");

    Ok(())
}

fn inspect_object_id_not_found(object_id: &str, heap: &Path) -> CoreError {
    CoreError::Unsupported(format!(
        "inspect_object_id_not_found: object id '{object_id}' was not found in heap dump '{}'",
        heap.display()
    ))
}

/// Parse a CLI-supplied object id (`0x...` hex or bare decimal), mirroring
/// the parsing convention `core::graph::gc_path` uses internally.
fn parse_inspect_object_id(input: &str) -> Option<u64> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        return u64::from_str_radix(hex, 16).ok();
    }
    if trimmed.chars().any(|c| matches!(c, 'A'..='F' | 'a'..='f')) {
        return u64::from_str_radix(trimmed, 16).ok();
    }
    trimmed.parse::<u64>().ok()
}

fn exit_inspect_with_error(err: CoreError) -> ! {
    let code = inspect_exit_code(&err);
    print_cli_error(&anyhow::Error::new(err));
    process::exit(code);
}

fn inspect_exit_code(err: &CoreError) -> i32 {
    match err {
        CoreError::Unsupported(detail) if detail.starts_with("inspect_object_id_not_found:") => 8,
        _ => 1,
    }
}

fn exit_gc_path_with_error(err: CoreError) -> ! {
    let code = gc_path_exit_code(&err);
    print_cli_error(&anyhow::Error::new(err));
    process::exit(code);
}

fn gc_path_exit_code(err: &CoreError) -> i32 {
    match err {
        CoreError::Unsupported(detail) if detail.starts_with("gc_path_object_id_not_found:") => 8,
        CoreError::Unsupported(detail)
            if detail.starts_with("gc_path_class_has_no_live_instances:") =>
        {
            9
        }
        _ => 1,
    }
}

async fn handle_query(args: QueryArgs) -> Result<()> {
    validate_heap_file(&args.heap)?;

    let pb = start_spinner("Executing query...");
    let (graph, dominator) = match resolve_object_graph(
        &args.heap,
        args.snapshot_flags.snapshot.as_deref(),
        args.snapshot_flags.refresh,
        ParseOptions {
            keep_unreachable: args.snapshot_flags.keep_unreachable,
            ..Default::default()
        },
    ) {
        Ok(pair) => pair,
        Err(err) => {
            if snapshot_exit_code(&err).is_some() {
                exit_snapshot_with_error(err);
            }
            return Err(err)
                .with_context(|| format!("Failed to parse heap dump: {}", args.heap.display()));
        }
    };
    let query = parse_query(&args.query).map_err(|err| anyhow::anyhow!(err.to_string()))?;
    let answer = match answer_query(&query, &graph, Some(&dominator), args.full_paths) {
        Ok(answer) => answer,
        Err(err) => exit_query_with_error(err),
    };
    finish_spinner(&pb, "Query complete.");

    let (columns, matched) = match &answer {
        Answer::Rows(rows) => (&rows.columns, rows.count()),
        Answer::Whole(result) => (&result.columns, result.total_matched),
    };
    println!("{} {}", bold_label("Columns:"), columns.join(", "));
    println!("{} {matched}", bold_label("Matched:"));
    let (note, truncated) = match &answer {
        Answer::Rows(rows) => {
            let mut out = std::io::stdout().lock();
            // Writing to a vector cannot fail.
            rows.write(&mut out, |row, line| {
                let _ = write_query_row(line, row);
            })?;
            out.flush()?;
            (None, rows.truncated)
        }
        Answer::Whole(result) => {
            print_query_rows(&result.rows)?;
            (result.cut_note(), result.truncated)
        }
    };
    if let Some(note) = note {
        println!(
            "{} {note} --full-paths writes everything.",
            bold_label("Note:")
        );
    } else if truncated {
        println!("{} result set truncated by LIMIT", bold_label("Note:"));
    }

    Ok(())
}

/// Every query with what it takes, from the registry's own declarations.
fn run_help() -> String {
    let mut help = String::from("Queries:");
    for query in QUERIES {
        let objects = match query.objects {
            Objects::None => "",
            Objects::Optional => " [objects]",
            Objects::Required => " <objects>",
            Objects::One => " <object>",
        };
        help.push_str(&format!(
            "\n  {}{objects}  ({})\n      {}",
            query.name, query.category, query.help
        ));
        for preset in query.presets {
            let arguments: String = preset
                .arguments
                .iter()
                .map(|word| match word.contains(' ') || word.is_empty() {
                    true => format!(" \"{word}\""),
                    false => format!(" {word}"),
                })
                .collect();
            let arguments = match arguments.as_str() {
                "" => " (no arguments)",
                given => given,
            };
            help.push_str(&format!("\n      {}:{arguments}", preset.label));
        }
        for flag in query.flags {
            let value = match flag.value {
                FlagValue::Switch => String::new(),
                FlagValue::Number => "=N".to_string(),
                FlagValue::Pattern => "=TEXT".to_string(),
                FlagValue::Text("") => " <value>".to_string(),
                FlagValue::Text(default) => format!(" <value> (default {default})"),
            };
            help.push_str(&format!("\n      -{}{value}: {}", flag.name, flag.help));
        }
    }
    help
}

/// `-xfile path` of `customized_retained_set` as the `-x` arguments of its
/// lines. Only the command line reads files: a query never does.
fn read_exclusion_files(command: &[String]) -> Result<Vec<String>> {
    let mut words = command.iter();
    let Some(query) = words.next() else {
        return Ok(Vec::new());
    };
    let mut read = vec![query.clone()];
    while let Some(word) = words.next() {
        if query != "customized_retained_set" || word != "-xfile" {
            read.push(word.clone());
            continue;
        }
        let path = words.next().context("-xfile needs a path")?;
        let lines =
            std::fs::read_to_string(path).with_context(|| format!("-xfile: cannot read {path}"))?;
        for line in lines.lines().map(str::trim).filter(|line| !line.is_empty()) {
            read.extend(["-x".to_string(), line.to_string()]);
        }
    }
    Ok(read)
}

fn handle_run(args: RunArgs) -> Result<()> {
    validate_heap_file(&args.heap)?;
    let command = read_exclusion_files(&args.command)?;

    let pb = start_spinner("Running query...");
    let (graph, dominator) = match resolve_object_graph(
        &args.heap,
        args.snapshot_flags.snapshot.as_deref(),
        args.snapshot_flags.refresh,
        ParseOptions {
            keep_unreachable: args.snapshot_flags.keep_unreachable,
            ..Default::default()
        },
    ) {
        Ok(pair) => pair,
        Err(err) => {
            if snapshot_exit_code(&err).is_some() {
                exit_snapshot_with_error(err);
            }
            return Err(err)
                .with_context(|| format!("Failed to parse heap dump: {}", args.heap.display()));
        }
    };
    let mut table = run_query(&command, &graph, &dominator).map_err(|err| anyhow::anyhow!(err))?;
    let arrange = Arrange {
        sort: args.sort,
        filters: args.filter,
    };
    table
        .arrange(&arrange, &graph, &dominator)
        .map_err(|err| anyhow::anyhow!(err))?;
    table = expand(table, &args.expand, &arrange, &graph, &dominator)
        .map_err(|err| anyhow::anyhow!(err))?;
    let mut selection = None;
    if let Some(number) = args.row {
        selection = Some(
            table
                .selection(&graph, &dominator, number, args.dominated)
                .map_err(|err| anyhow::anyhow!(err))?,
        );
        table = open_row(&table, number, args.dominated, &graph, &dominator)
            .map_err(|err| anyhow::anyhow!(err))?;
    }
    finish_spinner(&pb, "Query complete.");

    if let Some(selection) = selection {
        println!(
            "{} {} objects, {} (row {} of {})",
            bold_label("Selection:"),
            selection.objects,
            escape_controls(&selection.description),
            selection.row,
            selection.query
        );
        println!(
            "{} {}",
            bold_label("OQL:"),
            escape_controls(selection.oql.as_deref().unwrap_or("not available"))
        );
    }
    if let Some(note) = &table.note {
        println!("{} {}", bold_label("Note:"), escape_controls(note));
    }
    let mut names: Vec<_> = table.columns.iter().map(|column| column.name).collect();
    if let Some(found) = table.paths {
        println!("{} {}", bold_label("Paths:"), found.note());
    }
    if table.names_links() {
        names.extend(["field", "gc_roots"]);
    }
    if table.names_objects() {
        names.push("object_name");
    }
    println!("{} {}", bold_label("Columns:"), names.join(", "));
    println!("{} {}", bold_label("Matched:"), table.len());
    let limit = args.limit.unwrap_or(usize::MAX);
    let page = table.page(args.offset, limit, &graph, &dominator);
    let shown: Vec<_> = table.rows(page.rows, &graph, &dominator).collect();
    // A row of a path also says how it is linked and whether it is a root.
    let mut about = table.names_links().then(|| {
        let rows: Vec<_> = shown.iter().map(|row| row.as_ref()).collect();
        table.about(&rows, &graph, &dominator).into_iter()
    });
    for row in &shown {
        let mut line = format_query_row(&row.cells);
        if let Some(about) = about.as_mut().and_then(Iterator::next) {
            let field = about.field.unwrap_or_default();
            line = format!(
                "{line} | {} | {}",
                escape_controls(&field),
                about.roots.join(", ")
            );
        }
        if table.names_objects() {
            let name = table.object_name(row, &graph).unwrap_or_default();
            line = format!("{line} | {}", escape_controls(&name));
        }
        println!("{line}");
    }
    if page.more > 0 {
        let totals: String = page
            .more_totals
            .iter()
            .map(|(name, sum)| format!(", {name} {sum}"))
            .collect();
        println!(
            "{} {} more rows{totals}",
            bold_label("Not shown:"),
            page.more
        );
    }
    let totals: String = table
        .totals(&graph, &dominator)
        .iter()
        .map(|(name, sum)| format!(", {name} {sum}"))
        .collect();
    println!("{} {} rows{totals}", bold_label("Total:"), table.len());
    Ok(())
}

fn handle_html_report(args: HtmlReportArgs) -> Result<()> {
    validate_heap_file(&args.heap)?;
    let kind: ReportKind = args
        .report
        .parse()
        .map_err(|err: String| anyhow::anyhow!(err))?;
    // Writing the report must never destroy the dump it is about.
    if args.output.canonicalize().ok() == args.heap.canonicalize().ok() {
        anyhow::bail!("the output file is the heap dump itself");
    }

    let pb = start_spinner("Making the report...");
    let (graph, dominator) = match resolve_object_graph(
        &args.heap,
        args.snapshot_flags.snapshot.as_deref(),
        args.snapshot_flags.refresh,
        ParseOptions {
            keep_unreachable: args.snapshot_flags.keep_unreachable,
            ..Default::default()
        },
    ) {
        Ok(pair) => pair,
        Err(err) => {
            if snapshot_exit_code(&err).is_some() {
                exit_snapshot_with_error(err);
            }
            return Err(err)
                .with_context(|| format!("Failed to parse heap dump: {}", args.heap.display()));
        }
    };
    let name = args
        .heap
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let report = html_report(kind, &name, &graph, &dominator);
    let written = if args.json {
        serde_json::to_string(&report)?
    } else {
        report.to_html()
    };
    fs::write(&args.output, written)
        .with_context(|| format!("Failed to write {}", args.output.display()))?;
    finish_spinner(&pb, "Report complete.");
    println!("{} {}", bold_label("Written:"), args.output.display());
    Ok(())
}

async fn handle_explain(args: ExplainArgs, base_config: &AppConfig) -> Result<()> {
    validate_heap_file(&args.heap)?;

    let mut config = base_config.clone();
    config.ai.enabled = true;
    if !args.packages.is_empty() {
        config.analysis.packages = args.packages.clone();
    }
    if !args.leak_kind.is_empty() {
        config.analysis.leak_types = args.leak_kind.iter().copied().map(LeakKind::from).collect();
    }
    let mut leak_options = LeakDetectionOptions::from(&config.analysis);
    if let Some(sev) = args.min_severity {
        leak_options.min_severity = sev.into();
    }

    let pb = start_spinner("Generating explanations...");
    let response = analyze_heap(AnalyzeRequest {
        heap_path: args.heap.to_string_lossy().into(),
        config: config.clone(),
        leak_options,
        enable_ai: true,
        histogram_group_by: HistogramGroupBy::Class,
        ..AnalyzeRequest::default()
    })
    .await
    .with_context(|| {
        format!(
            "Failed to generate explanation from heap dump: {}",
            args.heap.display()
        )
    })?;
    response.require_leak_suspects()?;

    if let Some(ref target) = args.leak_id {
        validate_leak_id(&response.leaks, target)?;
    }

    let targeted = focus_leaks(&response.leaks, args.leak_id.as_deref());
    let ai = generate_ai_insights_async(&response.summary, &targeted, &config.ai).await?;
    finish_spinner(&pb, "Explanation complete.");

    println!("{} {}", bold_label("Source:"), ai.source_label());
    println!("{}", ai.summary);
    if !ai.recommendations.is_empty() {
        println!("{}", bold_label("Recommendations:"));
        for rec in ai.recommendations {
            println!("- {rec}");
        }
    }

    Ok(())
}

#[derive(Debug, Clone)]
struct ChatSession {
    summary: HeapSummary,
    leaks: Vec<mnemosyne_core::analysis::LeakInsight>,
    focus_leak_id: Option<String>,
    history: Vec<mnemosyne_core::analysis::AiChatTurn>,
}

fn print_chat_help() {
    println!("Type a question about the current leak context.");
    println!("Commands: /focus <leak-id>, /list, /help, /exit");
}

fn print_chat_shortlist(leaks: &[mnemosyne_core::analysis::LeakInsight]) {
    let shortlist: Vec<_> = leaks.iter().take(3).cloned().collect();
    println!("{}", bold_label("Top leak candidates:"));
    if shortlist.is_empty() {
        println!(
            "No leak suspects detected. Ask questions about the healthy-heap summary or type /exit."
        );
        return;
    }

    let (table, truncated_ids, truncated_classes) = build_leaks_table(&shortlist);
    println!("{table}");
    print_leak_cut(&shortlist);
    print_full_value_section("Full leak IDs for truncated rows:", &truncated_ids);
    print_full_value_section(
        "Full class names for truncated leak rows:",
        &truncated_classes,
    );
}

fn chat_shortlist(
    leaks: &[mnemosyne_core::analysis::LeakInsight],
) -> Vec<mnemosyne_core::analysis::LeakInsight> {
    leaks.iter().take(3).cloned().collect()
}

async fn handle_chat(args: ChatArgs, base_config: &AppConfig) -> Result<()> {
    use std::io::{self, Write};

    validate_heap_file(&args.heap)?;

    let mut config = base_config.clone();
    let mut startup_config = config.clone();
    startup_config.ai.enabled = false;

    let pb = start_spinner("Analyzing heap for chat...");
    let response = analyze_heap(AnalyzeRequest {
        heap_path: args.heap.to_string_lossy().into(),
        config: startup_config,
        leak_options: LeakDetectionOptions::from(&config.analysis),
        enable_ai: false,
        histogram_group_by: HistogramGroupBy::Class,
        ..AnalyzeRequest::default()
    })
    .await
    .with_context(|| {
        format!(
            "Failed to start chat from heap dump: {}",
            args.heap.display()
        )
    })?;
    finish_spinner(&pb, "Chat context ready.");
    response.require_leak_suspects()?;

    config.ai.enabled = true;

    let mut session = ChatSession {
        summary: response.summary,
        leaks: response.leaks,
        focus_leak_id: None,
        history: Vec::new(),
    };

    println!("{} {}", bold_label("Analyzed heap:"), args.heap.display());
    print_chat_shortlist(&session.leaks);
    print_chat_help();

    let stdin = io::stdin();
    let mut stdout = io::stdout();

    loop {
        write!(stdout, "chat> ")?;
        stdout.flush()?;

        let mut line = String::new();
        if stdin.read_line(&mut line)? == 0 {
            break;
        }

        let input = line.trim();
        if input.is_empty() {
            continue;
        }
        if input == "/exit" {
            break;
        }
        if input == "/help" {
            print_chat_help();
            continue;
        }
        if input == "/list" {
            print_chat_shortlist(&session.leaks);
            continue;
        }
        if input == "/focus" {
            println!("{} /focus <leak-id>", bold_label("Usage:"));
            continue;
        }
        if let Some(target) = input.strip_prefix("/focus ") {
            let target = target.trim();
            match validate_leak_id(&session.leaks, target) {
                Ok(()) => {
                    session.focus_leak_id = Some(target.to_string());
                    println!("{} {}", bold_label("Focused leak:"), target);
                }
                Err(err) => {
                    let detail = match &err {
                        CoreError::InvalidInput(detail) => detail.clone(),
                        _ => err.to_string(),
                    };
                    println!("{} {detail}", bold_label("Focus error:"));
                }
            }
            continue;
        }

        let targeted = match session.focus_leak_id.as_deref() {
            Some(leak_id) => focus_leaks(&session.leaks, Some(leak_id)),
            None => chat_shortlist(&session.leaks),
        };
        println!("{} {}", bold_label("Question:"), input);
        let ai = generate_ai_chat_turn_async(
            &session.summary,
            &targeted,
            input,
            &session.history,
            session.focus_leak_id.as_deref(),
            &config.ai,
        )
        .await?;
        println!("{}", bold_label("Answer:"));
        println!("{}", ai.summary);
        if !ai.recommendations.is_empty() {
            println!("{}", bold_label("Recommendations:"));
            for rec in &ai.recommendations {
                println!("- {rec}");
            }
        }

        session.history.push(mnemosyne_core::analysis::AiChatTurn {
            question: input.to_string(),
            answer_summary: ai.summary.clone(),
        });
        let history_limit = mnemosyne_core::mcp::session::effective_history_limit(
            config.ai.sessions.history_max_turns,
        );
        if session.history.len() > history_limit {
            let excess = session.history.len() - history_limit;
            session.history.drain(0..excess);
        }
    }

    Ok(())
}

async fn handle_fix(args: FixArgs, cfg: &AppConfig) -> Result<()> {
    validate_heap_file(&args.heap)?;

    let pb = start_spinner("Generating fixes...");
    let response = propose_fix_with_config(
        FixRequest {
            heap_path: args.heap.to_string_lossy().into_owned(),
            leak_id: args.leak_id,
            style: args.style.into(),
            project_root: args.project_root,
        },
        cfg,
    )
    .await
    .with_context(|| {
        format!(
            "Failed to generate fixes from heap dump: {}",
            args.heap.display()
        )
    })?;
    finish_spinner(&pb, "Fix generation complete.");

    if response.suggestions.is_empty() {
        let reason = response.not_available.as_deref();
        println!("not available: {}", reason.unwrap_or("no fix suggestion"));
        return Ok(());
    }

    for suggestion in response.suggestions {
        let source = suggestion.confidence.map_or_else(
            || "template, no model".to_string(),
            |confidence| format!("confidence {:.0}%", confidence * 100.0),
        );
        println!(
            "Fix for {} [{}] ({:?}, {source}):",
            suggestion.class_name, suggestion.leak_id, suggestion.style,
        );
        println!("{} {}", bold_label("File:"), suggestion.target_file);
        println!("{}", suggestion.description);
        println!("{}\n{}", bold_label("Patch:"), suggestion.diff);
    }

    if !response.provenance.is_empty() {
        println!();
        for marker in &response.provenance {
            let detail = marker.detail.as_deref().unwrap_or("");
            println!("  [{}] {}", styled_provenance(marker.kind), detail);
        }
    }

    Ok(())
}

async fn handle_serve(args: ServeArgs, cfg: &AppConfig) -> Result<()> {
    warn!("Starting MCP server; press Ctrl+C to stop");
    let options = McpServerOptions {
        host: args.host,
        port: args.port,
    };

    tokio::select! {
        res = serve(options, cfg.clone()) => {
            res?;
            Ok(())
        }
        _ = signal::ctrl_c() => {
            warn!("Received interrupt signal; shutting down MCP server");
            Ok(())
        }
    }
}

// --- M9 Slice 9.C: snapshot cache -----------------------------------------

/// `MNEMOSYNE_SNAPSHOT_DIR` overrides the default snapshot cache root,
/// mirroring the `MNEMOSYNE_OVERVIEW_AUTO_THRESHOLD` env-override
/// convention (`core::analysis::mode`).
const SNAPSHOT_DIR_ENV: &str = "MNEMOSYNE_SNAPSHOT_DIR";

/// Default snapshot cache root: `dirs::cache_dir()/mnemosyne`, overridable
/// via `MNEMOSYNE_SNAPSHOT_DIR`. Falls back to a temp-dir-based path on
/// platforms where `dirs::cache_dir()` returns `None`, mirroring
/// `config_loader`'s/`core::mcp::session`'s existing `dirs::*_dir()`
/// fallback shape.
fn default_snapshot_dir() -> PathBuf {
    if let Ok(dir) = std::env::var(SNAPSHOT_DIR_ENV) {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }

    if let Some(mut dir) = dirs::cache_dir() {
        dir.push("mnemosyne");
        return dir;
    }

    let mut fallback = std::env::temp_dir();
    fallback.push("mnemosyne");
    fallback.push("snapshots");
    fallback
}

fn snapshot_store() -> SnapshotStore {
    SnapshotStore::new(default_snapshot_dir())
}

/// Maps a snapshot-specific structured [`CoreError`] (built by
/// `core::snapshot`'s `snapshot_not_found`/`snapshot_schema_mismatch`/
/// `snapshot_stale_source`/`snapshot_corrupt` error codes) to its exit code
/// per the design doc's §7 table. Returns `None` for any other error (e.g.
/// an ordinary HPROF parse failure), so callers can fall through to their
/// existing generic error handling for the byte-identical no-flags path.
fn snapshot_exit_code(err: &CoreError) -> Option<i32> {
    match err {
        CoreError::Unsupported(detail) if detail.starts_with("snapshot_not_found:") => Some(10),
        CoreError::Unsupported(detail) if detail.starts_with("snapshot_schema_mismatch:") => {
            Some(11)
        }
        CoreError::Unsupported(detail) if detail.starts_with("snapshot_stale_source:") => Some(12),
        CoreError::Unsupported(detail) if detail.starts_with("snapshot_corrupt:") => Some(13),
        _ => None,
    }
}

fn exit_snapshot_with_error(err: CoreError) -> ! {
    let code = snapshot_exit_code(&err).unwrap_or(1);
    print_cli_error(&anyhow::Error::new(err));
    process::exit(code);
}

/// Resolve `--snapshot`/`--refresh` (or silent auto-discovery when neither
/// is passed) into an `(ObjectGraph, DominatorTree)` pair, parsing the heap
/// dump only when no usable cache entry is found (M9 Slice 9.C). On a
/// fresh parse (no `--snapshot`, cache miss, or `--refresh`), best-effort
/// writes the result back to the snapshot cache -- a cache-write failure is
/// logged (`tracing::warn`) and never fails the caller's command (design
/// doc R1).
///
/// Behavior per §7 of the design doc:
/// - `--snapshot <key>`: load exactly that entry via
///   [`SnapshotStore::load_checked`], which errors loudly
///   (`snapshot_not_found`/`snapshot_schema_mismatch`/
///   `snapshot_stale_source`/`snapshot_corrupt`) instead of silently
///   falling back to a parse.
/// - no flags: silent auto-discovery via
///   [`SnapshotStore::find_fresh_for_heap`] -- any kind of miss falls
///   through to a normal parse.
/// - `--refresh`: always re-parses and overwrites the cache entry,
///   regardless of whether `--snapshot` was also passed.
fn resolve_object_graph(
    heap: &Path,
    snapshot: Option<&str>,
    refresh: bool,
    parse_options: ParseOptions,
) -> CoreResult<(ObjectGraph, DominatorTree)> {
    let store = snapshot_store();
    let heap_path_str = heap.to_string_lossy().into_owned();
    // A cached graph has the unreachable objects already removed.
    let keep = parse_options.keep_unreachable;

    if !refresh && !keep {
        if let Some(key) = snapshot {
            let payload: SnapshotPayload = store.load_checked(key, &heap_path_str)?;
            return Ok((payload.object_graph, payload.dominator_tree));
        }

        if let Ok(Some(payload)) = store.find_fresh_for_heap(&heap_path_str) {
            return Ok((payload.object_graph, payload.dominator_tree));
        }
    }

    let graph = parse_hprof_file_with_options(&heap_path_str, parse_options)?;
    let dominator = mnemosyne_core::build_dominator_tree(&graph);

    if !keep {
        if let Err(err) = store.save(&heap_path_str, &graph, &dominator) {
            tracing::warn!(heap_path = %heap_path_str, error = %err, "failed to write snapshot cache entry");
        }
    }

    Ok((graph, dominator))
}

/// `analyze`'s snapshot resolution (M9 Slice 9.C): mirrors
/// [`resolve_object_graph`]'s flag semantics, but produces a full
/// `AnalyzeResponse` instead of a bare graph, via
/// [`analyze_heap_from_graph`] (cache hit) or
/// [`analyze_heap_capturing_graph`] (fresh parse, which also captures the
/// graph for write-through caching without a second parse pass).
async fn resolve_analyze_response(
    heap_path_str: &str,
    snapshot: Option<&str>,
    refresh: bool,
    request: AnalyzeRequest,
) -> CoreResult<AnalyzeResponse> {
    // A cached graph has the unreachable objects already removed.
    if request.keep_unreachable {
        return analyze_heap(request).await;
    }

    let store = snapshot_store();

    if !refresh {
        if let Some(key) = snapshot {
            let payload: SnapshotPayload = store.load_checked(key, heap_path_str)?;
            return analyze_heap_from_graph(
                request,
                &payload.object_graph,
                &payload.dominator_tree,
            )
            .await;
        }

        if let Ok(Some(payload)) = store.find_fresh_for_heap(heap_path_str) {
            return analyze_heap_from_graph(
                request,
                &payload.object_graph,
                &payload.dominator_tree,
            )
            .await;
        }
    }

    let (response, object_graph, dominator_tree) = analyze_heap_capturing_graph(request).await?;
    if let (Some(graph), Some(dom)) = (&object_graph, &dominator_tree) {
        if let Err(err) = store.save(heap_path_str, graph, dom) {
            tracing::warn!(heap_path = %heap_path_str, error = %err, "failed to write snapshot cache entry");
        }
    }
    Ok(response)
}

/// `leaks`'s snapshot resolution (M9 Slice 9.C): mirrors
/// [`resolve_object_graph`]'s flag semantics via
/// [`detect_leaks_from_graph`] (cache hit) or [`detect_leaks_with_graph`]
/// (fresh parse, which also captures the graph for write-through caching).
async fn resolve_leaks(
    heap_path_str: &str,
    snapshot: Option<&str>,
    refresh: bool,
    keep_unreachable: bool,
    options: LeakDetectionOptions,
) -> CoreResult<Vec<LeakInsight>> {
    if keep_unreachable {
        let (leaks, _) = detect_leaks_with_graph(heap_path_str, options, true).await?;
        return Ok(leaks);
    }

    let store = snapshot_store();

    if !refresh {
        if let Some(key) = snapshot {
            let payload: SnapshotPayload = store.load_checked(key, heap_path_str)?;
            return Ok(detect_leaks_from_graph(
                &payload.object_graph,
                &payload.dominator_tree,
                &options,
            ));
        }

        if let Ok(Some(payload)) = store.find_fresh_for_heap(heap_path_str) {
            return Ok(detect_leaks_from_graph(
                &payload.object_graph,
                &payload.dominator_tree,
                &options,
            ));
        }
    }

    let (leaks, (graph, dom)) = detect_leaks_with_graph(heap_path_str, options, false).await?;
    if let Err(err) = store.save(heap_path_str, &graph, &dom) {
        tracing::warn!(heap_path = %heap_path_str, error = %err, "failed to write snapshot cache entry");
    }
    Ok(leaks)
}

async fn handle_snapshot(cmd: SnapshotCommand) -> Result<()> {
    match cmd {
        SnapshotCommand::Save(args) => handle_snapshot_save(args).await,
        SnapshotCommand::Load(args) => handle_snapshot_load(args),
        SnapshotCommand::List => handle_snapshot_list(),
        SnapshotCommand::Rm(args) => handle_snapshot_rm(args),
    }
}

async fn handle_snapshot_save(args: SnapshotSaveArgs) -> Result<()> {
    validate_heap_file(&args.heap)?;

    let pb = start_spinner("Parsing heap dump for snapshot...");
    let graph = parse_hprof_file_with_options(
        args.heap.to_string_lossy().as_ref(),
        ParseOptions::default(),
    )
    .with_context(|| format!("Failed to parse heap dump: {}", args.heap.display()))?;
    let dominator = mnemosyne_core::build_dominator_tree(&graph);
    finish_spinner(&pb, "Parsed heap dump.");

    let store = match &args.output {
        Some(dir) => SnapshotStore::new(dir.clone()),
        None => snapshot_store(),
    };
    let manifest = store
        .save(&args.heap.to_string_lossy(), &graph, &dominator)
        .with_context(|| {
            format!(
                "Failed to save snapshot for heap dump: {}",
                args.heap.display()
            )
        })?;

    println!("{} {}", bold_label("Snapshot saved:"), manifest.heap_sha256);
    print_snapshot_manifest(&manifest);

    Ok(())
}

fn handle_snapshot_load(args: SnapshotLoadArgs) -> Result<()> {
    let store = snapshot_store();
    let payload = match store.load(&args.key) {
        Ok(payload) => payload,
        Err(err) => exit_snapshot_with_error(err),
    };

    println!("{}", bold_label("Snapshot loaded:"));
    print_snapshot_manifest(&payload.manifest);

    Ok(())
}

fn handle_snapshot_list() -> Result<()> {
    let store = snapshot_store();
    let manifests = store.list().context("Failed to list snapshots")?;

    if manifests.is_empty() {
        println!("{}", bold_label("No snapshots cached."));
        return Ok(());
    }

    println!("{}", bold_label("Cached snapshots:"));
    println!("{}", build_snapshot_table(&manifests));

    Ok(())
}

fn handle_snapshot_rm(args: SnapshotRmArgs) -> Result<()> {
    let store = snapshot_store();
    match store.remove(&args.key) {
        Ok(()) => {
            println!("{} {}", bold_label("Snapshot removed:"), args.key);
            Ok(())
        }
        Err(err) => exit_snapshot_with_error(err),
    }
}

fn print_snapshot_manifest(manifest: &SnapshotManifest) {
    println!("  {} {}", bold_label("Heap path:"), manifest.heap_path);
    println!("  {} {}", bold_label("SHA-256:"), manifest.heap_sha256);
    println!("  {} {}", bold_label("Created at:"), manifest.created_at);
    println!(
        "  {} {} (running binary expects {})",
        bold_label("Schema version:"),
        manifest.schema_version,
        SNAPSHOT_SCHEMA_VERSION
    );
    println!(
        "  {} {}",
        bold_label("Mnemosyne version:"),
        manifest.mnemosyne_version
    );
    println!(
        "  {} {}",
        bold_label("Object count:"),
        manifest.object_count
    );
}

fn handle_config(loaded: &LoadedConfig) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(&loaded.data)?);
    match (&loaded.origin, &loaded.path) {
        (ConfigOrigin::Default, _) => println!("Using built-in defaults (no config file found)."),
        (_, Some(path)) => println!(
            "Loaded configuration from {} ({}).",
            path.display(),
            loaded.origin.label()
        ),
        _ => {}
    }
    Ok(())
}

fn install_tracing() {
    let _ = tracing_subscriber::FmtSubscriber::builder()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .finish()
        .try_init();
    info!("Tracing initialized");
}

fn print_cli_error(err: &anyhow::Error) {
    eprintln!("{} {err:#}", style("Error:").red().bold());

    if let Some(core_err) = err.downcast_ref::<CoreError>() {
        match core_err {
            CoreError::NotAnHprof { detail, .. } => {
                eprintln!("  {} {detail}", style("hint:").yellow().bold());
            }
            _ => {
                if let Some(hint) = core_err.suggestion() {
                    eprintln!("  {} {hint}", style("hint:").yellow().bold());
                }
            }
        }
    }
}

fn exit_ci_check_with_error(code: i32, err: anyhow::Error) -> ! {
    print_cli_error(&err);
    process::exit(code);
}

fn exit_diff_with_error(err: anyhow::Error) -> ! {
    let code = diff_exit_code(&err);
    print_cli_error(&err);
    process::exit(code);
}

fn exit_flamegraph_with_error(message: &str) -> ! {
    eprintln!("{message}");
    process::exit(5);
}

fn diff_exit_code(err: &anyhow::Error) -> i32 {
    match err.downcast_ref::<CoreError>() {
        Some(CoreError::Io(_)) | Some(CoreError::FileNotFound { .. }) => 2,
        Some(CoreError::NotAnHprof { .. }) | Some(CoreError::HprofParseError { .. }) => 3,
        Some(CoreError::Unsupported(detail))
            if detail.starts_with("feature_unavailable_in_overview_mode:") =>
        {
            5
        }
        Some(CoreError::Unsupported(detail))
            if detail.starts_with("feature_unavailable_object_diff_too_large:") =>
        {
            6
        }
        Some(CoreError::Unsupported(detail))
            if detail.starts_with("feature_unavailable_without_field_data:") =>
        {
            7
        }
        _ => 1,
    }
}

fn exit_query_with_error(err: QueryError) -> ! {
    let code = match err {
        QueryError::FeatureUnavailableInOverviewMode { .. } => 6,
        QueryError::NotImplemented(_) | QueryError::Unsupported(_) => 1,
    };
    let error = anyhow::Error::new(CoreError::from(err));
    print_cli_error(&error);
    process::exit(code);
}

async fn handle_ci_check(args: CiCheckArgs, cfg: &AppConfig) -> Result<()> {
    let requested_mode = AnalysisMode::from(args.mode);
    let fail_on = PolicySeverity::from(args.fail_on);
    let policy = match Policy::from_toml_file(&args.policy) {
        Ok(policy) => policy,
        Err(err) => exit_ci_check_with_error(2, err.into()),
    };

    // M10-B: object_growth_threshold is a genuine two-heap predicate (design
    // doc §2.1) -- it cannot be evaluated without a baseline to diff
    // against. Refuse loudly (same "invalid policy" exit-code family as a
    // malformed TOML file above) rather than silently reaching `evaluate()`
    // with no object diff and having the rule quietly skip.
    let needs_baseline = policy
        .rules
        .iter()
        .any(|rule| matches!(rule.predicate, Predicate::ObjectGrowthThreshold));

    if needs_baseline && args.baseline.is_none() {
        let err = CoreError::ConfigError {
            detail: format!(
                "object_growth_threshold_requires_baseline: policy '{}' contains an \
                 object_growth_threshold rule but --baseline was not supplied",
                args.policy.display()
            ),
            suggestion: Some(
                "Pass --baseline <BEFORE_HEAP> so ci-check can diff it against the heap under test."
                    .into(),
            ),
        };
        exit_ci_check_with_error(2, err.into());
    }

    let object_diff = match args.baseline.as_ref() {
        Some(baseline) => Some(run_ci_check_baseline_diff(baseline, &args.heap).await),
        None => None,
    };

    let resolved_mode = match validate_heap_file(&args.heap)
        .and_then(|_| resolve_cli_mode(&args.heap, args.mode))
    {
        Ok(mode) => mode,
        Err(err) => exit_ci_check_with_error(3, err),
    };

    let pb = start_spinner("Evaluating heap policy...");
    let result = match resolved_mode {
        AnalysisMode::Overview => {
            let summary = match parse_hprof_overview_file(&args.heap, &OverviewOptions::default())
                .with_context(|| format!("Failed to analyze heap dump: {}", args.heap.display()))
            {
                Ok(summary) => summary,
                Err(err) => exit_ci_check_with_error(3, err),
            };
            finish_spinner(&pb, "Heap policy evaluation complete.");
            mnemosyne_core::evaluate(
                &policy,
                &PolicyInput::Overview(&summary),
                requested_mode,
                object_diff.as_ref(),
            )
        }
        AnalysisMode::Deep => {
            let enable_classloaders = policy
                .rules
                .iter()
                .any(|rule| matches!(rule.predicate, Predicate::ClassloaderLeakCount));
            let (response, graph, _) = match analyze_heap_capturing_graph(AnalyzeRequest {
                heap_path: args.heap.to_string_lossy().into(),
                config: cfg.clone(),
                leak_options: LeakDetectionOptions::from(&cfg.analysis),
                enable_ai: false,
                histogram_group_by: HistogramGroupBy::Class,
                enable_classloaders,
                enable_threads: false,
                enable_strings: false,
                enable_collections: false,
                enable_top_instances: false,
                enable_by_referrer: false,
                enable_duplicate_arrays: false,
                keep_unreachable: false,
                top_n: 10,
                min_collection_capacity: 16,
                min_duplicate_count: 2,
            })
            .await
            .with_context(|| format!("Failed to analyze heap dump: {}", args.heap.display()))
            {
                Ok(analysis) => analysis,
                Err(err) => exit_ci_check_with_error(3, err),
            };
            finish_spinner(&pb, "Heap policy evaluation complete.");
            mnemosyne_core::evaluate_with_graph(
                &policy,
                &PolicyInput::Deep(&response),
                requested_mode,
                object_diff.as_ref(),
                graph.as_ref(),
            )
        }
        AnalysisMode::Auto => unreachable!("resolved CLI mode should never remain auto"),
    };

    let render_context = PolicyRenderContext {
        heap_path: &args.heap,
        policy_path: &args.policy,
        policy: &policy,
        result: &result,
        fail_on,
    };

    let rendered = match args.format {
        CiCheckFormat::Text => render_text_report(&render_context),
        CiCheckFormat::Json => render_json_envelope(&result, env!("CARGO_PKG_VERSION"))?,
        CiCheckFormat::Junit => render_junit_report(&render_context),
        CiCheckFormat::GithubActions => render_github_actions_report(&render_context),
    };

    if let Some(output_path) = args.output.as_deref() {
        fs::write(output_path, &rendered)?;
    } else {
        println!("{rendered}");
    }

    let exit_code = ci_check_exit_code(&result, fail_on);
    if exit_code == 0 {
        Ok(())
    } else {
        process::exit(exit_code);
    }
}

/// Runs the `--baseline`-to-`--heap` object diff `ci-check` needs for
/// `object_growth_threshold` rules (M10-B design doc §2.2): "compute once,
/// evaluate all rules against it" up front, same shape `handle_ci_check`'s
/// single `analyze_heap()` call already has. Uses `DiffMode::Object` with
/// the same default `IdentityStrategy`/threshold/top-n constants
/// `handle_diff` falls back to when its own flags are left at default,
/// since `ci-check` does not expose the object-diff tuning flags itself.
async fn run_ci_check_baseline_diff(
    baseline: &Path,
    heap: &Path,
) -> mnemosyne_core::ObjectDiffReport {
    if let Err(err) = validate_heap_file(baseline) {
        exit_ci_check_with_error(3, err);
    }
    if let Err(err) = validate_heap_file(heap) {
        exit_ci_check_with_error(3, err);
    }

    let pb = start_spinner("Diffing baseline against heap...");
    let result = mnemosyne_core::diff::run_diff(DiffRequest {
        before_path: baseline.to_string_lossy().into_owned(),
        after_path: heap.to_string_lossy().into_owned(),
        mode: DiffMode::Object,
        identity_strategy: IdentityStrategy::default(),
        retained_bucket_bits: 10,
        min_retained_bytes:
            mnemosyne_core::diff::object::types::DEFAULT_OBJECT_DIFF_MIN_RETAINED_BYTES,
        retained_change_threshold:
            mnemosyne_core::diff::object::types::DEFAULT_RETAINED_CHANGE_THRESHOLD,
        top_n: mnemosyne_core::diff::object::types::DEFAULT_OBJECT_DIFF_TOP_N,
        cross_reference_leaks: false,
    })
    .await
    .with_context(|| {
        format!(
            "Failed to diff baseline heap dump: {} -> {}",
            baseline.display(),
            heap.display()
        )
    });

    match result {
        Ok(mnemosyne_core::diff::DiffResult::Object(diff)) => {
            finish_spinner(&pb, "Baseline diff complete.");
            diff.object_diff.unwrap_or_else(|| {
                exit_ci_check_with_error(
                    3,
                    anyhow::anyhow!(
                        "object diff mode produced no object_diff section for baseline '{}' -> '{}'",
                        baseline.display(),
                        heap.display()
                    ),
                )
            })
        }
        Ok(mnemosyne_core::diff::DiffResult::Class(_)) => {
            finish_spinner(&pb, "Baseline diff failed.");
            exit_ci_check_with_error(
                3,
                anyhow::anyhow!("expected an object diff for --baseline but got a class diff"),
            )
        }
        Err(err) => {
            finish_spinner(&pb, "Baseline diff failed.");
            exit_ci_check_with_error(3, err)
        }
    }
}

fn ci_check_exit_code(result: &mnemosyne_core::PolicyResult, fail_on: PolicySeverity) -> i32 {
    if result
        .violations
        .iter()
        .any(is_explicit_overview_mode_mismatch)
    {
        4
    } else if result
        .violations
        .iter()
        .any(|violation| violation.severity >= fail_on)
    {
        1
    } else {
        0
    }
}

fn is_explicit_overview_mode_mismatch(violation: &mnemosyne_core::Violation) -> bool {
    violation.severity == PolicySeverity::Critical
        && violation.actual.is_null()
        && violation.expected.is_null()
        && violation
            .message
            .contains("cannot run in explicit overview mode")
}

fn resolve_cli_mode(heap_path: &Path, mode: ModeArg) -> Result<AnalysisMode> {
    let requested_mode = AnalysisMode::from(mode);
    let file_size_bytes = fs::metadata(heap_path)?.len();
    let resolved_mode = requested_mode.resolve(file_size_bytes);

    info!(
        heap_path = %heap_path.display(),
        requested_mode = ?requested_mode,
        resolved_mode = ?resolved_mode,
        file_size_bytes,
        "Resolved CLI mode"
    );

    Ok(resolved_mode)
}

fn flame_root_label(root: FlameRoot) -> &'static str {
    match root {
        FlameRoot::Dominator => "dominator",
        FlameRoot::ClassHierarchy => "class-hierarchy",
        FlameRoot::GcRootPath => "gc-root-path",
    }
}

fn flame_format_label(format: FlameFormat) -> &'static str {
    match format {
        FlameFormat::Svg => "svg",
        FlameFormat::FoldedStack => "folded-stack",
        FlameFormat::Json => "json",
    }
}

fn emit_report(report: &ReportArtifact, output_path: Option<&Path>) -> Result<bool> {
    if let Some(path) = output_path {
        fs::write(path, &report.contents)?;
        println!(
            "{}",
            style(format!(
                "Report ({}) written to {}",
                report.mime_type,
                path.display()
            ))
            .green()
        );
        Ok(false)
    } else {
        Ok(true)
    }
}

fn print_summary(summary: &HeapSummary) {
    println!("{} {}", bold_label("Heap path:"), summary.heap_path);
    if let Some(bytes) = summary.file_size_bytes {
        println!("{} {}", bold_label("File size:"), format_size(bytes));
    }
    if let Some(header) = &summary.header {
        println!(
            "{} {} | Identifier bytes: {} | Timestamp(ms): {}",
            bold_label("Format:"),
            header.format.trim(),
            header.identifier_size,
            header.timestamp_millis
        );
    }
    println!(
        "{} {}",
        bold_label("Objects:"),
        summary.object_count_label()
    );
    println!(
        "{} {}",
        bold_label("Total HPROF records:"),
        summary.total_records
    );

    if !summary.classes.is_empty() {
        println!(
            "{}",
            bold_label("Top heap record categories by aggregate bytes:")
        );
        let (table, truncated_categories) = build_parse_summary_table(summary);
        println!("{table}");
        if let Some(note) = cut_note(
            summary.classes.len().min(SUMMARY_ROWS),
            summary.classes.len() as u64,
            "record categories",
        ) {
            println!("{note}");
        }
        print_full_value_section(
            "Full record category names for truncated rows:",
            &truncated_categories,
        );
    }

    if !summary.record_stats.is_empty() {
        println!("{}", bold_label("Top record tags:"));
        println!("{}", build_record_stats_table(summary));
        if let Some(note) = cut_note(
            summary.record_stats.len().min(SUMMARY_ROWS),
            summary.record_stats.len() as u64,
            "record tags",
        ) {
            println!("{note}");
        }
    }
}

fn validate_heap_file(path: &Path) -> Result<()> {
    if !path.exists() {
        return Err(CoreError::FileNotFound {
            path: path.display().to_string(),
            suggestion: suggest_heap_file(path),
        }
        .into());
    }

    if path.is_dir() {
        anyhow::bail!(
            "Expected an HPROF heap dump file, but '{}' is a directory.\n  {} Specify a heap dump file path instead.",
            path.display(),
            style("hint:").yellow().bold()
        );
    }

    if let Some(ext) = path.extension().and_then(|ext| ext.to_str()) {
        let ext_lower = ext.to_ascii_lowercase();
        match ext_lower.as_str() {
            "hprof" | "bin" => {}
            "jar" | "war" | "ear" | "zip" => {
                return Err(CoreError::NotAnHprof {
                    path: path.display().to_string(),
                    detail: format!(
                        "Expected an HPROF heap dump, but this appears to be a {} archive. Use `jmap` or your JVM's heap dump utility to generate an .hprof file.",
                        ext_lower.to_ascii_uppercase()
                    ),
                }
                .into());
            }
            "class" => {
                return Err(CoreError::NotAnHprof {
                    path: path.display().to_string(),
                    detail: "Expected an HPROF heap dump, but this appears to be a compiled Java class file. Use `jmap -dump:format=b,file=heap.hprof <pid>` to capture a heap dump.".into(),
                }
                .into());
            }
            "log" | "txt" | "csv" => {
                return Err(CoreError::NotAnHprof {
                    path: path.display().to_string(),
                    detail: format!(
                        "Expected an HPROF heap dump, but this file has a .{ext_lower} extension. HPROF heap dumps typically have a .hprof extension."
                    ),
                }
                .into());
            }
            _ => {}
        }
    }

    if let Err(err) = std::fs::metadata(path) {
        anyhow::bail!(
            "Cannot read heap dump '{}': {}\n  {} Check file permissions.",
            path.display(),
            err,
            style("hint:").yellow().bold()
        );
    }

    Ok(())
}

fn suggest_heap_file(path: &Path) -> Option<String> {
    if path.extension().is_none() {
        let with_hprof = path.with_extension("hprof");
        if with_hprof.exists() {
            return Some(format!("Did you mean '{}' ?", with_hprof.display()).replace("' ?", "'?"));
        }
    }

    if let Some(parent) = path.parent() {
        if parent.is_dir() {
            let hprof_files: Vec<_> = std::fs::read_dir(parent)
                .ok()?
                .filter_map(|entry| entry.ok())
                .filter(|entry| {
                    entry
                        .path()
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("hprof"))
                })
                .take(3)
                .collect();

            if hprof_files.len() == 1 {
                return Some(
                    format!("Did you mean '{}' ?", hprof_files[0].path().display())
                        .replace("' ?", "'?"),
                );
            }
            if !hprof_files.is_empty() {
                let names: Vec<_> = hprof_files
                    .iter()
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect();
                return Some(format!(
                    "Found .hprof files in the same directory: {}",
                    names.join(", ")
                ));
            }
        }
    }

    Some("Check the file path and try again.".into())
}

fn map_config_error(err: anyhow::Error) -> anyhow::Error {
    let detail = format!("{err:#}");
    let suggestion = if detail.contains("does not exist") {
        Some("Create the config file, remove the explicit config override, or point --config / MNEMOSYNE_CONFIG at an existing file.".into())
    } else if detail.contains("invalid TOML") {
        Some("Fix the TOML syntax in the config file and try again.".into())
    } else {
        Some("Review the configuration file contents and try again.".into())
    };

    CoreError::ConfigError { detail, suggestion }.into()
}

/// The spinner on screen and what it says, so that progress can be added.
static SPINNER: Mutex<Option<(ProgressBar, String)>> = Mutex::new(None);

/// Set to `json` to get every progress event as a line on stderr.
const PROGRESS_ENV: &str = "MNEMOSYNE_PROGRESS";

/// Shows the progress of this run on stderr. Ctrl-C needs nothing here: it
/// ends the process, and an index is only renamed into place when complete.
struct StderrProgress {
    json: bool,
}

impl OperationObserver for StderrProgress {
    fn progress(&self, event: OperationProgressSnapshot) {
        if self.json {
            if let Ok(line) = serde_json::to_string(&event) {
                eprintln!("{line}");
            }
            return;
        }
        let (Some(done), Some(total)) = (event.completed, event.total) else {
            return;
        };
        let stage = match event.phase {
            OperationPhase::Parsing => "reading",
            OperationPhase::BuildingGraph => "building the object graph",
            OperationPhase::ComputingDominators => "computing dominators",
            OperationPhase::Committing => "writing the index",
            OperationPhase::Analyzing => "analyzing",
            OperationPhase::Rendering => "writing rows",
            _ => return,
        };
        let percent = done.saturating_mul(100).checked_div(total).unwrap_or(100);
        if let Ok(spinner) = SPINNER.lock() {
            if let Some((pb, message)) = spinner.as_ref() {
                pb.set_message(format!("{message} {stage} {percent}%"));
            }
        }
    }

    fn is_cancelled(&self) -> bool {
        false
    }
}

fn start_spinner(message: impl Into<String>) -> ProgressBar {
    let pb = ProgressBar::new_spinner();
    pb.set_style(
        ProgressStyle::default_spinner()
            .template("{spinner:.cyan} {msg}")
            .expect("valid spinner template"),
    );
    pb.enable_steady_tick(Duration::from_millis(80));
    let message = message.into();
    pb.set_message(message.clone());
    if let Ok(mut spinner) = SPINNER.lock() {
        *spinner = Some((pb.clone(), message));
    }
    pb
}

fn finish_spinner(pb: &ProgressBar, message: &str) {
    pb.finish_with_message(format!("✓ {message}"));
}

const TABLE_ROWS: usize = 10;
const SUMMARY_ROWS: usize = 5;
const PARSE_SUMMARY_NAME_WIDTH: usize = 44;
const RECORD_TAG_NAME_WIDTH: usize = 34;
const LEAK_ID_WIDTH: usize = 20;
const LEAK_CLASS_NAME_WIDTH: usize = 34;
const TOP_INSTANCE_CLASS_WIDTH: usize = 40;
const THREAD_NAME_WIDTH: usize = 32;
const STRING_VALUE_WIDTH: usize = 36;
const COLLECTION_TYPE_WIDTH: usize = 38;
const CLASSLOADER_CLASS_WIDTH: usize = 36;
const SNAPSHOT_PATH_WIDTH: usize = 40;
const SNAPSHOT_HASH_SHORT_LEN: usize = 12;

fn build_parse_summary_table(summary: &HeapSummary) -> (Table, Vec<(String, String)>) {
    let mut table = base_table();
    let mut truncated_categories = Vec::new();
    table.set_header(vec![
        header_cell("#", CellAlignment::Right),
        header_cell("Record Category", CellAlignment::Left),
        header_cell("Bytes", CellAlignment::Right),
        header_cell("Share", CellAlignment::Right),
        header_cell("Entries", CellAlignment::Right),
    ]);

    for (idx, class) in summary.classes.iter().take(SUMMARY_ROWS).enumerate() {
        let class_cell = truncate_for_table(&class.name, PARSE_SUMMARY_NAME_WIDTH);
        if let Some(full_name) = &class_cell.full_value {
            truncated_categories.push((format!("#{}", idx + 1), full_name.clone()));
        }
        table.add_row(vec![
            right_cell(idx + 1),
            Cell::new(class_cell.display).set_alignment(CellAlignment::Left),
            right_cell(format_size(class.total_size_bytes)),
            right_cell(format!("{:.1}%", class.percentage)),
            right_cell(class.instances),
        ]);
    }

    (table, truncated_categories)
}

fn build_record_stats_table(summary: &HeapSummary) -> Table {
    let mut table = base_table();
    table.set_header(vec![
        header_cell("Record Tag", CellAlignment::Left),
        header_cell("Hex", CellAlignment::Right),
        header_cell("Entries", CellAlignment::Right),
        header_cell("Size", CellAlignment::Right),
    ]);

    for stat in summary.record_stats.iter().take(SUMMARY_ROWS) {
        table.add_row(vec![
            Cell::new(truncate_for_table(&stat.name, RECORD_TAG_NAME_WIDTH).display)
                .set_alignment(CellAlignment::Left),
            right_cell(format!("0x{:02X}", stat.tag)),
            right_cell(stat.count),
            right_cell(format_size(stat.bytes)),
        ]);
    }

    table
}

type TruncatedTableValues = Vec<(String, String)>;
type LeaksTableBuild = (Table, TruncatedTableValues, TruncatedTableValues);

/// Says so when a table of `total` rows shows only the first ones.
fn print_cut(total: usize, noun: &str) {
    if let Some(note) = cut_note(total.min(TABLE_ROWS), total as u64, noun) {
        println!("{note}");
    }
}

fn print_leak_cut(leaks: &[mnemosyne_core::analysis::LeakInsight]) {
    let total = leaks.first().and_then(|leak| leak.suspects_total);
    if let Some(note) =
        total.and_then(|total| cut_note(leaks.len(), total, "objects that match the leak filters"))
    {
        println!("{note}");
    }
}

fn build_leaks_table(leaks: &[mnemosyne_core::analysis::LeakInsight]) -> LeaksTableBuild {
    let mut table = base_table();
    let mut truncated_leak_ids = Vec::new();
    let mut truncated_classes = Vec::new();
    table.set_header(vec![
        header_cell("Leak ID", CellAlignment::Left),
        header_cell("Class", CellAlignment::Left),
        header_cell("Kind", CellAlignment::Left),
        header_cell("Severity", CellAlignment::Left),
        header_cell("Retained", CellAlignment::Right),
        header_cell("Objects", CellAlignment::Right),
    ]);

    for (idx, leak) in leaks.iter().enumerate() {
        let row_label = format!("row {}", idx + 1);
        let leak_id_cell = truncate_for_table(&leak.id, LEAK_ID_WIDTH);
        if let Some(full_id) = &leak_id_cell.full_value {
            truncated_leak_ids.push((
                format!("{row_label} | {}", leak_id_cell.display),
                full_id.clone(),
            ));
        }
        let class_cell = truncate_for_table(&leak.class_name, LEAK_CLASS_NAME_WIDTH);
        if let Some(full_name) = &class_cell.full_value {
            truncated_classes.push((
                format!("{row_label} | {}", class_cell.display),
                full_name.clone(),
            ));
        }
        table.add_row(vec![
            Cell::new(leak_id_cell.display).set_alignment(CellAlignment::Left),
            Cell::new(class_cell.display).set_alignment(CellAlignment::Left),
            Cell::new(format!("{:?}", leak.leak_kind)).set_alignment(CellAlignment::Left),
            severity_cell(leak.severity),
            right_cell(format_size(leak.retained_size_bytes)),
            right_cell(leak.retained_objects_text()),
        ]);
    }

    (table, truncated_leak_ids, truncated_classes)
}

fn build_histogram_table(histogram: &mnemosyne_core::HistogramResult) -> Table {
    let mut table = base_table();
    table.set_header(vec![
        header_cell("Group", CellAlignment::Left),
        header_cell("Instances", CellAlignment::Right),
        header_cell("Shallow", CellAlignment::Right),
        header_cell("Retained", CellAlignment::Right),
    ]);

    for entry in histogram.entries.iter().take(TABLE_ROWS) {
        table.add_row(vec![
            Cell::new(escape_controls(&entry.key)).set_alignment(CellAlignment::Left),
            right_cell(entry.instance_count),
            right_cell(format_size(entry.shallow_size)),
            right_cell(format_size(entry.retained_size)),
        ]);
    }

    table
}

fn build_top_instances_table(report: &mnemosyne_core::analysis::TopInstancesReport) -> Table {
    let mut table = base_table();
    table.set_header(vec![
        header_cell("Rank", CellAlignment::Right),
        header_cell("Class", CellAlignment::Left),
        header_cell("Shallow", CellAlignment::Right),
        header_cell("Retained", CellAlignment::Right),
    ]);

    for (idx, instance) in report.instances.iter().enumerate() {
        let class_cell = truncate_for_table(&instance.class_name, TOP_INSTANCE_CLASS_WIDTH);
        table.add_row(vec![
            right_cell(idx + 1),
            Cell::new(class_cell.display).set_alignment(CellAlignment::Left),
            right_cell(format_size(instance.shallow_size)),
            right_cell(format_size(
                instance.retained_size.unwrap_or(instance.shallow_size),
            )),
        ]);
    }

    table
}

fn build_referrer_table(report: &mnemosyne_core::analysis::ReferrerReport) -> Table {
    let mut table = base_table();
    table.set_header(vec![
        header_cell("Object", CellAlignment::Left),
        header_cell("Class", CellAlignment::Left),
        header_cell("Referrers", CellAlignment::Right),
        header_cell("Retained", CellAlignment::Right),
        header_cell("Top referrer classes", CellAlignment::Left),
    ]);

    for entry in &report.entries {
        let class_cell = truncate_for_table(&entry.class_name, TOP_INSTANCE_CLASS_WIDTH);
        let top_classes = entry
            .top_referrer_classes
            .iter()
            .map(|(class_name, count)| format!("{}({count})", escape_controls(class_name)))
            .collect::<Vec<_>>()
            .join(", ");
        table.add_row(vec![
            Cell::new(entry.object_id.as_str()).set_alignment(CellAlignment::Left),
            Cell::new(class_cell.display).set_alignment(CellAlignment::Left),
            right_cell(entry.referrer_count),
            right_cell(
                entry
                    .retained_size
                    .map(format_size)
                    .unwrap_or_else(|| "n/a".into()),
            ),
            Cell::new(top_classes).set_alignment(CellAlignment::Left),
        ]);
    }

    table
}

fn build_thread_table(report: &mnemosyne_core::analysis::ThreadReport) -> Table {
    let mut table = base_table();
    table.set_header(vec![
        header_cell("Name", CellAlignment::Left),
        header_cell("Retained", CellAlignment::Right),
        header_cell("Dominated Objects", CellAlignment::Right),
    ]);

    for thread in &report.top_retainers {
        let name_cell = truncate_for_table(&thread.name, THREAD_NAME_WIDTH);
        table.add_row(vec![
            Cell::new(name_cell.display).set_alignment(CellAlignment::Left),
            right_cell(format_size(thread.retained_bytes)),
            right_cell(thread.thread_local_count),
        ]);
    }

    table
}

fn print_thread_stacks(report: &mnemosyne_core::analysis::ThreadReport) {
    for thread in &report.top_retainers {
        let Some(stack_trace) = &thread.stack_trace else {
            continue;
        };

        println!();
        println!("{} {}", bold_label("Stack:"), escape_controls(&thread.name));
        for frame in stack_trace {
            let class_name = escape_controls(&frame.class_name.replace('/', ".")).into_owned();
            match (&frame.source_file, frame.line_number) {
                (Some(source_file), line) if line > 0 => {
                    println!(
                        "  at {}.{}({}:{})",
                        class_name, frame.method_name, source_file, line
                    );
                }
                (_, -3) => {
                    println!("  at {}.{}(Native Method)", class_name, frame.method_name);
                }
                (_, -2) => {
                    println!("  at {}.{}(Compiled Method)", class_name, frame.method_name);
                }
                (Some(source_file), _) => {
                    println!("  at {}.{}({})", class_name, frame.method_name, source_file);
                }
                (None, _) => {
                    println!("  at {}.{}(Unknown Source)", class_name, frame.method_name);
                }
            }
            for local in &frame.locals {
                let kind = match local.root_kind {
                    mnemosyne_core::analysis::FrameLocalRootKind::JavaFrame => "local",
                    mnemosyne_core::analysis::FrameLocalRootKind::JniLocal => "jni-local",
                };
                println!(
                    "      {kind}: {} ({})",
                    local.object_id,
                    escape_controls(&local.class_name)
                );
            }
        }
    }
}

fn build_string_duplicates_table(report: &mnemosyne_core::analysis::StringReport) -> Table {
    let mut table = base_table();
    table.set_header(vec![
        header_cell("Value", CellAlignment::Left),
        header_cell("Count", CellAlignment::Right),
        header_cell("Waste", CellAlignment::Right),
    ]);

    for group in report.duplicate_groups.iter().take(TABLE_ROWS) {
        let value_cell = truncate_for_table(&group.value, STRING_VALUE_WIDTH);
        table.add_row(vec![
            Cell::new(value_cell.display).set_alignment(CellAlignment::Left),
            right_cell(group.count),
            right_cell(format_size(group.total_wasted_bytes)),
        ]);
    }

    table
}

fn build_array_duplicates_table(report: &mnemosyne_core::analysis::ArrayReport) -> Table {
    let mut table = base_table();
    table.set_header(vec![
        header_cell("Element Type", CellAlignment::Left),
        header_cell("Length", CellAlignment::Right),
        header_cell("Count", CellAlignment::Right),
        header_cell("Waste", CellAlignment::Right),
    ]);

    for group in report.duplicate_groups.iter().take(TABLE_ROWS) {
        table.add_row(vec![
            Cell::new(format!("{}[]", escape_controls(&group.element_type)))
                .set_alignment(CellAlignment::Left),
            right_cell(group.length),
            right_cell(group.count),
            right_cell(format_size(group.total_wasted_bytes)),
        ]);
    }

    table
}

fn print_array_duplicates(report: &mnemosyne_core::analysis::ArrayReport) {
    if report.duplicate_groups.is_empty() {
        return;
    }

    println!();
    println!(
        "{}",
        bold_label(&format!(
            "Duplicate Array Analysis ({} arrays scanned, {} duplicate groups):",
            report.total_arrays,
            report.duplicate_groups.len()
        ))
    );
    println!(
        "  {} {}",
        bold_label("Total duplicate waste:"),
        format_size(report.total_duplicate_waste)
    );
    println!("{}", build_array_duplicates_table(report));
    print_cut(report.duplicate_groups.len(), "duplicate groups");
}

fn build_collection_table(report: &mnemosyne_core::analysis::CollectionReport) -> Table {
    let mut table = base_table();
    table.set_header(vec![
        header_cell("Type", CellAlignment::Left),
        header_cell("Size", CellAlignment::Right),
        header_cell("Capacity", CellAlignment::Right),
        header_cell("Fill", CellAlignment::Right),
        header_cell("Waste", CellAlignment::Right),
    ]);

    for collection in report.oversized_collections.iter().take(TABLE_ROWS) {
        let type_cell = truncate_for_table(&collection.collection_type, COLLECTION_TYPE_WIDTH);
        table.add_row(vec![
            Cell::new(type_cell.display).set_alignment(CellAlignment::Left),
            right_cell(collection.size),
            right_cell(collection.capacity.unwrap_or(0)),
            right_cell(format!(
                "{:.0}%",
                collection.fill_ratio.unwrap_or(0.0) * 100.0
            )),
            right_cell(format_size(collection.waste_bytes)),
        ]);
    }

    table
}

fn build_classloader_table(report: &mnemosyne_core::analysis::ClassLoaderReport) -> Table {
    let mut table = base_table();
    table.set_header(vec![
        header_cell("Loader", CellAlignment::Left),
        header_cell("Classes", CellAlignment::Right),
        // M22.D: render already-computed `unique_class_count` — presentation only,
        // no new analysis path.
        header_cell("Unique Classes", CellAlignment::Right),
        header_cell("Ancestors", CellAlignment::Right),
        header_cell("Instances", CellAlignment::Right),
        header_cell("Shallow", CellAlignment::Right),
        header_cell("Retained", CellAlignment::Right),
        header_cell("Parent loader", CellAlignment::Right),
    ]);

    for loader in report.loaders.iter().take(TABLE_ROWS) {
        let class_cell = truncate_for_table(&loader.class_name, CLASSLOADER_CLASS_WIDTH);
        table.add_row(vec![
            Cell::new(class_cell.display).set_alignment(CellAlignment::Left),
            right_cell(loader.loaded_class_count),
            right_cell(loader.unique_class_count),
            right_cell(loader.ancestor_chain.len()),
            right_cell(loader.instance_count),
            right_cell(format_size(loader.total_shallow_bytes)),
            right_cell(
                loader
                    .retained_bytes
                    .map(format_size)
                    .unwrap_or_else(|| "not available".into()),
            ),
            right_cell(
                loader
                    .parent_loader
                    .map_or_else(|| "-".into(), |id| id.to_string()),
            ),
        ]);
    }

    table
}

fn print_classloader_duplicates(report: &mnemosyne_core::analysis::ClassLoaderReport) {
    if report.duplicate_classes.is_empty() {
        return;
    }

    println!();
    println!(
        "{}",
        bold_label(&format!(
            "Duplicate classes across loaders ({}):",
            report.duplicate_classes.len()
        ))
    );
    for group in &report.duplicate_classes {
        let loader_ids = group
            .loader_object_ids
            .iter()
            .map(|id| format!("{id:#x}"))
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "  {} loaded by {} loaders: {}",
            style(escape_controls(&group.class_name)).cyan(),
            group.loader_count,
            loader_ids
        );
    }
}

fn print_classloader_leak_candidates(report: &mnemosyne_core::analysis::ClassLoaderReport) {
    if report.potential_leaks.is_empty() {
        return;
    }

    println!();
    println!("{}", bold_label("Potential classloader leaks:"));
    for candidate in &report.potential_leaks {
        println!(
            "  {} ({})",
            style(escape_controls(&candidate.class_name)).cyan(),
            candidate.reason
        );
    }
}

fn build_snapshot_table(manifests: &[SnapshotManifest]) -> Table {
    let mut table = base_table();
    table.set_header(vec![
        header_cell("Hash", CellAlignment::Left),
        header_cell("Heap Path", CellAlignment::Left),
        header_cell("Objects", CellAlignment::Right),
        header_cell("Created At", CellAlignment::Left),
        header_cell("Schema", CellAlignment::Right),
    ]);

    for manifest in manifests {
        let path_cell = truncate_for_table(&manifest.heap_path, SNAPSHOT_PATH_WIDTH);
        table.add_row(vec![
            Cell::new(short_hash(&manifest.heap_sha256)).set_alignment(CellAlignment::Left),
            Cell::new(path_cell.display).set_alignment(CellAlignment::Left),
            right_cell(manifest.object_count),
            Cell::new(manifest.created_at.as_str()).set_alignment(CellAlignment::Left),
            right_cell(manifest.schema_version),
        ]);
    }

    table
}

fn short_hash(hash: &str) -> String {
    hash.chars().take(SNAPSHOT_HASH_SHORT_LEN).collect()
}

fn base_table() -> Table {
    let mut table = Table::new();
    table.load_style(ASCII_BORDERS_ONLY_CONDENSED);
    table.set_content_arrangement(ContentArrangement::Dynamic);
    table
}

fn header_cell(label: &str, alignment: CellAlignment) -> Cell {
    Cell::new(label)
        .add_attribute(Attribute::Bold)
        .set_alignment(alignment)
}

fn right_cell(value: impl ToString) -> Cell {
    Cell::new(value.to_string()).set_alignment(CellAlignment::Right)
}

fn severity_cell(severity: LeakSeverity) -> Cell {
    let label = format!("{severity:?}");
    Cell::new(label).set_alignment(CellAlignment::Left)
}

fn write_query_cell(out: &mut impl Write, cell: &CellValue) -> std::io::Result<()> {
    match cell {
        CellValue::Id(id) => write!(out, "0x{id:08X}"),
        CellValue::Str(value) => out.write_all(value.as_bytes()),
        CellValue::Int(value) => write!(out, "{value}"),
        CellValue::Bool(value) => write!(out, "{value}"),
        CellValue::Null => out.write_all(b"null"),
        CellValue::Share(part, whole) => {
            write!(out, "{:.2}%", *part as f64 * 100.0 / (*whole).max(1) as f64)
        }
    }
}

fn format_query_row(row: &[CellValue]) -> String {
    let mut line = Vec::new();
    for (at, cell) in row.iter().enumerate() {
        if at > 0 {
            line.extend_from_slice(b" | ");
        }
        // Writing to a vector cannot fail.
        let _ = write_query_cell(&mut line, cell);
    }
    String::from_utf8_lossy(&line).into_owned()
}

/// Writes the rows through one buffer: a result can have millions of them, and
/// standard output on its own writes each line as it comes.
fn print_query_rows(rows: &[Vec<CellValue>]) -> std::io::Result<()> {
    let mut out = BufWriter::new(std::io::stdout().lock());
    for row in rows {
        write_query_row(&mut out, row)?;
    }
    out.flush()
}

fn write_query_row(out: &mut impl Write, row: &[CellValue]) -> std::io::Result<()> {
    for (at, cell) in row.iter().enumerate() {
        if at > 0 {
            out.write_all(b" | ")?;
        }
        write_query_cell(out, cell)?;
    }
    out.write_all(b"\n")
}

fn print_full_value_section(title: &str, values: &[(String, String)]) {
    if values.is_empty() {
        return;
    }

    println!("{}", bold_label(title));
    for (label, full_value) in values {
        println!("  {label} -> {full_value}");
    }
}

struct TruncatedTableValue {
    display: String,
    full_value: Option<String>,
}

fn truncate_for_table(value: &str, max_width: usize) -> TruncatedTableValue {
    let value = escape_controls(value);
    if value.chars().count() <= max_width {
        return TruncatedTableValue {
            display: value.to_string(),
            full_value: None,
        };
    }

    if max_width <= 3 {
        return TruncatedTableValue {
            display: ".".repeat(max_width),
            full_value: Some(value.to_string()),
        };
    }

    let truncated: String = value.chars().take(max_width - 3).collect();
    TruncatedTableValue {
        display: format!("{truncated}..."),
        full_value: Some(value.to_string()),
    }
}

fn section_label(label: &str) -> StyledObject<&str> {
    style(label).bold().cyan()
}

fn bold_label(label: &str) -> StyledObject<&str> {
    style(label).bold()
}

fn styled_provenance(kind: ProvenanceKind) -> StyledObject<String> {
    let text = format!("{kind:?}").to_uppercase();
    match kind {
        ProvenanceKind::Synthetic => style(text).red(),
        ProvenanceKind::Partial => style(text).yellow(),
        ProvenanceKind::Fallback => style(text).yellow(),
        ProvenanceKind::Placeholder => style(text).dim(),
    }
}

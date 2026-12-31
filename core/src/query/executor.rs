use super::synth::synth_to_string;
use super::types::{
    BuiltInField, CellValue, ClassPattern, ComparisonOp, FieldRef, Query, QueryError, QueryResult,
    QueryStatement, SelectClause, TraversalFunction, Value, WhereClause,
    MAX_MULTI_CLASS_FROM_LIST_SIZE, MAX_OBJECTS_FIELD_HOPS,
};
use crate::snapshot::{Object, Snapshot};
use crate::{
    analysis::string_analysis::extract_string_value,
    graph::{gc_root_path::GcRootPathIndex, DominatorTree, VIRTUAL_ROOT_ID},
    hprof::DUMP_UNAVAILABLE,
    hprof::{field_types, ClassId, FieldValue, ObjectId},
    operation::{quiet, stop_asked, until_stopped, walk, OperationPhase, Progress},
};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::sync::OnceLock;

/// Bounded-walk-with-cycle-guard depth for `dominators(...)` chain
/// resolution. Mirrors the pattern established by M13's
/// `resolve_loader_chain` and M15 15.B's `resolve_superclass_key` walk.
/// Dominator chains cannot actually cycle by construction (the dominator
/// tree is a tree), but the bound and visited-set guard cost nothing and
/// match this codebase's established discipline for chain walks.
const DOMINATOR_CHAIN_MAX_DEPTH: usize = 64;

/// Executor-side mirror of `parser::MAX_SUBQUERY_NESTING_DEPTH` (M15 Slice
/// 15.E): defense-in-depth against a `Query` assembled directly (bypassing
/// the parser, e.g. via the MCP surface) with more than one level of
/// `ClassPattern::Subquery` nesting -- returns a structured `QueryError`
/// rather than recursing without bound, same discipline as 15.D's
/// independent regex-compile defense-in-depth check.
const MAX_SUBQUERY_NESTING_DEPTH: usize = 1;
const SUBQUERY_NESTING_DEPTH_EXCEEDED_MESSAGE: &str =
    "subquery nesting depth exceeded: OQL subqueries support only one level of nesting";
const DOMINATORS_OVERVIEW_HINT: &str =
    "re-run with --mode deep; dominators(...) requires a deep-mode dominator tree.";

const GC_ROOT_PATH_OVERVIEW_HINT: &str =
    "re-run with --mode deep; @gcRootPath requires deep-mode object graph traversal.";
const OBJECTS_OVERVIEW_HINT: &str =
    "re-run with --mode deep; OBJECTS requires deep-mode object field traversal.";
const NULL_PREDICATE_OVERVIEW_HINT: &str =
    "re-run with --mode deep; IS NULL and IS NOT NULL require deep-mode instance field data.";
const RETAINED_SIZE_OVERVIEW_HINT: &str =
    "re-run with --mode deep or use @shallowSize for a per-object approximation.";
const STRING_PREDICATE_OVERVIEW_HINT: &str =
    "re-run with --mode deep; LIKE, CONTAINS, and =~ on instance fields require deep-mode field data.";
const TO_STRING_OVERVIEW_HINT: &str =
    "re-run with --mode deep; @toString requires deep-mode field data.";

/// What a query computes from the graph: the dominator tree, when there is one,
/// and the GC root paths, built the first time a row asks for one.
/// Objects written at each end of a `@gcRootPath` too long to write whole.
const PATH_END_OBJECTS: usize = 30;
/// Cell text a result with a `@gcRootPath` column may hold before it stops
/// taking rows.
const PATH_RESULT_BYTES: usize = 6 * 1024 * 1024;

/// What `SELECT *` shows.
const SELECT_ALL: [FieldRef; 2] = [
    FieldRef::BuiltIn(BuiltInField::ObjectId),
    FieldRef::BuiltIn(BuiltInField::ClassName),
];

struct Derived<'a> {
    /// Write every GC root path and every row, whatever the size.
    full_paths: bool,
    /// Rows to make; the rest are only counted.
    max_rows: usize,
    /// No dominator tree will ever be there: queries needing a deep heap are
    /// refused.
    overview: bool,
    dominator: Option<&'a DominatorTree>,
    /// Built once, and shared by the threads that make rows.
    gc_root_paths: OnceLock<GcRootPathIndex>,
}

impl<'a> Derived<'a> {
    fn new(dominator: Option<&'a DominatorTree>) -> Self {
        Self {
            full_paths: false,
            max_rows: usize::MAX,
            overview: dominator.is_none(),
            dominator,
            gc_root_paths: OnceLock::new(),
        }
    }

    fn gc_root_paths(&self, graph: &impl Snapshot) -> &GcRootPathIndex {
        self.gc_root_paths
            .get_or_init(|| GcRootPathIndex::new(graph))
    }
}

/// Runs a query. A result holding `@gcRootPath` is kept to a usable size: long
/// paths are written as their two ends and rows stop at a total size.
pub fn execute_query(
    query: &Query,
    graph: &impl Snapshot,
    dominator: Option<&DominatorTree>,
) -> Result<QueryResult, QueryError> {
    execute(query, graph, &Derived::new(dominator))
}

/// Like [`execute_query`], making only the first `max_rows` rows.
/// `total_matched` still counts them all. For a caller that answers in one
/// reply.
pub fn execute_query_capped(
    query: &Query,
    graph: &impl Snapshot,
    dominator: Option<&DominatorTree>,
    max_rows: usize,
) -> Result<QueryResult, QueryError> {
    let mut derived = Derived::new(dominator);
    derived.max_rows = max_rows;
    execute(query, graph, &derived)
}

/// [`execute_query_capped`] for a heap whose dominator tree is not built yet:
/// `build` is called only for a query that reads the tree.
pub fn execute_query_building<E: From<QueryError>>(
    query: &Query,
    graph: &impl Snapshot,
    max_rows: usize,
    build: impl FnOnce() -> Result<DominatorTree, E>,
) -> Result<QueryResult, E> {
    let dominator = query_needs_dominators(query).then(build).transpose()?;
    let mut derived = Derived::new(dominator.as_ref());
    derived.overview = false;
    derived.max_rows = max_rows;
    Ok(execute(query, graph, &derived)?)
}

fn query_needs_dominators(query: &Query) -> bool {
    query_uses_retained_size(query)
        || match &query.from.class_pattern {
            ClassPattern::Traversal(TraversalFunction::Dominators(_)) => true,
            ClassPattern::Subquery(inner) => query_needs_dominators(inner),
            _ => false,
        }
}

/// Like [`execute_query`], with every path and row written whole.
pub fn execute_query_with_full_paths(
    query: &Query,
    graph: &impl Snapshot,
    dominator: Option<&DominatorTree>,
) -> Result<QueryResult, QueryError> {
    let mut derived = Derived::new(dominator);
    derived.full_paths = true;
    execute(query, graph, &derived)
}

fn execute(
    query: &Query,
    graph: &impl Snapshot,
    derived: &Derived,
) -> Result<QueryResult, QueryError> {
    let matched_ids = sorted_matches(query, graph, derived)?;
    finalize_query_result(
        &query.select,
        query.limit,
        graph,
        derived,
        matched_ids,
        projected_columns(&query.select),
    )
}

/// The ids `query` selects, in address order, before its `LIMIT`.
fn sorted_matches(
    query: &Query,
    graph: &impl Snapshot,
    derived: &Derived,
) -> Result<Vec<ObjectId>, QueryError> {
    validate_supported_query(query, derived)?;
    if query_reads_values(query) && !graph.values_available() {
        return Err(QueryError::Unsupported(DUMP_UNAVAILABLE.to_string()));
    }

    // Compile any `=~` regex patterns in the WHERE clause exactly once, here,
    // before either candidate loop below -- not once per candidate object.
    // The parser already validated pattern syntax eagerly (fail-fast, before
    // any graph work), but a `Query` can also be built directly by a caller
    // that bypassed the string parser (e.g. the MCP surface), so this is
    // also the defense-in-depth compile point (M15 Slice 15.D).
    let regexes: Vec<Option<Regex>> = match &query.filter {
        Some(filter) => compile_regex_conditions(filter)?,
        None => Vec::new(),
    };

    let mut matched_ids = resolve_matched_ids(query, graph, derived, &regexes)?;
    matched_ids.sort_unstable();

    Ok(matched_ids)
}

/// Rows each thread makes before the next ones are asked for.
const ROWS_PER_THREAD: usize = 16 * 1024;
/// The same for rows holding a whole GC root path, which can be megabytes each.
const PATH_ROWS_PER_THREAD: usize = 8;

/// What [`answer_query`] gives.
pub enum Answer<'a, G> {
    /// A result whose rows are made when they are written.
    Rows(Rows<'a, G>),
    /// A result that had to be made whole: `OBJECTS`, whose count needs every
    /// row, and a cut `@gcRootPath`, whose rows stop at a total size.
    Whole(QueryResult),
}

/// Like [`execute_query`], for a caller that writes the rows out: a result of
/// millions of rows is not held in memory.
pub fn answer_query<'a, G: Snapshot + Sync>(
    query: &'a Query,
    graph: &'a G,
    dominator: Option<&'a DominatorTree>,
    full_paths: bool,
) -> Result<Answer<'a, G>, QueryError> {
    let mut derived = Derived::new(dominator);
    derived.full_paths = full_paths;
    let fields: &[FieldRef] = match &query.select {
        SelectClause::Fields(fields)
            if full_paths
                || !select_references_built_in(&query.select, BuiltInField::GcRootPath) =>
        {
            fields
        }
        SelectClause::All => &SELECT_ALL,
        _ => return execute(query, graph, &derived).map(Answer::Whole),
    };

    let mut ids = sorted_matches(query, graph, &derived)?;
    let matched = ids.len();
    ids.truncate(query.limit.unwrap_or(matched));
    Ok(Answer::Rows(Rows {
        columns: projected_columns(&query.select),
        truncated: ids.len() < matched,
        ids,
        fields,
        graph,
        derived,
    }))
}

/// The rows of a query, not yet made.
pub struct Rows<'a, G> {
    pub columns: Vec<String>,
    /// Whether the query's `LIMIT` left rows out.
    pub truncated: bool,
    ids: Vec<ObjectId>,
    fields: &'a [FieldRef],
    graph: &'a G,
    derived: Derived<'a>,
}

impl<G: Snapshot + Sync> Rows<'_, G> {
    pub fn count(&self) -> usize {
        self.ids.len()
    }

    /// Makes the rows, several threads at once, and writes them to `out` in
    /// order. `encode` adds the bytes of one row. Stops early on a cancel.
    pub fn write(
        &self,
        out: &mut impl Write,
        encode: impl Fn(&[CellValue], &mut Vec<u8>) + Sync,
    ) -> std::io::Result<()> {
        let threads = std::thread::available_parallelism().map_or(1, usize::from);
        let mut buffers = vec![Vec::new(); threads];
        let mut progress = Progress::new(OperationPhase::Rendering, "rows", self.ids.len());
        let per_thread = if self
            .fields
            .contains(&FieldRef::BuiltIn(BuiltInField::GcRootPath))
        {
            PATH_ROWS_PER_THREAD
        } else {
            ROWS_PER_THREAD
        };
        for batch in self.ids.chunks(threads * per_thread) {
            if stop_asked() {
                break;
            }
            std::thread::scope(|scope| {
                for (ids, buffer) in batch.chunks(per_thread).zip(&mut buffers) {
                    let encode = &encode;
                    scope.spawn(move || {
                        for &id in ids {
                            let (row, _) = project_row(self.fields, self.graph, &self.derived, id);
                            encode(&row, buffer);
                        }
                    });
                }
            });
            for buffer in &mut buffers {
                out.write_all(buffer)?;
                buffer.clear();
            }
            batch.iter().for_each(|_| progress.step());
        }
        progress.finish();
        Ok(())
    }
}

/// Evaluates a top-level OQL statement -- a single `Query`, or two `Query`s
/// joined by `UNION` (M15 Slice 15.E). Pairs with `parser::parse_query_statement`;
/// `execute_query` above is unchanged and keeps handling a bare `Query`
/// exactly as before for every caller that doesn't need `UNION`.
pub fn execute_query_statement(
    statement: &QueryStatement,
    graph: &impl Snapshot,
    dominator: Option<&DominatorTree>,
) -> Result<QueryResult, QueryError> {
    match statement {
        QueryStatement::Single(query) => execute_query(query, graph, dominator),
        QueryStatement::Union(left, right) => {
            execute_union_query(left, right, graph, &Derived::new(dominator))
        }
    }
}

/// Runs `left` and `right` independently through the ordinary
/// candidate-resolution pipeline (`resolve_matched_ids` -- the same routine
/// every `FromClause` source, including a one-level subquery, already
/// funnels through), each bounded by its own `LIMIT` if it has one, unions
/// the two resulting object-id sets with duplicates removed by object id
/// (M15 Slice 15.E §4.1 item 5), and projects the combined id set through
/// `left`'s own `SELECT`.
///
/// `UNION` cannot simply concatenate two already-projected `QueryResult`s:
/// deduplication is defined "by object id" (§4.1 item 5), but a projected
/// row does not always carry an identifiable object id (e.g.
/// `SELECT @className FROM ...`) -- so the dedup has to happen at the
/// id-set level, before either side's `SELECT` runs, exactly mirroring how
/// `ClassPattern::Subquery`'s inner query contributes a bare id set rather
/// than a projected result.
///
/// Each side's own `LIMIT` (the grammar lets either `<query1>` or
/// `<query2>` carry one, since each is parsed as a complete, independent
/// query body) bounds *that side's own contribution* before the merge --
/// i.e. `<query> LIMIT n` on one side of `UNION` behaves exactly as it
/// would if that side were run standalone, not as a limit on the final
/// merged/deduplicated total. There is no separate statement-level `LIMIT`
/// concept for the combined result, so `left`'s `SELECT` wins for the
/// combined projection (matching SQL `UNION`'s expectation that both sides
/// share a column shape -- this implementation does not require it, but
/// the shape mismatch is the caller's to avoid) and no further limit is
/// applied to the already-bounded, deduplicated merge.
fn execute_union_query(
    left: &Query,
    right: &Query,
    graph: &impl Snapshot,
    derived: &Derived,
) -> Result<QueryResult, QueryError> {
    // `resolve_ids_bounded_by_own_limit` validates each side independently
    // (overview-mode feature gates included) before resolving it, so no
    // separate `validate_supported_query` call is needed here.
    let scans = quiet();
    let left_ids = resolve_ids_bounded_by_own_limit(left, graph, derived, 0)?;
    let right_ids = resolve_ids_bounded_by_own_limit(right, graph, derived, 0)?;
    drop(scans);

    let mut seen: HashSet<ObjectId> = HashSet::with_capacity(left_ids.len() + right_ids.len());
    let mut merged = Vec::with_capacity(left_ids.len() + right_ids.len());
    for object_id in left_ids.into_iter().chain(right_ids) {
        if seen.insert(object_id) {
            merged.push(object_id);
        }
    }
    merged.sort_unstable();

    let columns = projected_columns(&left.select);
    finalize_query_result(&left.select, None, graph, derived, merged, columns)
}

/// Resolves `query`'s `FromClause` source to its matched-and-filtered
/// object-id set: a plain class-name/glob scan, a traversal function
/// (`outbounds`/`inbounds`/`dominators`), or a one-level subquery -- every
/// variant converges on the same "candidate set, then apply this query's
/// own WHERE" shape. Used directly by `execute_query` (a top-level query is
/// never itself nested inside a subquery, hence depth 0) and indirectly, via
/// `resolve_ids_bounded_by_own_limit`, by `execute_union_query` and
/// `resolve_subquery_candidates`.
fn resolve_matched_ids(
    query: &Query,
    graph: &impl Snapshot,
    derived: &Derived,
    regexes: &[Option<Regex>],
) -> Result<Vec<ObjectId>, QueryError> {
    resolve_matched_ids_at_depth(query, graph, derived, regexes, 0)
}

fn resolve_matched_ids_at_depth(
    query: &Query,
    graph: &impl Snapshot,
    derived: &Derived,
    regexes: &[Option<Regex>],
    depth: usize,
) -> Result<Vec<ObjectId>, QueryError> {
    match &query.from.class_pattern {
        ClassPattern::Traversal(traversal) => {
            // Traversal FROM sources (outbounds/inbounds/dominators) already
            // resolve to an explicit object-id set -- no full-graph class-name
            // scan needed, just filter that set through the ordinary WHERE
            // pipeline exactly like a class-pattern FROM source does.
            let candidates = resolve_traversal_candidates(*traversal, graph, derived)?;
            let mut ids = Vec::with_capacity(candidates.len());
            for object_id in candidates {
                if stop_asked() {
                    break;
                }
                // Dangling reference in the source object's edge list:
                // silently skip, consistent with OBJECTS projection's handling
                // of unresolved targets elsewhere in this module.
                let Some(object) = graph.object(object_id) else {
                    continue;
                };
                if matches_filter(query, graph, derived, object, regexes)? {
                    ids.push(object_id);
                }
            }
            Ok(ids)
        }
        ClassPattern::Subquery(inner) => {
            if depth >= MAX_SUBQUERY_NESTING_DEPTH {
                return Err(QueryError::Unsupported(
                    SUBQUERY_NESTING_DEPTH_EXCEEDED_MESSAGE.into(),
                ));
            }
            let candidates = resolve_subquery_candidates(inner, graph, derived, depth + 1)?;
            let mut ids = Vec::with_capacity(candidates.len());
            for object_id in candidates {
                if stop_asked() {
                    break;
                }
                let Some(object) = graph.object(object_id) else {
                    continue;
                };
                if matches_filter(query, graph, derived, object, regexes)? {
                    ids.push(object_id);
                }
            }
            Ok(ids)
        }
        ClassPattern::Exact(_) | ClassPattern::Glob(_) => resolve_class_pattern_candidates(
            graph,
            derived,
            query,
            std::slice::from_ref(&query.from.class_pattern),
            regexes,
        ),
        ClassPattern::Multi(patterns) => {
            if patterns.len() > MAX_MULTI_CLASS_FROM_LIST_SIZE {
                return Err(QueryError::Unsupported(format!(
                    "multi-class FROM list exceeds limit of {MAX_MULTI_CLASS_FROM_LIST_SIZE} class patterns"
                )));
            }
            resolve_class_pattern_candidates(graph, derived, query, patterns, regexes)
        }
    }
}

/// Evaluates a subquery's own FROM+WHERE+LIMIT pipeline -- never its
/// `SELECT` clause, which is irrelevant here: like `outbounds`/`inbounds`/
/// `dominators`, a subquery FROM source contributes a bare object-id set,
/// not a projected result. The outer query performs its own independent
/// `SELECT` projection over whichever candidates survive both the inner
/// and outer `WHERE` clauses (M15 Slice 15.E §4.1 item 4). `depth` is the
/// nesting depth `inner` itself is evaluated at; see
/// `MAX_SUBQUERY_NESTING_DEPTH` for the bound this enforces.
fn resolve_subquery_candidates(
    inner: &Query,
    graph: &impl Snapshot,
    derived: &Derived,
    depth: usize,
) -> Result<Vec<ObjectId>, QueryError> {
    resolve_ids_bounded_by_own_limit(inner, graph, derived, depth)
}

/// Resolves `query`'s own FROM+WHERE candidate set (via
/// `resolve_matched_ids_at_depth`, starting the subquery-nesting count at
/// `depth`) and bounds it by `query`'s own `LIMIT`, if it has one. Shared by
/// two call sites that both need "the id set this query would contribute,
/// standalone" rather than a projected `QueryResult`: a `ClassPattern::Subquery`
/// FROM source (`resolve_subquery_candidates`, `depth` threading the parser's
/// one-level nesting bound through) and each independent side of a `UNION`
/// (`execute_union_query`, always at `depth` 0 -- a `UNION` side is never
/// itself inside a subquery's nesting count).
fn resolve_ids_bounded_by_own_limit(
    query: &Query,
    graph: &impl Snapshot,
    derived: &Derived,
    depth: usize,
) -> Result<Vec<ObjectId>, QueryError> {
    validate_supported_query(query, derived)?;

    let regexes: Vec<Option<Regex>> = match &query.filter {
        Some(filter) => compile_regex_conditions(filter)?,
        None => Vec::new(),
    };

    let mut ids = resolve_matched_ids_at_depth(query, graph, derived, &regexes, depth)?;
    ids.sort_unstable();
    if let Some(limit) = query.limit {
        ids.truncate(limit);
    }
    Ok(ids)
}

/// Shared tail of `execute_query`/`execute_union_query`: projects an
/// already-resolved, already-sorted `matched_ids` candidate set through the
/// given `select`/`limit`. Takes `select`/`limit` directly rather than a
/// whole `Query` so `execute_union_query` can pass `left`'s `SELECT` with
/// `limit: None` (each side's own `LIMIT` was already applied to its own
/// contribution before the merge -- see `execute_union_query`'s doc
/// comment -- so the combined, deduplicated id set is not truncated
/// again here). Still reuses the identical `OBJECTS` vs.
/// ordinary-projection branching and `total_matched`/`truncated`
/// bookkeeping `execute_query` always used.
fn finalize_query_result(
    select: &SelectClause,
    limit: Option<usize>,
    graph: &impl Snapshot,
    derived: &Derived,
    mut matched_ids: Vec<ObjectId>,
    columns: Vec<String>,
) -> Result<QueryResult, QueryError> {
    match select {
        SelectClause::Objects(field) => {
            let max = derived.max_rows;
            return execute_objects_projection(
                limit,
                max,
                graph,
                field,
                matched_ids,
                columns,
                false,
            );
        }
        SelectClause::DistinctObjects(field) => {
            let max = derived.max_rows;
            return execute_objects_projection(
                limit,
                max,
                graph,
                field,
                matched_ids,
                columns,
                true,
            );
        }
        SelectClause::All | SelectClause::Fields(_) => {}
    }

    let total_before_limit = matched_ids.len();
    if let Some(limit) = limit {
        matched_ids.truncate(limit);
    }

    let budget = (!derived.full_paths
        && select_references_built_in(select, BuiltInField::GcRootPath))
    .then_some(PATH_RESULT_BYTES);
    let total_matched = matched_ids.len();
    let mut rows = Vec::new();
    let (mut bytes, mut paths_cut) = (0, 0);
    let fields: &[FieldRef] = match select {
        SelectClause::Fields(fields) => fields,
        _ => &SELECT_ALL,
    };
    let shown = matched_ids.into_iter().take(derived.max_rows);
    for object_id in walk(OperationPhase::Rendering, "rows", shown) {
        let (row, cut) = project_row(fields, graph, derived, object_id);
        if let Some(budget) = budget {
            bytes += row
                .iter()
                .map(|cell| match cell {
                    CellValue::Str(text) => text.len(),
                    _ => 16,
                })
                .sum::<usize>();
            if bytes > budget {
                break;
            }
        }
        paths_cut += usize::from(cut);
        rows.push(row);
    }

    Ok(QueryResult {
        columns,
        truncated: rows.len() < total_matched
            || limit.is_some_and(|limit| total_before_limit > limit),
        rows,
        total_matched,
        paths_cut,
    })
}

fn projected_columns(select: &SelectClause) -> Vec<String> {
    match select {
        SelectClause::All => vec!["@objectId".into(), "@className".into()],
        SelectClause::Fields(fields) => fields.iter().map(field_label).collect(),
        SelectClause::Objects(_) | SelectClause::DistinctObjects(_) => {
            vec!["@objectId".into(), "@className".into()]
        }
    }
}

fn field_label(field: &FieldRef) -> String {
    match field {
        FieldRef::BuiltIn(BuiltInField::ObjectId) => "@objectId".into(),
        FieldRef::BuiltIn(BuiltInField::ClassName) => "@className".into(),
        FieldRef::BuiltIn(BuiltInField::ShallowSize) => "@shallowSize".into(),
        FieldRef::BuiltIn(BuiltInField::RetainedSize) => "@retainedSize".into(),
        FieldRef::BuiltIn(BuiltInField::ObjectAddress) => "@objectAddress".into(),
        FieldRef::BuiltIn(BuiltInField::ToString) => "@toString".into(),
        FieldRef::BuiltIn(BuiltInField::GcRootPath) => "@gcRootPath".into(),
        FieldRef::InstanceField(name) => name.clone(),
    }
}

fn validate_supported_query(query: &Query, derived: &Derived) -> Result<(), QueryError> {
    if derived.overview {
        if query_references_gc_root_path(query) {
            return Err(QueryError::feature_unavailable_in_overview_mode(
                "@gcRootPath",
                GC_ROOT_PATH_OVERVIEW_HINT,
            ));
        }

        if matches!(
            query.select,
            SelectClause::Objects(_) | SelectClause::DistinctObjects(_)
        ) {
            return Err(QueryError::feature_unavailable_in_overview_mode(
                "OBJECTS",
                OBJECTS_OVERVIEW_HINT,
            ));
        }

        if query_uses_null_predicates(query) {
            return Err(QueryError::feature_unavailable_in_overview_mode(
                "IS NULL / IS NOT NULL",
                NULL_PREDICATE_OVERVIEW_HINT,
            ));
        }

        if query_uses_retained_size(query) {
            return Err(QueryError::feature_unavailable_in_overview_mode(
                "@retainedSize",
                RETAINED_SIZE_OVERVIEW_HINT,
            ));
        }

        if query_uses_to_string(query) {
            return Err(QueryError::feature_unavailable_in_overview_mode(
                "@toString",
                TO_STRING_OVERVIEW_HINT,
            ));
        }

        if let Some(feature) = query_uses_instance_string_predicates(query) {
            return Err(QueryError::feature_unavailable_in_overview_mode(
                feature,
                STRING_PREDICATE_OVERVIEW_HINT,
            ));
        }

        if matches!(
            query.from.class_pattern,
            ClassPattern::Traversal(TraversalFunction::Dominators(_))
        ) {
            return Err(QueryError::feature_unavailable_in_overview_mode(
                "dominators(...)",
                DOMINATORS_OVERVIEW_HINT,
            ));
        }
    }

    Ok(())
}

fn query_references_gc_root_path(query: &Query) -> bool {
    select_references_built_in(&query.select, BuiltInField::GcRootPath)
        || query.filter.as_ref().is_some_and(|filter| {
            filter
                .conditions
                .iter()
                .any(|condition| condition.field == FieldRef::BuiltIn(BuiltInField::GcRootPath))
        })
}

fn query_uses_null_predicates(query: &Query) -> bool {
    query.filter.as_ref().is_some_and(|filter| {
        filter
            .conditions
            .iter()
            .any(|condition| matches!(condition.op, ComparisonOp::IsNull | ComparisonOp::IsNotNull))
    })
}

fn query_uses_to_string(query: &Query) -> bool {
    select_references_built_in(&query.select, BuiltInField::ToString)
        || query.filter.as_ref().is_some_and(|filter| {
            filter
                .conditions
                .iter()
                .any(|condition| condition.field == FieldRef::BuiltIn(BuiltInField::ToString))
        })
}

fn query_uses_instance_string_predicates(query: &Query) -> Option<String> {
    query.filter.as_ref().and_then(|filter| {
        filter.conditions.iter().find_map(|condition| {
            if !matches!(
                condition.op,
                ComparisonOp::Like | ComparisonOp::Contains | ComparisonOp::RegexMatch
            ) {
                return None;
            }

            match &condition.field {
                FieldRef::InstanceField(name) => Some(name.clone()),
                _ => None,
            }
        })
    })
}

fn query_reads_values(query: &Query) -> bool {
    let reads = |field: &FieldRef| {
        matches!(
            field,
            FieldRef::InstanceField(_) | FieldRef::BuiltIn(BuiltInField::ToString)
        )
    };
    let selects = match &query.select {
        SelectClause::All => false,
        SelectClause::Fields(fields) => fields.iter().any(reads),
        SelectClause::Objects(field) | SelectClause::DistinctObjects(field) => reads(field),
    };
    selects
        || query
            .filter
            .as_ref()
            .is_some_and(|filter| filter.conditions.iter().any(|c| reads(&c.field)))
}

fn query_uses_retained_size(query: &Query) -> bool {
    select_references_built_in(&query.select, BuiltInField::RetainedSize)
        || query.filter.as_ref().is_some_and(|filter| {
            filter
                .conditions
                .iter()
                .any(|condition| condition.field == FieldRef::BuiltIn(BuiltInField::RetainedSize))
        })
}

fn select_references_built_in(select: &SelectClause, built_in: BuiltInField) -> bool {
    match select {
        SelectClause::All => false,
        SelectClause::Fields(fields) => fields.contains(&FieldRef::BuiltIn(built_in)),
        SelectClause::Objects(field) | SelectClause::DistinctObjects(field) => {
            *field == FieldRef::BuiltIn(built_in)
        }
    }
}

fn execute_objects_projection(
    limit: Option<usize>,
    max_rows: usize,
    graph: &impl Snapshot,
    field: &FieldRef,
    matched_ids: Vec<ObjectId>,
    columns: Vec<String>,
    distinct: bool,
) -> Result<QueryResult, QueryError> {
    let shown = limit.unwrap_or(usize::MAX).min(max_rows);
    let mut rows = Vec::new();
    let mut found = 0usize;
    let mut seen_targets: HashSet<ObjectId> = HashSet::new();

    // The paths are followed by several threads at once; the targets are then
    // taken in the order of their sources.
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let mut progress = Progress::new(OperationPhase::Rendering, "rows", matched_ids.len());
    for batch in matched_ids.chunks(threads * ROWS_PER_THREAD) {
        if stop_asked() {
            break;
        }
        let resolved = std::thread::scope(|scope| {
            let workers: Vec<_> = batch
                .chunks(ROWS_PER_THREAD)
                .map(|ids| {
                    scope.spawn(move || {
                        ids.iter()
                            .map(|&id| resolve_objects_projection_target(field, graph, id))
                            .collect::<Result<Vec<_>, _>>()
                    })
                })
                .collect();
            workers
                .into_iter()
                .map(|worker| {
                    worker
                        .join()
                        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
                })
                .collect::<Vec<_>>()
        });
        for targets in resolved {
            // Match MAT-style OBJECTS behavior: null and dangling refs do not emit a row.
            for target_id in targets?.into_iter().flatten() {
                // DISTINCT OBJECTS: collapse duplicate projected targets by object id
                // (MAT "Select unique objects"), preserving first-seen order.
                if distinct && !seen_targets.insert(target_id) {
                    continue;
                }

                found += 1;
                if rows.len() < shown {
                    rows.push(project_row(&SELECT_ALL, graph, &Derived::new(None), target_id).0);
                }
            }
        }
        batch.iter().for_each(|_| progress.step());
    }
    progress.finish();

    let total_matched = found.min(limit.unwrap_or(found));
    Ok(QueryResult {
        columns,
        truncated: rows.len() < total_matched || limit.is_some_and(|limit| found > limit),
        rows,
        total_matched,
        paths_cut: 0,
    })
}

fn resolve_objects_projection_target(
    field: &FieldRef,
    graph: &impl Snapshot,
    object_id: ObjectId,
) -> Result<Option<ObjectId>, QueryError> {
    let FieldRef::InstanceField(path) = field else {
        return Err(QueryError::Unsupported(
            "OBJECTS requires an instance field expression".into(),
        ));
    };

    let hop_fields = parse_objects_field_hops(path, graph, object_id)?;
    let mut current_id = object_id;
    let mut visited: HashSet<ObjectId> = HashSet::new();
    visited.insert(object_id);

    for (index, field_name) in hop_fields.iter().enumerate() {
        let Some(next_id) = resolve_objects_single_hop(graph, current_id, field_name)? else {
            return Ok(None);
        };
        let is_last_hop = index + 1 == hop_fields.len();
        if !visited.insert(next_id) {
            // Preserve a final self-reference / cycle terminus as a real
            // projected target. Only omit when a revisit would continue
            // traversal (more hops remain) — Terra M22.C.
            if is_last_hop {
                return Ok(Some(next_id));
            }
            return Ok(None);
        }
        current_id = next_id;
    }

    Ok(Some(current_id))
}

/// Parses an `OBJECTS` field path into 1–3 hop field names.
///
/// When the first segment is **not** an instance field on the source object,
/// it is treated as a MAT-style alias prefix (`n` in `n.parent`) and stripped.
/// When the first segment *is* a field on the source object, every segment is a
/// hop — so unprefixed `parent.link.target.extra` counts as four hops and is
/// rejected rather than silently alias-stripping into a three-hop path.
fn parse_objects_field_hops<'a>(
    path: &'a str,
    graph: &impl Snapshot,
    object_id: ObjectId,
) -> Result<Vec<&'a str>, QueryError> {
    let segments: Vec<&str> = path
        .split('.')
        .filter(|segment| !segment.is_empty())
        .collect();

    if segments.is_empty() {
        return Err(QueryError::Unsupported(
            "OBJECTS requires a non-empty instance field expression".into(),
        ));
    }

    let hops = if segments.len() == 1 {
        vec![segments[0]]
    } else if source_has_instance_field(graph, object_id, segments[0]) {
        segments
    } else {
        segments[1..].to_vec()
    };

    if hops.is_empty() {
        return Err(QueryError::Unsupported(
            "OBJECTS requires at least one field hop after an alias prefix".into(),
        ));
    }

    if hops.len() > MAX_OBJECTS_FIELD_HOPS {
        return Err(QueryError::Unsupported(format!(
            "multi-hop OBJECTS exceeds limit of {MAX_OBJECTS_FIELD_HOPS} field hops: '{path}'"
        )));
    }

    Ok(hops)
}

fn source_has_instance_field(graph: &impl Snapshot, object_id: ObjectId, field_name: &str) -> bool {
    graph.object(object_id).is_some_and(|object| {
        lookup_instance_field_type(graph, object.class_id(), field_name).is_some()
    })
}

fn resolve_objects_single_hop(
    graph: &impl Snapshot,
    object_id: ObjectId,
    field_name: &str,
) -> Result<Option<ObjectId>, QueryError> {
    let Some(object) = graph.object(object_id) else {
        return Ok(None);
    };
    let class_name = graph.class_name(object.class_id()).unwrap_or("<unknown>");

    let Some(field_type) = lookup_instance_field_type(graph, object.class_id(), field_name) else {
        return Err(QueryError::Unsupported(format!(
            "OBJECTS field '{field_name}' does not exist on class '{class_name}'"
        )));
    };

    if field_type != field_types::OBJECT {
        return Err(QueryError::Unsupported(format!(
            "OBJECTS field '{field_name}' on class '{class_name}' is not an object-reference field"
        )));
    }

    match graph.field(object, field_name) {
        Some(FieldValue::ObjectRef(Some(target_id))) if graph.object(target_id).is_some() => {
            Ok(Some(target_id))
        }
        Some(FieldValue::ObjectRef(Some(_))) | Some(FieldValue::ObjectRef(None)) => Ok(None),
        Some(_) => Err(QueryError::Unsupported(format!(
            "OBJECTS field '{field_name}' on class '{class_name}' is not an object-reference field"
        ))),
        None => Err(QueryError::Unsupported(format!(
            "OBJECTS field '{field_name}' could not be read from class '{class_name}'"
        ))),
    }
}

fn lookup_instance_field_type(
    graph: &impl Snapshot,
    class_id: ObjectId,
    field_name: &str,
) -> Option<u8> {
    fn collect_class_ids(graph: &impl Snapshot, class_id: ObjectId, class_ids: &mut Vec<ObjectId>) {
        if class_id == 0 {
            return;
        }

        let Some(class_info) = graph.class(class_id) else {
            return;
        };

        collect_class_ids(graph, class_info.super_class_id, class_ids);
        class_ids.push(class_id);
    }

    let mut class_ids = Vec::new();
    collect_class_ids(graph, class_id, &mut class_ids);

    class_ids.into_iter().find_map(|candidate| {
        graph.class(candidate).and_then(|class_info| {
            class_info
                .instance_fields
                .iter()
                .find(|descriptor| descriptor.name.as_deref() == Some(field_name))
                .map(|descriptor| descriptor.field_type)
        })
    })
}

/// Resolves an `outbounds(id)` / `inbounds(id)` / `dominators(id)` `FROM`
/// source to its candidate object-id set (M15 Slice 15.C).
///
/// `outbounds`/`inbounds` are [`Snapshot::outbounds`] and
/// [`Snapshot::inbounds`] -- both return an empty `Vec` for an
/// unknown/nonexistent object id (no new "not found" error path), which
/// keeps this consistent with how a `FROM <class-pattern>` matching zero
/// classes already produces an empty-but-valid `QueryResult` rather than a
/// structured error.
///
/// `dominators` requires a deep-mode `DominatorTree`; `validate_supported_query`
/// already rejects the query before this is reached in overview mode, so the
/// `None` arm here is a defensive fallback, never hit in practice.
fn resolve_traversal_candidates(
    traversal: TraversalFunction,
    graph: &impl Snapshot,
    derived: &Derived,
) -> Result<Vec<ObjectId>, QueryError> {
    match traversal {
        TraversalFunction::Outbounds(id) => Ok(graph.outbounds(id)),
        TraversalFunction::Inbounds(id) => Ok(graph.inbounds(id)),
        TraversalFunction::Dominators(id) => match derived.dominator {
            Some(dom) => Ok(resolve_dominator_chain(dom, id, DOMINATOR_CHAIN_MAX_DEPTH)),
            None => Err(QueryError::feature_unavailable_in_overview_mode(
                "dominators(...)",
                DOMINATORS_OVERVIEW_HINT,
            )),
        },
    }
}

/// Walks `DominatorTree::immediate_dominator` repeatedly starting from
/// `object_id`'s own immediate dominator (not including `object_id` itself),
/// up to `max_depth` entries. Stops early when an object has no immediate
/// dominator, when the walk reaches the virtual super-root, or when a cycle
/// is detected (a previously-visited id would be revisited) -- same
/// bounded-walk-with-cycle-guard shape as M13's `resolve_loader_chain`.
fn resolve_dominator_chain(
    dominator: &DominatorTree,
    object_id: ObjectId,
    max_depth: usize,
) -> Vec<ObjectId> {
    let mut chain = Vec::new();
    let mut visited: HashSet<ObjectId> = HashSet::new();
    visited.insert(object_id);

    let mut current = object_id;
    while chain.len() < max_depth {
        let Some(next) = dominator.immediate_dominator(current) else {
            break;
        };
        if next == VIRTUAL_ROOT_ID {
            break;
        }
        if !visited.insert(next) {
            // Cycle detected -- cannot happen by construction (the
            // dominator tree is a tree), but terminate defensively rather
            // than trust that invariant blindly.
            break;
        }
        chain.push(next);
        current = next;
    }

    chain
}

/// Resolves one or more class-name patterns to a deduplicated object-id set.
/// Each pattern uses the same `matches_class_pattern` path as a standalone
/// single-class `FROM`; when multiple patterns match the same object, it
/// appears once (M22 Slice 22.B).
fn resolve_class_pattern_candidates(
    graph: &impl Snapshot,
    derived: &Derived,
    query: &Query,
    patterns: &[ClassPattern],
    regexes: &[Option<Regex>],
) -> Result<Vec<ObjectId>, QueryError> {
    // Whether a class matches is worked out once for each class, not once for
    // each of its objects.
    let mut matching: HashMap<ClassId, bool> = HashMap::new();
    let mut ids = Vec::new();

    let count = graph.object_count();
    let mut progress = Progress::new(OperationPhase::Analyzing, "objects", count);
    let mut matches = |class_id| {
        *matching.entry(class_id).or_insert_with(|| {
            patterns.iter().any(|pattern| {
                matches_class_pattern(graph, class_id, pattern, query.from.instanceof)
            })
        })
    };
    if query.filter.is_none() {
        // Only the class of each object is read, not the whole object.
        let all = graph.object_ids();
        for (number, &id) in until_stopped(all.0.iter().enumerate()) {
            progress.step();
            if matches(graph.class_of(number as u32)) {
                ids.push(id);
            }
        }
    } else {
        for object in until_stopped(graph.objects()) {
            progress.step();
            if matches(object.class_id()) && matches_filter(query, graph, derived, object, regexes)?
            {
                ids.push(object.id());
            }
        }
    }
    progress.finish();

    Ok(ids)
}

fn matches_class_pattern(
    graph: &impl Snapshot,
    class_id: u64,
    pattern: &ClassPattern,
    include_superclasses: bool,
) -> bool {
    let mut current = Some(class_id);
    while let Some(candidate) = current {
        if class_name_matches(graph, candidate, pattern) {
            return true;
        }

        if !include_superclasses {
            break;
        }

        current = graph.class(candidate).and_then(|class_info| {
            (class_info.super_class_id != 0).then_some(class_info.super_class_id)
        });
    }

    false
}

fn class_name_matches(graph: &impl Snapshot, class_id: u64, pattern: &ClassPattern) -> bool {
    let Some(class_name) = graph.class_name(class_id) else {
        return false;
    };

    match pattern {
        ClassPattern::Exact(expected) => class_name == expected,
        ClassPattern::Glob(glob) => glob_match(glob, class_name),
        // `resolve_matched_ids_at_depth` resolves `ClassPattern::Traversal`
        // and `ClassPattern::Subquery` sources directly (via
        // `resolve_traversal_candidates` / `resolve_subquery_candidates`)
        // before this function is ever reached, and
        // `matches_instanceof_condition` never constructs either variant.
        // Kept for match exhaustiveness; neither is a valid class-name
        // pattern to match against, so these arms always return `false`.
        ClassPattern::Traversal(_) => false,
        ClassPattern::Subquery(_) => false,
        ClassPattern::Multi(_) => false,
    }
}

/// Each `*` stands for any text, also none.
fn glob_match(pattern: &str, value: &str) -> bool {
    let Some((prefix, rest)) = pattern.split_once('*') else {
        return pattern == value;
    };
    let (middle, suffix) = rest.rsplit_once('*').unwrap_or(("", rest));
    let Some(mut value) = value
        .strip_prefix(prefix)
        .and_then(|value| value.strip_suffix(suffix))
    else {
        return false;
    };
    // Taking the first place where a part occurs leaves the most for the next one.
    middle.split('*').all(|part| {
        let found = value.find(part);
        if let Some(at) = found {
            value = &value[at + part.len()..];
        }
        found.is_some()
    })
}

/// Compiles every `=~` regex pattern in `filter.conditions` once, up front,
/// returning a `Vec` parallel to `filter.conditions` (`None` for
/// non-regex conditions). Called exactly once per `execute_query` call --
/// deliberately *not* once per candidate object -- so a WHERE clause with a
/// regex predicate does not pay recompilation cost per object on large
/// heaps (M15 Slice 15.D). A non-string value or a pattern that fails to
/// compile is a structured `QueryError`, never a panic; this is also the
/// defense-in-depth check for a `Query` assembled directly (bypassing the
/// parser's own eager validation), e.g. via the MCP surface.
fn compile_regex_conditions(filter: &WhereClause) -> Result<Vec<Option<Regex>>, QueryError> {
    filter
        .conditions
        .iter()
        .map(|condition| {
            if condition.op != ComparisonOp::RegexMatch {
                return Ok(None);
            }
            let Value::Str(pattern) = &condition.value else {
                return Err(QueryError::Unsupported(
                    "=~ requires a string regex pattern".into(),
                ));
            };
            Regex::new(pattern).map(Some).map_err(|err| {
                QueryError::Unsupported(format!("invalid regex pattern '{pattern}': {err}"))
            })
        })
        .collect()
}

fn matches_filter(
    query: &Query,
    graph: &impl Snapshot,
    derived: &Derived,
    object: Object<'_>,
    regexes: &[Option<Regex>],
) -> Result<bool, QueryError> {
    let Some(filter) = &query.filter else {
        return Ok(true);
    };

    let mut result = evaluate_condition(
        &filter.conditions[0],
        graph,
        derived,
        object,
        regexes.first().and_then(Option::as_ref),
    )?;
    for (idx, op) in filter.operators.iter().enumerate() {
        let next = evaluate_condition(
            &filter.conditions[idx + 1],
            graph,
            derived,
            object,
            regexes.get(idx + 1).and_then(Option::as_ref),
        )?;
        result = match op {
            super::types::LogicalOp::And => result && next,
            super::types::LogicalOp::Or => result || next,
        };
    }
    Ok(result)
}

fn evaluate_condition(
    condition: &super::types::Condition,
    graph: &impl Snapshot,
    derived: &Derived,
    object: Object<'_>,
    regex: Option<&Regex>,
) -> Result<bool, QueryError> {
    let object_id = object.id();
    if condition.op == ComparisonOp::InstanceOf {
        return Ok(matches_instanceof_condition(
            &condition.field,
            &condition.value,
            graph,
            object_id,
        ));
    }

    if matches!(condition.op, ComparisonOp::IsNull | ComparisonOp::IsNotNull) {
        return evaluate_null_condition(&condition.field, condition.op, graph, derived, object_id);
    }

    let left = resolve_field_value(&condition.field, graph, derived, object);
    Ok(compare_values(left, condition.op, &condition.value, regex))
}

fn resolve_field_value(
    field: &FieldRef,
    graph: &impl Snapshot,
    derived: &Derived,
    object: Object<'_>,
) -> CellValue {
    let object_id = object.id();

    match field {
        FieldRef::BuiltIn(BuiltInField::ObjectId) => CellValue::Id(object_id),
        FieldRef::BuiltIn(BuiltInField::ClassName) => CellValue::Str(
            graph
                .class_name(object.class_id())
                .unwrap_or("<unknown>")
                .to_string(),
        ),
        FieldRef::BuiltIn(BuiltInField::ShallowSize) => {
            CellValue::Int(object.shallow_size() as i64)
        }
        FieldRef::BuiltIn(BuiltInField::RetainedSize) => {
            let retained = derived
                .dominator
                .map(|dom| dom.retained_size(object_id))
                .unwrap_or(0);
            CellValue::Int(retained as i64)
        }
        FieldRef::BuiltIn(BuiltInField::ObjectAddress) => {
            CellValue::Str(format!("0x{object_id:08X}"))
        }
        FieldRef::BuiltIn(BuiltInField::ToString) => synth_to_string(graph, object_id),
        FieldRef::BuiltIn(BuiltInField::GcRootPath) => {
            resolve_gc_root_path_value(graph, derived, object_id, None).0
        }
        FieldRef::InstanceField(name) => resolve_instance_field_value(object, name, graph),
    }
}

fn resolve_gc_root_path_value(
    graph: &impl Snapshot,
    derived: &Derived,
    object_id: ObjectId,
    end_objects: Option<usize>,
) -> (CellValue, bool) {
    let paths = derived.gc_root_paths(graph);
    let Some(path) = paths.shortest_gc_root_path(object_id, usize::MAX) else {
        return (CellValue::Null, false);
    };

    let length = path.frames.len();
    let cut = end_objects.filter(|ends| length > 2 * ends);
    let name = |frame_id: &ObjectId| gc_root_path_class_name(graph, *frame_id);
    let mut frames = vec![format!("GcRoot/{:?}", path.root_kind)];
    match cut {
        Some(ends) => {
            frames.extend(path.frames[..ends].iter().map(name));
            frames.push(format!(
                "[{} of {length} objects omitted]",
                length - 2 * ends
            ));
            frames.extend(path.frames[length - ends..].iter().map(name));
        }
        None => frames.extend(path.frames.iter().map(name)),
    }

    (CellValue::Str(frames.join(" -> ")), cut.is_some())
}

fn gc_root_path_class_name(graph: &impl Snapshot, object_id: ObjectId) -> String {
    let Some(object) = graph.object(object_id) else {
        return format!("<unknown object id={object_id}>");
    };

    graph
        .class_name(object.class_id())
        .unwrap_or("<unknown>")
        .to_string()
}

fn resolve_instance_field_value(
    object: Object<'_>,
    field_name: &str,
    graph: &impl Snapshot,
) -> CellValue {
    let Some(value) = graph.field(object, field_name) else {
        return CellValue::Null;
    };

    match value {
        FieldValue::Boolean(value) => CellValue::Bool(value),
        FieldValue::Byte(value) => CellValue::Int(i64::from(value)),
        FieldValue::Short(value) => CellValue::Int(i64::from(value)),
        FieldValue::Int(value) => CellValue::Int(i64::from(value)),
        FieldValue::Long(value) => CellValue::Int(value),
        FieldValue::Char(value) => std::char::from_u32(u32::from(value))
            .map(|ch| CellValue::Str(ch.to_string()))
            .unwrap_or(CellValue::Null),
        FieldValue::Float(value) => CellValue::Str(value.to_string()),
        FieldValue::Double(value) => CellValue::Str(value.to_string()),
        FieldValue::ObjectRef(Some(reference)) => extract_string_value(graph, reference)
            .map(CellValue::Str)
            .unwrap_or(CellValue::Id(reference)),
        FieldValue::ObjectRef(None) => CellValue::Null,
    }
}

fn evaluate_null_condition(
    field: &FieldRef,
    op: ComparisonOp,
    graph: &impl Snapshot,
    derived: &Derived,
    object_id: ObjectId,
) -> Result<bool, QueryError> {
    let matches_null = match field {
        // Whether there is a path, without writing it out.
        FieldRef::BuiltIn(BuiltInField::GcRootPath) => {
            !derived.gc_root_paths(graph).is_reached(object_id)
        }
        FieldRef::BuiltIn(_) => graph.object(object_id).is_none_or(|object| {
            matches!(
                resolve_field_value(field, graph, derived, object),
                CellValue::Null
            )
        }),
        FieldRef::InstanceField(field_name) => {
            let Some(object) = graph.object(object_id) else {
                return Ok(false);
            };

            let class_name = graph.class_name(object.class_id()).unwrap_or("<unknown>");
            let operator = if op == ComparisonOp::IsNotNull {
                "IS NOT NULL"
            } else {
                "IS NULL"
            };

            let Some(field_type) = lookup_instance_field_type(graph, object.class_id(), field_name)
            else {
                return Err(QueryError::Unsupported(format!(
                    "{operator} field '{field_name}' does not exist on class '{class_name}'"
                )));
            };

            if field_type != field_types::OBJECT {
                return Err(QueryError::Unsupported(format!(
                    "{operator} not applicable to primitive field '{field_name}' on class '{class_name}'"
                )));
            }

            match graph.field(object, field_name) {
                Some(FieldValue::ObjectRef(None)) => true,
                Some(FieldValue::ObjectRef(Some(_))) => false,
                Some(_) => {
                    return Err(QueryError::Unsupported(format!(
                        "{operator} not applicable to primitive field '{field_name}' on class '{class_name}'"
                    )));
                }
                None => {
                    return Err(QueryError::Unsupported(format!(
                        "{operator} field '{field_name}' could not be read from class '{class_name}'"
                    )));
                }
            }
        }
    };

    Ok(if op == ComparisonOp::IsNotNull {
        !matches_null
    } else {
        matches_null
    })
}

fn matches_instanceof_condition(
    field: &FieldRef,
    value: &Value,
    graph: &impl Snapshot,
    object_id: ObjectId,
) -> bool {
    let Value::Str(expected_class) = value else {
        return false;
    };

    let Some(target_id) = resolve_reference_target(field, graph, object_id) else {
        return false;
    };

    let Some(target_object) = graph.object(target_id) else {
        return false;
    };

    let pattern = if expected_class.contains('*') {
        ClassPattern::Glob(expected_class.clone())
    } else {
        ClassPattern::Exact(expected_class.clone())
    };

    matches_class_pattern(graph, target_object.class_id(), &pattern, true)
}

fn resolve_reference_target(
    field: &FieldRef,
    graph: &impl Snapshot,
    object_id: ObjectId,
) -> Option<ObjectId> {
    let object = graph.object(object_id)?;
    match field {
        FieldRef::BuiltIn(_) => None,
        FieldRef::InstanceField(name) => match graph.field(object, name)? {
            FieldValue::ObjectRef(Some(reference)) => Some(reference),
            _ => None,
        },
    }
}

fn compare_values(left: CellValue, op: ComparisonOp, right: &Value, regex: Option<&Regex>) -> bool {
    match (left, right) {
        (CellValue::Int(left), Value::Int(right)) => match op {
            ComparisonOp::Eq => left == *right,
            ComparisonOp::Ne => left != *right,
            ComparisonOp::Gt => left > *right,
            ComparisonOp::Lt => left < *right,
            ComparisonOp::Ge => left >= *right,
            ComparisonOp::Le => left <= *right,
            _ => false,
        },
        (CellValue::Str(left), Value::Str(right)) => match op {
            ComparisonOp::Eq => left == *right,
            ComparisonOp::Ne => left != *right,
            ComparisonOp::Like => like_match(right, &left),
            ComparisonOp::Contains => left.contains(right),
            ComparisonOp::RegexMatch => regex.is_some_and(|regex| regex.is_match(&left)),
            _ => false,
        },
        (CellValue::Bool(left), Value::Bool(right)) => match op {
            ComparisonOp::Eq => left == *right,
            ComparisonOp::Ne => left != *right,
            _ => false,
        },
        (CellValue::Null, Value::Null) => matches!(op, ComparisonOp::Eq),
        (CellValue::Id(_), Value::Null) | (CellValue::Str(_), Value::Null) => {
            matches!(op, ComparisonOp::Ne)
        }
        (CellValue::Id(left), Value::Int(right)) => match op {
            ComparisonOp::Eq => left == *right as u64,
            ComparisonOp::Ne => left != *right as u64,
            ComparisonOp::Gt => left > *right as u64,
            ComparisonOp::Lt => left < *right as u64,
            ComparisonOp::Ge => left >= *right as u64,
            ComparisonOp::Le => left <= *right as u64,
            _ => false,
        },
        _ => false,
    }
}

fn like_match(pattern: &str, value: &str) -> bool {
    let mut regex_pattern = String::from("(?s)^");
    for ch in pattern.chars() {
        match ch {
            '%' => regex_pattern.push_str(".*"),
            '_' => regex_pattern.push('.'),
            _ => regex_pattern.push_str(&regex::escape(&ch.to_string())),
        }
    }
    regex_pattern.push('$');

    Regex::new(&regex_pattern)
        .map(|regex| regex.is_match(value))
        .unwrap_or(false)
}

fn project_row(
    fields: &[FieldRef],
    graph: &impl Snapshot,
    derived: &Derived,
    object_id: ObjectId,
) -> (Vec<CellValue>, bool) {
    let Some(object) = graph.object(object_id) else {
        return (vec![CellValue::Null; fields.len()], false);
    };

    let mut cut = false;
    let row = fields
        .iter()
        .map(|field| match field {
            FieldRef::BuiltIn(BuiltInField::GcRootPath) => {
                let ends = (!derived.full_paths).then_some(PATH_END_OBJECTS);
                let (value, shortened) =
                    resolve_gc_root_path_value(graph, derived, object_id, ends);
                cut |= shortened;
                value
            }
            _ => resolve_field_value(field, graph, derived, object),
        })
        .collect();
    (row, cut)
}

#[cfg(test)]
mod tests {
    use super::glob_match;

    #[test]
    fn a_star_in_a_class_pattern_is_any_text_in_any_place() {
        for (pattern, value, fits) in [
            ("a.*", "a.B", true),
            ("*.B", "a.B", true),
            ("a.*B", "a.B", true),
            ("*String*", "java.lang.StringBuilder", true),
            ("*String*", "java.lang.Object", false),
            ("*a*b*c", "xaybzc", true),
            ("*a*b*c", "xbyazc", false),
            ("**", "a", true),
            ("*", "", true),
            // The two ends do not share a letter.
            ("ab*ba", "aba", false),
            ("a*b*b", "ab", false),
            (
                "*\u{f6}*\u{1D518}*",
                "Gr\u{f6}\u{df}e\u{1D518}\u{3a9}",
                true,
            ),
        ] {
            assert_eq!(glob_match(pattern, value), fits, "{pattern} on {value}");
        }
    }
}

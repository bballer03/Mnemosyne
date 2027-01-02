# API Reference

Mnemosyne exposes a line-delimited JSON protocol over stdio through `mnemosyne-cli serve`.

This file documents the live wire contract implemented in `core/src/mcp/server.rs`. It is intentionally narrower than JSON-RPC 2.0:

- requests are single-line JSON objects written to stdin
- responses are single-line JSON objects written to stdout
- there is no `jsonrpc` field
- there is no `data` envelope inside `result`
- failures preserve the plain-string `error` field and now also attach machine-readable `error_details`

## Transport

Start the server:

```bash
mnemosyne-cli serve
```

Send one JSON object per line:

```json
{"id":1,"method":"parse_heap","params":{"path":"heap.hprof"}}
```

Successful responses:

```json
{
  "id": 1,
  "success": true,
  "result": {},
  "error": null
}
```

Failed responses:

```json
{
  "id": 1,
  "success": false,
  "result": null,
  "error": "Invalid input: unsupported MCP method: nope",
  "error_details": {
    "code": "invalid_input",
    "message": "Invalid input: unsupported MCP method: nope",
    "details": {
      "detail": "unsupported MCP method: nope"
    }
  }
}
```

### Progress And Cancel

Requests are answered one at a time, in the order sent.

For progress, give a `progressToken` in `params._meta`:

```json
{"id":2,"method":"run_histogram","params":{"heap_path":"heap.hprof","_meta":{"progressToken":"a"}}}
```

Before the response, the server then writes `notifications/progress` lines:

```json
{"method":"notifications/progress","params":{"progressToken":"a","progress":3,"phase":"parsing","completed":1048576,"total":8388608,"unit":"bytes","indeterminate":false,"elapsedMs":12}}
```

`progress` numbers the notifications and only rises. `completed` and `total` are
those of the stage named by `phase`, and start again with each stage. After the
parse, `analyzing` counts objects, or analysis sections or diff stages (`steps`),
and `rendering` counts result rows. Not every stage of every method reports
progress.

To cancel a request that is running or waiting, name its `id`:

```json
{"method":"notifications/cancelled","params":{"requestId":2}}
```

The notification gets no response. The cancelled request answers with
`error_details.code` = `operation_cancelled` and no result. Parsing, the
dominator tree, `query_heap` and the `run_*` queries stop within about a second;
other long work finishes its current step first, and its result is dropped.

## Method List

The current server supports these methods:

- `list_tools`
- `parse_heap`
- `detect_leaks`
- `analyze_heap`
- `query_heap`
- `run_heap_dump_overview`, `run_biggest_objects`, `run_histogram`, `run_list_objects`, `run_show_retained_set`, `run_customized_retained_set`, `run_dominator_tree`, `run_top_consumers`, `run_find_leaks`, `run_reference_leak`, `run_component_report`, `run_component_report_top`, `run_big_drops_in_dominator_tree`
- `html_report`
- `map_to_code`
- `find_gc_path`
- `create_ai_session`
- `resume_ai_session`
- `get_ai_session`
- `close_ai_session`
- `chat_session`
- `explain_leak`
- `propose_fix`

There is currently no `apply_fix` handler.

`list_tools` is the discovery surface for machine-readable tool descriptions and parameter metadata.

## Common Types

These serialized values show up in multiple responses.

### Error Details

Failures include:

- `error`: a backward-compatible string summary
- `error_details.code`: a stable machine-readable code such as `invalid_input` or `config_error`
- `error_details.message`: the same human-readable message carried in `error`
- `error_details.details`: optional structured context such as `path`, `detail`, `phase`, or `suggestion`

### Provenance Marker

Fallback, synthetic, partial, and placeholder output is labeled explicitly:

```json
{
  "kind": "SYNTHETIC",
  "detail": "Fix suggestions are generated heuristically from leak summaries."
}
```

`kind` is one of:

- `SYNTHETIC`
- `PARTIAL`
- `FALLBACK`
- `PLACEHOLDER`

### Leak Severity

Serialized as uppercase enum names:

- `LOW`
- `MEDIUM`
- `HIGH`
- `CRITICAL`

### Leak Kind

Serialized as uppercase enum names:

- `UNKNOWN`
- `CACHE`
- `COROUTINE`
- `THREAD`
- `HTTP_RESPONSE`
- `CLASS_LOADER`
- `COLLECTION`
- `LISTENER`

### Histogram Grouping

`analyze_heap` accepts `histogram_group_by` as:

- `class`
- `package`
- `class_loader`

## `list_tools`

Return the live MCP tool catalog with descriptions and parameter metadata.

### Request

```json
{
  "id": 0,
  "method": "list_tools",
  "params": {}
}
```

### Result Shape

`result` contains a `tools` array:

```json
{
  "tools": [
    {
      "name": "analyze_heap",
      "description": "Run the full analysis pipeline and return the serialized analysis response.",
      "params": [
        {
          "name": "heap_path",
          "type": "string",
          "required": true,
          "description": "Path to the heap dump."
        },
        {
          "name": "mode",
          "type": "string",
          "required": false,
          "default": "auto",
          "enum": ["auto", "deep", "overview"],
          "description": "Analysis mode. `auto` resolves by file size, `deep` builds the full object graph, and `overview` streams the heap without building the object graph and reports approximate shallow sizes only."
        }
      ]
    }
  ]
}
```

`list_tools` is also where clients discover that `parse_heap` and `analyze_heap` advertise overview mode as partial, graph-free data.

## `parse_heap`

Parse an HPROF file and return a lightweight heap summary.

### Request

```json
{
  "id": 1,
  "method": "parse_heap",
  "params": {
    "path": "heap.hprof",
    "mode": "overview",
    "include_strings": false,
    "max_objects": 500000
  }
}
```

### Params

- `path` string, required
- `mode` string, optional, `auto|deep|overview`, defaults to `auto`
- `include_strings` boolean, optional, currently accepted but not surfaced in the summary
- `max_objects` number, optional, defaults to config `parser.max_objects`

`auto` resolves by file size. The default cutoff is 4 GiB and can be overridden by setting `MNEMOSYNE_OVERVIEW_AUTO_THRESHOLD` (bytes) in the MCP server environment.

### Result Shape

`total_objects` and `total_size_bytes` (the used heap) are always `null` here: both need the object graph, which `parse_heap` does not build. Use `analyze_heap` for them. `file_size_bytes` is the size of the dump file.

When mode resolves to `deep` (or `auto` on a small dump), `result` is a serialized `HeapSummary` and omits a `mode` field for backward compatibility:

```json
{
  "heap_path": "heap.hprof",
  "total_objects": null,
  "total_size_bytes": null,
  "file_size_bytes": 2576980377,
  "classes": [
    {
      "name": "INSTANCE_DUMP",
      "instances": 345678,
      "total_size_bytes": 441450000,
      "percentage": 50.1
    }
  ],
  "generated_at": "2026-04-12T10:00:00Z",
  "header": {
    "format": "JAVA PROFILE 1.0.2",
    "identifier_size": 8,
    "timestamp_millis": 1709836800000
  },
  "total_records": 5678901,
  "record_stats": [
    {
      "tag": 28,
      "name": "HEAP_DUMP_SEGMENT",
      "count": 12,
      "bytes": 882376704
    }
  ]
}
```

When mode resolves to `overview`, `result` is a serialized `OverviewSummary` plus a top-level discriminator:

```json
{
  "mode": "overview",
  "heap_path": "heap.hprof",
  "total_bytes_processed": 2576980377,
  "total_record_count": 5678901,
  "class_stats": {
    "entries": [
      {
        "class_id": 8192,
        "class_name": "com.example.UserSessionCache",
        "instance_count": 125432,
        "approx_shallow_bytes": 536870912
      }
    ],
    "truncated": false
  },
  "top_instances": [
    {
      "object_id": 4096,
      "class_id": 8192,
      "class_name": "com.example.UserSessionCache",
      "approx_retained_bytes": 65536
    }
  ],
  "gc_root_counts": {
    "ThreadObject": 12,
    "StickyClass": 104
  },
  "thread_frames": [],
  "truncated": false,
  "options": {
    "top_n_classes": 50,
    "top_n_instances": 25,
    "max_class_table_size": 200000,
    "max_thread_frames": 1024
  }
}
```

Honesty contract for overview mode:

- it is streaming and builds no object graph
- `approx_shallow_bytes` is approximate shallow data, not retained size
- despite the legacy field name, `top_instances[].approx_retained_bytes` is also a shallow-only proxy from a single HPROF subrecord, not a true retained-size calculation

## `detect_leaks`

Run leak detection against a heap path using the configured analysis defaults plus request overrides.

### Request

```json
{
  "id": 2,
  "method": "detect_leaks",
  "params": {
    "heap_path": "heap.hprof",
    "package": "com.example",
    "min_severity": "HIGH",
    "leak_types": ["CACHE", "THREAD"]
  }
}
```

### Params

- `heap_path` string, required
- `keep_unreachable` boolean, optional, defaults to `false`; keeps the objects no GC root leads to
- `package` string, optional, single package filter for this MCP method
- `min_severity` string, optional
- `leak_types` string array, optional

### Result Shape

`result` is a JSON array of `LeakInsight` objects:

```json
[
  {
    "id": "leak-usersession-1",
    "class_name": "com.example.UserSessionCache",
    "leak_kind": "CACHE",
    "severity": "HIGH",
    "retained_size_bytes": 536870912,
    "shallow_size_bytes": 4096,
    "suspect_score": 0.87,
    "instances": 125432,
    "description": "Cache growing unbounded, cleanup thread blocked",
    "provenance": []
  }
]
```

## `analyze_heap`

Run the full analysis pipeline and return the serialized `AnalyzeResponse`.

### Request

```json
{
  "id": 3,
  "method": "analyze_heap",
  "params": {
    "heap_path": "heap.hprof",
    "mode": "auto",
    "min_severity": "MEDIUM",
    "packages": ["com.example"],
    "leak_types": ["CACHE"],
    "histogram_group_by": "package",
    "enable_ai": true,
    "enable_classloaders": true,
    "enable_threads": true,
    "enable_strings": true,
    "enable_collections": true,
    "enable_top_instances": true,
    "top_n": 10,
    "min_collection_capacity": 32,
    "min_duplicate_count": 3
  }
}
```

### Params

- `heap_path` string, required
- `keep_unreachable` boolean, optional, defaults to `false`; keeps the objects no GC root leads to. Not allowed with `snapshot`
- `mode` string, optional, `auto|deep|overview`, defaults to `auto`
- `min_severity` string, optional
- `packages` string array, optional
- `leak_types` string array, optional
- `histogram_group_by` string, optional, defaults to `class`
- `enable_ai` boolean, optional
- `enable_classloaders` boolean, optional
- `enable_threads` boolean, optional
- `enable_strings` boolean, optional
- `enable_collections` boolean, optional
- `enable_top_instances` boolean, optional
- `top_n` number, optional; at most 100000. No list in the answer is longer, whatever a count or threshold asks for; `provenance` says when one is cut, and the totals still count everything
- `min_collection_capacity` number, optional
- `min_duplicate_count` number, optional

### Result Shape

When mode resolves to `deep` (or `auto` on a small dump), `result` is a serialized `AnalyzeResponse` object with optional sections omitted when not requested or not available:

```json
{
  "summary": {
    "heap_path": "heap.hprof",
    "total_objects": 1234567,
    "total_size_bytes": 2576980377,
    "classes": [],
    "generated_at": "2026-04-12T10:00:00Z",
    "header": {
      "format": "JAVA PROFILE 1.0.2",
      "identifier_size": 8,
      "timestamp_millis": 1709836800000
    },
    "total_records": 5678901,
    "record_stats": []
  },
  "leaks": [],
  "recommendations": [],
  "elapsed": {
    "secs": 1,
    "nanos": 500000000
  },
  "graph": {
    "node_count": 1200000,
    "edge_count": 4300000,
    "dominators": []
  },
  "ai": {
    "summary": "Top leak is retaining a large share of the heap.",
    "recommendations": [
      "Review cleanup and ownership boundaries."
    ],
    "wire": {
      "format": "Toon",
      "prompt": "...",
      "response": "..."
    }
  },
  "histogram": {
    "group_by": "package",
    "entries": [],
    "total_instances": 1200000,
    "total_shallow_size": 900000000
  },
  "unreachable": {
    "total_count": 42,
    "total_shallow_size": 8192,
    "by_class": []
  },
  "provenance": []
}
```

Notes:

- the field name is `unreachable`, not `unreachable_objects`
- unreachable objects are removed from every other section; `analyze_heap` with `keep_unreachable: true` keeps them (not allowed with `snapshot`)
- `ai` is omitted when AI is disabled or unavailable
- optional report sections are omitted when `None`
- the server serializes the raw Rust structs directly under `result`
- deep-mode responses omit `mode` when it would be `"deep"`, preserving the older JSON shape

When mode resolves to `overview`, the MCP server does **not** serialize `AnalyzeResponse`. It returns the same `OverviewSummary` shape shown under `parse_heap`, plus `"mode": "overview"`. That response is intentionally graph-free and only carries approximate shallow-size triage data.

## `query_heap`

Execute the OQL-style heap query engine over the parsed object graph, including built-in fields, targeted pseudo-attributes (`@retainedSize`, `@toString`, `@gcRootPath`), retained instance-field projection/filtering, `OBJECTS` one-hop projection, and `IS NULL` / `IS NOT NULL`.

### Request

```json
{
  "id": 4,
  "method": "query_heap",
  "params": {
    "heap_path": "heap.hprof",
    "query": "SELECT @objectId, @className FROM \"com.example.BigCache\" LIMIT 25"
  }
}
```

### Params

- `heap_path` string, required
- `query` string, required
- `limit` number, optional, defaults to `100`; the most rows to return. A reply holds at most 100000 rows, whatever `limit` asks for; `truncated` says rows are left out, and the CLI `query` writes them all
- `keep_unreachable` boolean, optional, defaults to `false`; keeps the objects no GC root leads to. Not allowed with `snapshot`
- `snapshot` string, optional

### Result Shape

`result` is a `QueryResult`:

```json
{
  "columns": ["@objectId", "@className"],
  "rows": [
    [
      { "Id": 4096 },
      { "Str": "com.example.BigCache" }
    ]
  ],
  "total_matched": 1,
  "truncated": false
}
```

`total_matched` counts every row the query gives (after its own `LIMIT`), and
`truncated` is `true` when `rows` holds fewer. The desktop console is sent the
first 1000 rows with a `note` that counts the rest. The CLI `query` command
writes every row.

`CellValue` uses serde's externally tagged enum encoding. Common cells look like:

- `{ "Id": 4096 }`
- `{ "Str": "com.example.BigCache" }`
- `{ "Int": 8192 }`
- `"Null"`

### Query Notes

- query text accepts both single-quoted and double-quoted string literals
- supported targeted-expansion operators include `LIKE`, `CONTAINS`, `OBJECTS x.field`, `IS NULL`, and `IS NOT NULL`
- `SELECT @gcRootPath` returns a joined `GcRoot/... -> ... -> target` string, or `Null` when the matched object is unreachable from any GC root
- Long paths keep only their first and last 30 objects and large path results stop taking rows: `total_matched` counts all rows, `truncated` is set, and `paths_cut` counts the shortened rows returned
- when callers reuse the shared query engine without a deep graph, failures use `error_details.code = "feature_unavailable_in_overview_mode"` and populate `error_details.details.feature` plus `error_details.details.hint`
- for the full targeted-expansion semantics and explicit non-scope, see [design/milestone-7-4-oql-targeted-expansion.md](archive/design/milestone-7-4-oql-targeted-expansion.md)

## `run_heap_dump_overview`, `run_biggest_objects`, `run_histogram`, `run_list_objects`, `run_show_retained_set`, `run_customized_retained_set`, `run_dominator_tree`, `run_top_consumers`, `run_find_leaks`, `run_reference_leak`, `run_component_report`, `run_component_report_top`, `run_big_drops_in_dominator_tree`

One tool per named query, the same ones as `mnemosyne run`. `list_tools` gives
each tool's category, columns and parameters.

```json
{ "id": 7, "method": "run_histogram",
  "params": { "heap_path": "heap.hprof", "objects": ["java.lang.String"], "limit": 20 } }
```

Params: `heap_path`; `objects` (class name patterns, addresses `0x…`, OQL
selects ending in `;`; not for `run_dominator_tree`, `run_heap_dump_overview`,
`run_biggest_objects`, `run_find_leaks`, `run_component_report_top` or `run_big_drops_in_dominator_tree`, required for
`run_list_objects`, `run_reference_leak`, `run_component_report`, `run_show_retained_set` and `run_customized_retained_set`); the query's flags as booleans
(`retained` takes the objects' retained set; `f` of
`run_show_retained_set`, a string or list of field names, counts only what hangs
from those fields; `x` of `run_customized_retained_set`, a string or list of
`class:field,field` or `0xaddress:field`, names references that do not count; `min_retained_size` adds that
column to a histogram: the size each row retains at least; `run_top_consumers`
takes one of `by_class`, `by_class_loader` and `by_package`, and `threshold`, a
whole percent, default 1); `row` (list the objects that
row N of the result stands for); `sort` and `filter` (below); `offset`
(default 0) and `limit` (default 100, at most 100000; read more with `offset`); `expand` (trees only, that is `run_dominator_tree`, a grouped histogram and `run_top_consumers` with `by_package`: show the level under a row, one row
number per level, such as `[2, 1]`); `snapshot`; `keep_unreachable`. An unknown
parameter is an error.

The result is `{ "columns": [...], "total_rows": N, "rows": [[...]] }`, with
cells as in `query_heap`. A column is `{ "name", "type", "total" }`: `type` is
`text`, `address`, `count`, `bytes` or `share` (a cell `{"Share": [part,
whole]}`), and `total` says that rows can be added up. `total_rows` counts all
rows. When rows come after the ones returned, `more` holds their number
(`rows`) and the sums of their totalled columns. A tree result also has
`has_children`, one boolean for each returned row. `totals` holds the number of
rows and the sums of the totalled columns over all of them.

`sort` is a column name, with `:asc` or `:desc` if wanted; numbers sort
descending and text ascending, ignoring case. `filter` is a list of
`column=criteria`, at most one per column. For a text column the criteria is a
case-sensitive regular expression found anywhere in the value. For a number
column it is `n`, `>n`, `>=n`, `<n`, `<=n`, `!=n` (or `<>n`), `lo..hi`, `lo..`
or `..hi`, ends included; `!` before it keeps the rows outside, and `U\` does
the same but also drops empty values. A share is a fraction (`>0.05`) or a
percentage (`>5%`). `#0`, `#1`, … may stand for a column name. Sorting and
filtering happen before `offset` and `limit`, and apply to every level of a
tree, so `expand` counts rows as shown. `row` picks from the sorted and
filtered result; the list it opens is in its own order.

`run_histogram` takes at most one of `by_superclass`, `by_class_loader` and
`by_package`, which make the result a tree with the same columns; a group's
name is in the `class` column. By superclass, a class's row counts the objects
of its subclasses too, and the rows under it are its direct subclasses. By class
loader, the loader without an object is `<bootstrap>`. By package, a package's
rows are its packages and classes, and a class without a package is at the top.
`min_retained_size` is not available with them.

`run_find_leaks` lists the leak suspects, largest first: each object at the top
of the dominator tree that retains more than `threshold` percent of the heap (a
whole number from 1 to 100, default 20), and each class whose other top-level
objects together do. `accumulation_point` is where the retained memory piles up;
where there is none it and its sizes are empty. A row stands for the suspect's
objects. On the command line the argument is `-threshold=N` after the query name.

`run_reference_leak` takes references (`objects`, such as
`java.util.WeakHashMap$Entry`; others are skipped) and is a tree. Its first row
counts the references checked and the referents found to be kept alive through
their own reference object. Then come up to five examples, each with a path from
a GC root through the reference to the referent under it, and the shortest paths
from the roots to all such referents, merged by class (by object when there is
one). A reference counts when one of the first 100 shortest paths to its referent
goes through it, not following the `referent` field of the selected references'
classes.

`run_component_report` takes the objects of a component (`objects`, such as
`com\.acme\..*`) and is a tree with one row for each section, its `finding` in
words and its tables under it (`expand`). The component is the objects and what
only they keep alive; an object that others hold only by a soft, weak or phantom
reference or a finalizer still counts. The sections
are its size, its top consumers, its classes, text held by ten or more arrays
(every `char[]`, and the `byte[]` of strings), its soft and weak references with
what only they keep alive and the referents they hold strongly too (a possible
leak, shown as `run_reference_leak` does, with 10 paths tried), and the objects
with a finalizer. The sections on empty and sparse collections and arrays say
`not available`. The retained sizes of references by class are whole, where MAT
shows a lower bound.

`run_component_report_top` is that report for each class loader whose objects at
the top of the dominator tree retain `threshold` percent of the heap or more (a
whole number from 1 to 100, default 1): one row each, with the sections under it.

`run_big_drops_in_dominator_tree` is a tree of the places where a large structure
splits into many small parts: an object that keeps more than 1% of the heap
beyond its largest child in the dominator tree. A row's rows are the drops below
it (`expand`). `dominator` is the first of the object and its dominators whose
name (`X @ 0x1f` or `class X @ 0x1f`, whole) does not match `skip` (default: the
JDK's packages); it is empty, and `dominator_class` `<ROOT>`, if all match.
On the command line the argument is `-skip=PATTERN`.

With `row`, `selection` says what was opened: `objects` (how many), `description`
(such as `instances of java.lang.String`), `query` and `row` it came from, and
`oql`, a select of exactly those objects ending in `;` that `objects` accepts.
`oql` is `null` where the query language has no such select, for example when
two classes of one name have instances. `mnemosyne run --row` prints the same
as `Selection:` and `OQL:` lines.

`mnemosyne run` takes the same as `--sort`, `--filter` (repeated), `--row`,
`--expand 2,1`, `--offset` and `--limit`, all before the query name; without
`--limit` it prints every row. Its last line is the totals.

```bash
mnemosyne run heap.hprof --filter 'objects=>1000' --sort class histogram
mnemosyne run heap.hprof --expand 1 histogram -by_package
```

## `html_report`

The report of `mnemosyne html-report <heap> <report> -o <file>`, returned as
text. The server writes no file.

```json
{ "id": 8, "method": "html_report",
  "params": { "heap_path": "heap.hprof", "report": "suspects" } }
```

Params: `heap_path`; `report` (`suspects`, `overview` or `top_components`);
optional `snapshot` and `keep_unreachable`. Result: `{ "report": ..., "html": ... }`.
The page is self-contained: it runs no script and loads nothing. Long tables say
how many rows they leave out, and a section that has no query yet says "not
available". The CLI's `--json` writes the same data as JSON.

## `map_to_code`

Map a leak identifier to likely source files using lightweight path and symbol heuristics.

### Request

```json
{
  "id": 5,
  "method": "map_to_code",
  "params": {
    "leak_id": "com.example.Cache::deadbeef",
    "class": "com.example.Cache",
    "project_root": "D:/repo",
    "include_git_info": true
  }
}
```

### Params

- `leak_id` string, required
- `class` string, optional
- `project_root` string, required
- `include_git_info` boolean, optional, defaults to `true`

### Result Shape

`result` is a `SourceMapResult`:

```json
{
  "leak_id": "com.example.Cache::deadbeef",
  "locations": [
    {
      "file": "D:/repo/src/main/java/com/example/Cache.java",
      "line": 42,
      "symbol": "public final class Cache {",
      "code_snippet": "class Cache {\n  ...\n}",
      "git": {
        "author": "Example Author",
        "commit": "abc123",
        "date": "2026-04-12 10:00:00 +0000",
        "message": "Add cache cleanup"
      }
    }
  ]
}
```

If no matching source file is found, `locations` is empty.

## `find_gc_path`

Find a path from an object to a GC root.

### Request

```json
{
  "id": 6,
  "method": "find_gc_path",
  "params": {
    "heap_path": "heap.hprof",
    "object_id": "0x1000",
    "max_depth": 8
  }
}
```

### Params

- `heap_path` string, required
- `query` string, required
- `keep_unreachable` boolean, optional, defaults to `false`; keeps the objects no GC root leads to. Not allowed with `snapshot`
- `snapshot` string, optional

### Result Shape

`result` is a `GcPathResult`:

```json
{
  "object_id": "0x0000000000001000",
  "path": [
    {
      "object_id": "0x0000000000000001",
      "class_name": "java.lang.Thread",
      "field": "ROOT",
      "is_root": true
    },
    {
      "object_id": "0x0000000000001000",
      "class_name": "com.example.Cache",
      "field": "entries",
      "is_root": false
    }
  ],
  "path_length": 2,
  "provenance": []
}
```

The path comes from a breadth-first search over the same roots and references as
the dominator tree, with no depth limit unless `max_depth` is given. An unknown
object id, an object with no path, or a dump with no object graph is an error.
A path is never guessed. `field` is absent when the name of a reference is not
known (array elements, static fields, graphs loaded from a snapshot).

## `create_ai_session`

Analyze a heap once and persist an MCP AI follow-up session.

### Request

```json
{
  "id": 7,
  "method": "create_ai_session",
  "params": {
    "heap_path": "heap.hprof",
    "min_severity": "LOW",
    "packages": ["com.example"],
    "leak_types": ["CACHE"]
  }
}
```

### Result Shape

```json
{
  "session_id": "mcp-1712920000000000000",
  "created_at": "1712920000",
  "updated_at": "1712920000",
  "heap_path": "heap.hprof",
  "summary": {},
  "leak_count": 3,
  "top_leaks": ["leak-usersession-1", "leak-cache-2", "leak-thread-3"],
  "focus_leak_id": null
}
```

## `resume_ai_session`

Reload a persisted AI session and return the current bounded history.

### Request

```json
{
  "id": 8,
  "method": "resume_ai_session",
  "params": {
    "session_id": "mcp-1712920000000000000"
  }
}
```

### Result Shape

Same as `create_ai_session`, plus a `history` array of `AiChatTurn` entries.

## `get_ai_session`

Inspect compact metadata for a persisted session without performing AI work.

### Result Shape

```json
{
  "session_id": "mcp-1712920000000000000",
  "created_at": "1712920000",
  "updated_at": "1712920060",
  "heap_path": "heap.hprof",
  "leak_count": 3,
  "focus_leak_id": "leak-usersession-1",
  "history_length": 2
}
```

## `close_ai_session`

Delete a persisted AI session.

### Result Shape

```json
{
  "session_id": "mcp-1712920000000000000",
  "closed": true
}
```

## `chat_session`

Ask a follow-up AI question against a persisted session.

### Request

```json
{
  "id": 9,
  "method": "chat_session",
  "params": {
    "session_id": "mcp-1712920000000000000",
    "question": "What should I fix first?",
    "focus_leak_id": "leak-usersession-1"
  }
}
```

### Result Shape

`result` is the normal `AiInsights` object.

## `explain_leak`

Generate AI insights for the whole heap or a single leak candidate.

### Request

```json
{
  "id": 10,
  "method": "explain_leak",
  "params": {
    "heap_path": "heap.hprof",
    "leak_id": "leak-usersession-1",
    "min_severity": "HIGH"
  }
}
```

Session-backed requests use `session_id` instead of `heap_path`:

```json
{
  "id": 11,
  "method": "explain_leak",
  "params": {
    "session_id": "mcp-1712920000000000000",
    "leak_id": "leak-usersession-1"
  }
}
```

Exactly one of `heap_path` or `session_id` is required. `min_severity` is only valid on the `heap_path` path.

When `session_id` is used and `leak_id` is omitted, Mnemosyne reuses the persisted session's current `conversation.focus_leak_id` when one exists. If no focus has been established yet, the request falls back to whole-session leak context.

### Result Shape

`result` is the raw `AiInsights` object. `model` and `confidence` appear only when a provider wrote the answer; built-in rules call no model:

```json
{
  "summary": "Top leak is retaining a large share of the heap.",
  "recommendations": [
    "Review cleanup and ownership boundaries."
  ],
  "wire": {
    "format": "Toon",
    "prompt": "...",
    "response": "..."
  }
}
```

Notes:

- the `wire.format` enum currently serializes as `Toon`
- `AiInsights`, `AiWireExchange`, and `AiWireFormat::Toon` are stable shared contracts in this branch
- provider-backed AI exists, but consumers should still treat the generated text as advisory

## `propose_fix`

Generate AI-backed fix suggestions for a leak candidate when provider mode and source context are available; otherwise return a template patch for the source file. Without a source file under `project_root`, or without a suspect, `suggestions` is empty and `not_available` says why. Without `leak_id`, `heap_path` requests use the same minimum severity as `analyze`.

### Request

```json
{
  "id": 12,
  "method": "propose_fix",
  "params": {
    "heap_path": "heap.hprof",
    "leak_id": "leak-usersession-1",
    "project_root": "D:/repo",
    "style": "Minimal"
  }
}
```

Session-backed requests use `session_id` instead of `heap_path`:

```json
{
  "id": 13,
  "method": "propose_fix",
  "params": {
    "session_id": "mcp-1712920000000000000",
    "style": "Minimal"
  }
}
```

### Params

- `heap_path` string, required on the direct heap-analysis path
- `session_id` string, required on the session-backed path
- `leak_id` string, optional
- `project_root` string, optional
- `style` string, optional, defaults to `Minimal`

Exactly one of `heap_path` or `session_id` is required.

When `session_id` is used and `leak_id` is omitted, Mnemosyne reuses the persisted session's current `conversation.focus_leak_id` when one exists. If no focus has been established yet, fix generation evaluates the persisted leak set in its existing priority order and returns the first suggestion in the normal `FixResponse` shape.

`style` currently serializes in Rust enum casing:

- `Minimal`
- `Defensive`
- `Comprehensive`

### Result Shape

`result` is a `FixResponse`:

```json
{
  "suggestions": [
    {
      "leak_id": "leak-usersession-1",
      "class_name": "com.example.UserSessionCache",
      "target_file": "D:/repo/src/main/java/com/example/UserSessionCache.java",
      "description": "Add guard clauses so com.example.UserSessionCache releases references when exceeding safe capacity.",
      "diff": "--- a/...\n+++ b/...\n@@\n-// TODO...\n+if (cache.size() > SAFE_CAPACITY) {\n+    cache.clear();\n+}\n",
      "confidence": 0.75,
      "style": "Minimal"
    }
  ],
  "project_root": "D:/repo",
  "provenance": [
    {
      "kind": "SYNTHETIC",
      "detail": "Fix suggestions are generated heuristically from leak summaries."
    },
    {
      "kind": "FALLBACK",
      "detail": "Provider-backed fix generation was unavailable; returned heuristic guidance instead."
    },
    {
      "kind": "PLACEHOLDER",
      "detail": "Static-analysis-backed remediation is not wired yet; this is placeholder guidance."
    }
  ]
}
```

When `project_root` yields a mapped source file plus a small local snippet and provider mode is active, Mnemosyne can return an AI-backed patch suggestion in the same `FixResponse` shape. When that path is unavailable or fails validation, it falls back to heuristic placeholder guidance with explicit provenance markers.

## Transport Notes

Mnemosyne's MCP stdio server currently uses a one-request/one-response JSON-line transport for all live methods, including AI-backed calls such as `explain_leak`, `chat_session`, and `propose_fix`.

Streaming or progress-event messages are not part of the live API contract in this branch. The current transport has dedicated black-box coverage for delayed AI-backed responses and larger single-response payloads, and those tests keep the existing request/response contract acceptable.

Provider-backed failures expose machine-readable MCP error codes through `error_details.code`:

- `provider_error` for upstream provider HTTP failures and response-decode failures
- `provider_timeout` for provider timeout failures
- `session_not_found` when a requested persisted session file does not exist
- `session_load_failed` when a persisted session file cannot be decoded or does not match the requested `session_id`
- `session_version_unsupported` when a persisted session was written with an unsupported `session_version`
- `session_persist_failed` when session create/update/delete cannot be safely written to disk

## CLI Relationship

The MCP server shares core logic with the CLI, but the command names are not one-to-one API wrappers. The live CLI command surface is:

- `parse`
- `leaks`
- `analyze`
- `diff`
- `map`
- `gc-path`
- `query`
- `explain`
- `chat`
- `fix`
- `serve`
- `config`

For quick operator examples, see `docs/QUICKSTART.md`. For command-line usage, prefer `mnemosyne-cli --help` and the subcommand help text as the runtime source of truth.

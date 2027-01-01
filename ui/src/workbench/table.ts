/**
 * What a result's table holds: the rows fetched so far, how they are sorted and
 * filtered, and the rows of a tree that are open. The host does the sorting,
 * filtering and summing over all rows.
 */
import {
  queryBridge,
  type QueryCell,
  type QueryPage,
  type QueryRow,
  type RetainedRow,
  type RowsInput,
} from "./query-client";

export const CHUNK = 200;
/** A tree level lists this many rows, and this many more on each request. */
export const TREE_FIRST = 25;
export const TREE_MORE = 50;

export type Level = {
  /** Rows by chunk number, as they were fetched. */
  chunks: Record<number, QueryRow[]>;
  total: number;
  totals: Record<string, number>;
};

export type Sort = { column: string; descending: boolean };
export type Arrange = { sort?: Sort; filters: Record<string, string> };

export type Table = Arrange & {
  resultId: string;
  columns: QueryPage["columns"];
  tree: boolean;
  note: string | null;
  /** Top level rows before any filter. */
  allRows: number;
  /** Changes with the arrangement: rows fetched for another one are dropped. */
  arrangement: number;
  /** Levels by path key; the top level is "". */
  levels: Record<string, Level>;
  open: Record<string, boolean>;
  /** Rows a tree level lists, where "Show more" was used. */
  listed: Record<string, number>;
  filterError?: { column: string; message: string };
  loadError?: string;
};

export type Selected = { key: string; path: number[]; cells: QueryCell[]; atLeast?: boolean };

export const keyOf = (path: number[]) => path.join(".");

function chunked(rows: QueryRow[], total: number): Level["chunks"] {
  const chunks: Level["chunks"] = {};
  for (let at = 0; at * CHUNK < rows.length; at += 1) {
    const chunk = rows.slice(at * CHUNK, (at + 1) * CHUNK);
    // A part of a chunk is kept only when it is the end of the rows.
    if (chunk.length === CHUNK || at * CHUNK + chunk.length === total) chunks[at] = chunk;
  }
  return chunks;
}

function levelOf(page: QueryPage): Level {
  return { chunks: chunked(page.rows, page.totalRows), total: page.totalRows, totals: page.totals };
}

export function newTable(page: QueryPage): Table {
  return {
    resultId: page.resultId,
    columns: page.columns,
    tree: page.tree,
    note: page.note,
    allRows: page.totalRows,
    arrangement: 0,
    filters: {},
    levels: { "": levelOf(page) },
    open: {},
    listed: {},
  };
}

export function rowAt(level: Level, at: number): QueryRow | undefined {
  return level.chunks[Math.floor(at / CHUNK)]?.[at % CHUNK];
}

export function rowsInput(
  table: Table,
  arrange: Arrange,
  path: number[],
  offset: number,
  limit: number,
): RowsInput {
  const { sort, filters } = arrange;
  return {
    resultId: table.resultId,
    path,
    sort: sort && `${sort.column}:${sort.descending ? "desc" : "asc"}`,
    filters: Object.entries(filters).map(([column, criteria]) => `${column}=${criteria}`),
    offset,
    limit,
  };
}

export type Item =
  | { kind: "row"; path: number[]; depth: number; at: number; row: QueryRow }
  | { kind: "loading"; depth: number; at: number; level: number[] }
  | { kind: "more"; depth: number; level: number[]; remaining: number; sums: Record<string, number> };

export type Lines = { length: number; at: (index: number) => Item };

function itemOf(level: Level, path: number[], at: number): Item {
  const row = rowAt(level, at);
  return row
    ? { kind: "row", path: [...path, row.id], depth: path.length, at, row }
    : { kind: "loading", depth: path.length, at, level: path };
}

/** The lines of the table, top to bottom. */
export function linesOf(table: Table): Lines {
  const top = table.levels[""];
  // A table may have millions of rows: its lines are made as they are asked for.
  if (!table.tree) return { length: top.total, at: (at) => itemOf(top, [], at) };

  const lines: Item[] = [];
  const list = (path: number[]) => {
    const key = keyOf(path);
    const level = table.levels[key];
    if (!level) {
      lines.push({ kind: "loading", depth: path.length, at: 0, level: path });
      return;
    }
    const listed = Math.min(table.listed[key] ?? TREE_FIRST, level.total);
    const sums = { ...level.totals };
    for (let at = 0; at < listed; at += 1) {
      const item = itemOf(level, path, at);
      lines.push(item);
      if (item.kind !== "row") continue;
      for (const name of Object.keys(sums)) {
        sums[name] -= Number(item.row.cells[table.columns.findIndex((column) => column.name === name)]);
      }
      if (table.open[keyOf(item.path)]) list(item.path);
    }
    if (listed < level.total) {
      lines.push({ kind: "more", depth: path.length, level: path, remaining: level.total - listed, sums });
    }
  };
  list([]);
  return { length: lines.length, at: (at) => lines[at] };
}

const pending = new Set<string>();

type Change = (change: (table: Table) => Table) => void;

/** Fetch the chunk of a level that holds row `at`, once. */
export function loadRows(table: Table, path: number[], at: number, change: Change) {
  const bridge = queryBridge();
  const key = keyOf(path);
  const chunk = Math.floor(at / CHUNK);
  const request = `${table.resultId} ${table.arrangement} ${key} ${chunk}`;
  if (!bridge || table.loadError || pending.has(request) || table.levels[key]?.chunks[chunk]) return;
  pending.add(request);
  bridge
    .getQueryRows(rowsInput(table, table, path, chunk * CHUNK, CHUNK))
    .then((page) =>
      change((now) => {
        if (now.arrangement !== table.arrangement) return now;
        const level = now.levels[key];
        return {
          ...now,
          levels: {
            ...now.levels,
            [key]: {
              total: page.totalRows,
              totals: page.totals,
              chunks: { ...level?.chunks, [chunk]: page.rows },
            },
          },
        };
      }),
    )
    .catch((error) => change((now) => ({ ...now, loadError: message(error) })))
    .finally(() => pending.delete(request));
}

export function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** The top level of `table` arranged anew. */
export function rearranged(table: Table, arrange: Arrange, page: QueryPage): Table {
  return {
    ...table,
    ...arrange,
    sort: arrange.sort,
    arrangement: table.arrangement + 1,
    levels: { "": levelOf(page) },
    filterError: undefined,
    loadError: undefined,
  };
}

/** `cells` with the retained size `found` for their row. */
function withSize(columns: Table["columns"], cells: QueryCell[], found: RetainedRow): QueryCell[] {
  return cells.map((cell, at) => (columns[at]!.name === "retained_size" ? found.bytes : cell));
}

/** The table and its selected rows with the retained sizes `found` written in. */
export function withRetained(table: Table, selected: Selected[], found: RetainedRow[]) {
  const byKey = new Map(found.map((row) => [keyOf(row.path), row]));
  const written = <Row extends { cells: QueryCell[]; atLeast?: boolean }>(row: Row, key: string): Row => {
    const size = byKey.get(key);
    return size ? { ...row, cells: withSize(table.columns, row.cells, size), atLeast: size.atLeast } : row;
  };
  const levels = Object.fromEntries(
    Object.entries(table.levels).map(([above, level]) => [
      above,
      {
        ...level,
        chunks: Object.fromEntries(
          Object.entries(level.chunks).map(([chunk, rows]) => [
            chunk,
            rows.map((row) => written(row, above ? `${above}.${row.id}` : String(row.id))),
          ]),
        ),
      },
    ]),
  );
  return { table: { ...table, levels }, selected: selected.map((row) => written(row, row.key)) };
}

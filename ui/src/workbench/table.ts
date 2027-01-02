/**
 * What a result's table holds: the rows fetched so far, how they are sorted and
 * filtered, and the rows of a tree that are open. The host does the sorting,
 * filtering and summing over all rows.
 */
import {
  queryBridge,
  type About,
  type PathsFound,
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
  /** An object list: all its top rows are lines, and rows open to references. */
  objects?: boolean;
  /** What a second set of a row is called, where rows have two. */
  otherSet?: string | null;
  paths?: PathsFound;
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
  /** How often a sort or filter of it was cancelled: its filter boxes start anew. */
  cancelled?: number;
};

export type Selected = {
  key: string;
  path: number[];
  cells: QueryCell[];
  atLeast?: boolean;
  subject?: string;
  name?: string;
  about?: About;
};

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

export function levelOf(page: QueryPage): Level {
  return { chunks: chunked(page.rows, page.totalRows), total: page.totalRows, totals: page.totals };
}

export function newTable(page: QueryPage): Table {
  return {
    resultId: page.resultId,
    columns: page.columns,
    tree: page.tree,
    objects: page.objects,
    otherSet: page.otherSet,
    paths: page.paths,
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

/** `places`: the line of every row held, by path key, without a walk of all lines. */
export type Lines = { length: number; at: (index: number) => Item; places: () => Map<string, number> };

/** The places of rows among lines made already. */
function placesOf(lines: Item[], first: number, into: Map<string, number>) {
  lines.forEach((item, at) => {
    if (item.kind === "row") into.set(keyOf(item.path), first + at);
  });
  return into;
}

/** The places of the top rows held, each `shift(at)` lines further down. */
function topPlaces(level: Level, shift: (at: number) => number) {
  const places = new Map<string, number>();
  for (const [chunk, rows] of Object.entries(level.chunks)) {
    rows.forEach((row, n) => {
      const at = Number(chunk) * CHUNK + n;
      places.set(String(row.id), at + shift(at));
    });
  }
  return places;
}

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
  if (!table.tree) {
    return { length: top.total, at: (at) => itemOf(top, [], at), places: () => topPlaces(top, () => 0) };
  }
  if (table.objects) return objectLines(table);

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
  return { length: lines.length, at: (at) => lines[at]!, places: () => placesOf(lines, 0, new Map()) };
}

/** The place of each top row of `table` that is open, in the order shown. */
function openPlaces(table: Table): { at: number; id: number }[] {
  const ids = new Set(
    Object.keys(table.open).filter((key) => table.open[key] && !key.includes(".")).map(Number),
  );
  const places: { at: number; id: number }[] = [];
  if (ids.size === 0) return places;
  for (const [chunk, rows] of Object.entries(table.levels[""]!.chunks)) {
    rows.forEach((row, at) => {
      if (ids.has(row.id)) places.push({ at: Number(chunk) * CHUNK + at, id: row.id });
    });
  }
  return places.sort((a, b) => a.at - b.at);
}

/** The lines under the open row `path`. */
function below(table: Table, path: number[], lines: Item[]) {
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
      sums[name]! -= Number(item.row.cells[table.columns.findIndex((column) => column.name === name)]);
    }
    if (table.open[keyOf(item.path)]) below(table, item.path, lines);
  }
  if (listed < level.total) {
    lines.push({ kind: "more", depth: path.length, level: path, remaining: level.total - listed, sums });
  }
}

/**
 * An object list can have millions of top rows, so they are made as asked for;
 * only the lines under open rows are held, each set after its row.
 */
function objectLines(table: Table): Lines {
  const top = table.levels[""]!;
  let added = 0;
  const blocks = openPlaces(table).map(({ at, id }) => {
    const lines: Item[] = [];
    below(table, [id], lines);
    const start = at + 1 + added;
    added += lines.length;
    return { top: at, start, lines };
  });
  return {
    length: top.total + added,
    at: (line) => {
      let before = 0;
      for (const { start, lines } of blocks) {
        if (line < start) break;
        if (line < start + lines.length) return lines[line - start]!;
        before += lines.length;
      }
      return itemOf(top, [], line - before);
    },
    places: () => {
      const places = topPlaces(top, (at) =>
        blocks.reduce((sum, block) => (block.top < at ? sum + block.lines.length : sum), 0),
      );
      for (const { start, lines } of blocks) placesOf(lines, start, places);
      return places;
    },
  };
}

/** Rows asked at once while the places of selected rows are looked for. */
const SEARCH = 10_000;

/**
 * `rows` in the order `table` shows them, each before the rows under it. A row
 * may not be held any more, as after a sort: the host is then asked for it.
 */
export async function inShownOrder(table: Table, rows: Selected[]): Promise<Selected[]> {
  // The ids looked for in each level.
  const levels = new Map<string, { path: number[]; ids: Set<number> }>();
  for (const { path } of rows) {
    path.forEach((id, depth) => {
      const above = path.slice(0, depth);
      const level = levels.get(keyOf(above)) ?? { path: above, ids: new Set<number>() };
      levels.set(keyOf(above), level.ids.add(id) && level);
    });
  }
  const places = new Map<string, number>();
  for (const [key, { path, ids }] of levels) {
    const level = table.levels[key];
    let left = ids.size;
    const note = (found: QueryRow[], offset: number) =>
      found.forEach((row, n) => {
        const of = keyOf([...path, row.id]);
        if (!ids.has(row.id) || places.has(of)) return;
        places.set(of, offset + n);
        left -= 1;
      });
    for (const [chunk, held] of Object.entries(level?.chunks ?? {})) note(held, Number(chunk) * CHUNK);
    for (let offset = 0, total = level?.total ?? 1; left > 0 && offset < total; offset += SEARCH) {
      const page = await queryBridge()!.getQueryRows(rowsInput(table, table, path, offset, SEARCH));
      note(page.rows, offset);
      total = page.totalRows;
    }
  }
  // A row that a filter hides has no place, and comes last.
  const placesOn = (path: number[]) => path.map((_, depth) => places.get(keyOf(path.slice(0, depth + 1))) ?? Infinity);
  return rows
    .map((row) => ({ row, at: placesOn(row.path) }))
    .sort((a, b) => {
      const differ = a.at.findIndex((place, depth) => depth < b.at.length && place !== b.at[depth]);
      return differ < 0 ? a.at.length - b.at.length : a.at[differ]! < b.at[differ]! ? -1 : 1;
    })
    .map(({ row }) => row);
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

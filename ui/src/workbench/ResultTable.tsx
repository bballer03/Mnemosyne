import {
  useEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type MouseEvent,
  type PointerEvent,
} from "react";

import { cellText, columnLabel, count, NOT_AVAILABLE, sizeCell, sharePercent } from "./format";
import { queryBridge, type About, type QueryCell, type QueryColumn, type QueryRow } from "./query-client";
import { selectionCopier } from "./copy";
import type { At } from "./Menu";
import { isBusy, useWorkbenchStore, type Tab } from "./store";
import {
  CHUNK,
  inShownOrder,
  keyOf,
  linesOf,
  loadRows,
  message,
  rowsInput,
  TREE_FIRST,
  TREE_MORE,
  type Item,
  type Selected,
  type Sort,
  type Table,
} from "./table";

const ROW = 26;
/** The header and the totals row, which stay in view. */
const FIXED = 28 + ROW;
/** Rows kept beyond the view on each side. */
const OVERSCAN = 8;
/** Browsers cannot scroll much further; longer tables move faster than the wheel. */
const MAX_HEIGHT = 10_000_000;
const MAX_RANGE = 100_000;

/** Package part dim, class name normal; the package is shortened first, in its middle. */
export function ClassName({ name }: { name: string }) {
  const array = name.indexOf("[");
  const at = name.lastIndexOf(".", array < 0 ? name.length : array) + 1;
  const last = name.lastIndexOf(".", at - 2) + 1;
  return (
    <span className="wb-class" title={name}>
      <i className="wb-package">{name.slice(0, last)}</i>
      <i>{name.slice(last, at)}</i>
      <span>{name.slice(at)}</span>
    </span>
  );
}

export function ObjectName({ name }: { name: string | undefined }) {
  return name === undefined ? null : <span className="wb-value" title={name}>"{name}"</span>;
}

export function ResultValue({ column, value }: { column: QueryColumn; value: QueryCell }) {
  if (value === null) return <i>null</i>;
  if (Array.isArray(value)) {
    const percent = sharePercent(value);
    return (
      <>
        <b style={{ width: percent }} />
        {cellText(column, value)}
      </>
    );
  }
  if (typeof value === "number") return <>{column.type === "bytes" ? sizeCell(value) : count(value)}</>;
  if (column.name === "class") return <ClassName name={String(value)} />;
  if (column.type === "address") return <i>{String(value)}</i>;
  return <span title={String(value)}>{String(value)}</span>;
}

/** A cell of a flat list: the class of a named object has the name after it. */
function NamedValue({ column, value, name }: { column: QueryColumn; value: QueryCell; name?: string }) {
  if (column.name !== "class" || name === undefined) return <ResultValue column={column} value={value} />;
  return (
    <span className="wb-object">
      <ClassName name={String(value)} />
      <ObjectName name={name} />
    </span>
  );
}

/** An object as one value: the field that links it, class, address, name and roots.
 * A group of objects has a name and no address. */
function ObjectValue({ cells, columns, name, about }: { cells: QueryCell[]; columns: QueryColumn[]; name?: string; about?: About }) {
  const of = (name: string) => String(cells[columns.findIndex((column) => column.name === name)]);
  const group = cells[columns.findIndex((column) => column.name === "address")] === null;
  return (
    <span className="wb-object">
      {about?.field ? <span className="wb-field" title={about.field}>{about.field}</span> : null}
      <ClassName name={of("class")} />
      {group ? null : <i>@ {of("address")}</i>}
      <ObjectName name={name} />
      {about?.roots?.length ? <i className="wb-roots">{about.roots.join(", ")}</i> : null}
    </span>
  );
}

function isNumber(column: QueryColumn) {
  return column.type === "bytes" || column.type === "count" || column.type === "share";
}

const FILTER_HELP: Record<QueryColumn["type"], string> = {
  text: "Regular expression",
  address: "Regular expression",
  count: "Such as >10, 5..20 or !=0",
  bytes: "In bytes: such as >1000000 or 100..2000",
  share: "Such as >5% or >0.05",
};

/** The rows of `table` in view, from the scroll position. */
function useView(table: Table, count: number) {
  const box = useRef<HTMLDivElement>(null);
  const [{ top, height }, setView] = useState({ top: 0, height: 600 });
  const measure = () => {
    const element = box.current;
    if (element) setView({ top: element.scrollTop, height: element.clientHeight || 600 });
  };

  useEffect(() => {
    measure();
    window.addEventListener("resize", measure);
    return () => window.removeEventListener("resize", measure);
  }, []);
  // Rows sorted or filtered anew are read from the top.
  useEffect(() => {
    if (box.current) box.current.scrollTop = 0;
    measure();
  }, [table.arrangement]);

  const view = Math.max(ROW, height - FIXED);
  const full = count * ROW;
  const tall = Math.min(full, MAX_HEIGHT);
  const scaled = full > MAX_HEIGHT;
  const first = scaled
    ? Math.round((Math.min(top, tall - view) / (tall - view)) * (count - view / ROW))
    : Math.min(Math.floor(top / ROW), Math.max(count - 1, 0));
  const start = Math.max(0, first - OVERSCAN);
  const end = Math.min(count, first + Math.ceil(view / ROW) + OVERSCAN);
  const above = scaled ? Math.max(0, top - (first - start) * ROW) : start * ROW;
  const below = Math.max(0, tall - above - (end - start) * ROW);
  /** Scroll as little as brings line `at` into view. */
  function reveal(at: number) {
    const element = box.current;
    if (!element) return;
    const now = element.scrollTop;
    if (scaled) {
      const whole = Math.floor(view / ROW);
      if (at >= first && at < first + whole) return;
      const top = at < first ? at : at - whole + 1;
      element.scrollTop = (top / (count - view / ROW)) * (tall - view);
    } else if (at * ROW < now) {
      element.scrollTop = at * ROW;
    } else if ((at + 1) * ROW > now + view) {
      element.scrollTop = (at + 1) * ROW - view;
    }
    measure();
  }
  return { box, measure, reveal, first, start, end, above, below };
}

function ShareValue({ value, whole, atLeast }: { value: QueryCell; whole: number | undefined; atLeast?: boolean }) {
  if (whole === undefined || typeof value !== "number") return <i>{NOT_AVAILABLE}</i>;
  if (!atLeast) return <ResultValue column={SHARE_COLUMN} value={[value, whole]} />;
  return (
    <>
      <b style={{ width: sharePercent([value, whole]) }} />≥ {cellText(SHARE_COLUMN, [value, whole])}
    </>
  );
}

const SHARE_COLUMN: QueryColumn = { name: "heap_share", type: "share" };

type HeaderProps = { tab: Tab; column: QueryColumn; label: string; defaultSort?: Sort; filter: boolean };

function Header({ tab, column, label, defaultSort, filter }: HeaderProps) {
  const table = tab.table!;
  const width = useWorkbenchStore((state) => state.widths[column.name]);
  const { arrange, resize } = useWorkbenchStore.getState();
  const order = table.sort ?? defaultSort;
  const sorted = order?.column === column.name ? order : undefined;
  const drag = useRef<{ x: number; width: number }>(undefined);
  const cell = useRef<HTMLTableCellElement>(null);
  const current = () => cell.current?.offsetWidth || width || 160;

  function sort() {
    // Numbers start with the largest, text with the first.
    const descending = sorted ? !sorted.descending : isNumber(column);
    void arrange(tab.id, { sort: { column: column.name, descending }, filters: table.filters }, column.name);
  }
  function byKey(event: KeyboardEvent) {
    if (event.key === "ArrowLeft") resize(column.name, current() - 16);
    else if (event.key === "ArrowRight") resize(column.name, current() + 16);
    else return;
    event.preventDefault();
  }
  function start(event: PointerEvent<HTMLSpanElement>) {
    event.preventDefault();
    drag.current = { x: event.clientX, width: current() };
    event.currentTarget.setPointerCapture(event.pointerId);
  }
  function move(event: PointerEvent) {
    if (event.buttons === 1 && drag.current) {
      resize(column.name, drag.current.width + event.clientX - drag.current.x);
    }
  }

  return (
    <th
      ref={cell}
      scope="col"
      data-column={column.name}
      data-number={isNumber(column) || undefined}
      aria-sort={sorted ? (sorted.descending ? "descending" : "ascending") : undefined}
    >
      <div className="wb-head">
        <button type="button" onClick={sort}>
          {label}
          {sorted ? <span aria-hidden="true">{sorted.descending ? " ↓" : " ↑"}</span> : null}
        </button>
        {filter ? <FilterBox tab={tab} column={column} /> : null}
      </div>
      <span
        className="wb-grip"
        role="separator"
        aria-label={`Resize ${label}`}
        aria-orientation="vertical"
        aria-valuenow={width}
        tabIndex={0}
        onKeyDown={byKey}
        onPointerDown={start}
        onPointerMove={move}
      />
    </th>
  );
}

function FilterBox({ tab, column }: { tab: Tab; column: QueryColumn }) {
  const table = tab.table!;
  const error = table.filterError?.column === column.name ? table.filterError.message : undefined;

  function apply(text: string) {
    if (text === (table.filters[column.name] ?? "") && !error) return;
    const filters = { ...table.filters, [column.name]: text };
    if (!text) delete filters[column.name];
    void useWorkbenchStore.getState().arrange(tab.id, { sort: table.sort, filters }, column.name);
  }

  return (
    <>
      <input
        // A new result, or a cancelled filter, starts from what the rows show.
        key={`${table.resultId} ${table.cancelled ?? 0}`}
        aria-label={`Filter ${columnLabel(column)}`}
        aria-invalid={error ? true : undefined}
        placeholder="filter"
        title={FILTER_HELP[column.type]}
        spellCheck={false}
        defaultValue={table.filters[column.name] ?? ""}
        onBlur={(event) => apply(event.currentTarget.value)}
        onKeyDown={(event) => event.key === "Enter" && apply(event.currentTarget.value)}
      />
      {error ? (
        <span className="wb-filter-error" role="alert">
          {error}
        </span>
      ) : null}
    </>
  );
}

/** The letters that run a query on the selected rows, once it is registered. */
export const LETTERS: Record<string, string> = {
  g: "path2gc",
  d: "immediate_dominators",
  t: "show_dominator_tree",
  r: "show_retained_set",
};

/** The paths of the rows in view, for "Calculate" in the toolbar. */
export const inView: { paths: number[][] } = { paths: [] };

/** A size that may be a lower bound, or not yet worked out. */
function Retained({ value, atLeast, onAsk, busy }: { value: QueryCell; atLeast?: boolean; onAsk: () => void; busy: boolean }) {
  if (typeof value === "number") return <>{atLeast ? "≥ " : ""}{sizeCell(value)}</>;
  return (
    <button
      type="button"
      className="wb-link wb-calculate"
      disabled={busy}
      onClick={(event) => {
        event.stopPropagation();
        onAsk();
      }}
    >
      Calculate
    </button>
  );
}

/** What the "Object" cell of a row says, as one text. */
function objectText(cells: QueryCell[], columns: QueryColumn[], name?: string, about?: About): string {
  const of = (name: string) => cells[columns.findIndex((column) => column.name === name)];
  const address = of("address");
  return [
    about?.field,
    String(of("class")),
    address === null ? undefined : `@ ${String(address)}`,
    name === undefined ? undefined : `"${name}"`,
    about?.roots?.join(", "),
  ]
    .filter(Boolean)
    .join(" ");
}

/** A last column the host does not send: each row's part of the used heap. */
export type Share = { of: string; whole: number | undefined };

type Cursor = { key: string | undefined; line: number; anchor: number; arrangement: number; selection: Selected[] };

type Props = {
  tab: Tab;
  share?: Share;
  /** The order the host gives the rows in when none is asked for. */
  defaultSort?: Sort;
  /** Columns whose filter box is elsewhere. */
  unfiltered?: string[];
  onMenu: (at: At) => void;
  /** Run a query on the selected rows, if it is registered and takes them. */
  onQuery: (query: string) => void;
  /** Not the pane in use, where two tables are shown. */
  inactive?: boolean;
};

export function ResultTable({ tab, onMenu, onQuery, share, defaultSort, unfiltered, inactive }: Props) {
  const table = tab.table!;
  const widths = useWorkbenchStore((state) => state.widths);
  const { select, changeTable } = useWorkbenchStore.getState();
  const lines = linesOf(table);
  const { box, measure, reveal, first, start, end, above, below } = useView(table, lines.length);
  // Where the keys are, which may be a row that is not selected, and where a
  // Shift range started. A selection made elsewhere takes its place.
  const [cursor, setCursor] = useState<Cursor>();
  const [rangeError, setRangeError] = useState<string>();
  const shown: Item[] = [];
  for (let at = start; at < end; at += 1) shown.push(lines.at(at));
  const selected = new Set(tab.selected.map((row) => row.key));
  const busy = useWorkbenchStore(isBusy);
  const retained = table.columns.findIndex((column) => column.name === "retained_size");
  const change = (next: (now: Table) => Table) => changeTable(table.resultId, next);
  const columns = table.columns;
  const held = cursor?.selection === tab.selected && cursor.arrangement === table.arrangement ? cursor : undefined;
  // A tree of objects shows the address with the class, as one "Object" column.
  const joined = table.tree && columns[0]?.name === "address" && columns[1]?.name === "class";
  const drawn = columns
    .map((column, at) => ({ column, at }))
    .filter(({ column }) => !(joined && column.name === "address"));
  const treeColumn = joined ? "class" : columns[0]!.name;

  function ask(path: number[]) {
    // A button in a selected row asks for all the selected rows.
    const paths = selected.has(keyOf(path)) ? tab.selected.map((row) => row.path) : [path];
    void useWorkbenchStore.getState().calculate(tab.id, paths);
  }

  // Fetch what is in view and not held yet.
  useEffect(() => {
    inView.paths = shown.flatMap((item) => (item.kind === "row" ? [item.path] : []));
    for (const item of shown) {
      if (item.kind === "loading") loadRows(table, item.level, item.at, change);
    }
  });

  const picked = (
    path: number[],
    { cells, atLeast, subject, name, about }: Omit<Selected, "key" | "path">,
  ): Selected => ({
    subject,
    name,
    about,
    key: keyOf(path),
    path,
    cells,
    atLeast,
  });

  /** The rows from line `from` to line `to`, in that order. */
  async function range(from: number, to: number): Promise<Selected[] | undefined> {
    const low = Math.min(from, to);
    const length = Math.abs(to - from) + 1;
    if (length > MAX_RANGE) {
      setRangeError(`A range can take ${count(MAX_RANGE)} rows at most; this one has ${count(length)}.`);
      return undefined;
    }
    const held = Array.from({ length }, (_, n) => lines.at(low + n));
    // Top rows of a table or an object list that are not held yet: ask for them.
    const missing =
      !table.tree || table.objects
        ? held.flatMap((item) => (item.kind === "loading" && item.depth === 0 ? [item.at] : []))
        : [];
    const fetched = new Map<number, QueryRow>();
    if (missing.length > 0) {
      const first = missing[0]!;
      try {
        const length = missing[missing.length - 1]! - first + 1;
        const page = await queryBridge()!.getQueryRows(rowsInput(table, table, [], first, length));
        page.rows.forEach((row, n) => fetched.set(first + n, row));
      } catch (error) {
        setRangeError(message(error));
        return undefined;
      }
    }
    const rows = held.flatMap((item) => {
      if (item.kind === "row") return [picked(item.path, item.row)];
      const row = item.kind === "loading" && item.depth === 0 ? fetched.get(item.at) : undefined;
      return row ? [picked([row.id], row)] : [];
    });
    return from <= to ? rows : rows.reverse();
  }

  /** The line that shows the row `key`, if its rows are held. */
  const lineOf = (key: string): number | undefined => lines.places().get(key);

  /** The line the keys are on, and the one a Shift range started on. */
  function place(): { line: number; anchor: number } | undefined {
    const key = held ? held.key : tab.selected[tab.selected.length - 1]?.key;
    if (held) {
      // Opening and closing rows moves the lines of a tree.
      const item = table.tree && held.line < lines.length ? lines.at(held.line) : undefined;
      if (!table.tree || key === undefined || (item?.kind === "row" && keyOf(item.path) === key)) return held;
    }
    const line = key === undefined ? undefined : lineOf(key);
    return line === undefined ? undefined : { line, anchor: held?.anchor ?? line };
  }

  /** Put the keys on line `line`, with `selection` selected. */
  function put(selection: Selected[], line: number, anchor: number, key: string | undefined) {
    setCursor({ key, line, anchor, arrangement: table.arrangement, selection });
    if (selection !== tab.selected) select(tab.id, selection);
  }

  /** Select the row on line `line`, or all rows from the anchor to it. */
  async function move(line: number, extend: boolean) {
    const anchor = extend ? (place()?.anchor ?? line) : line;
    reveal(line);
    const rows = await range(anchor, line);
    const last = rows?.[rows.length - 1];
    if (!rows || !last) return;
    put(rows, line, anchor, last.key);
  }

  /** The selected rows with the header, tab-separated, in the order and with the cells shown. */
  async function copy() {
    const head = drawn.map(({ column }) => (joined && column.name === "class" ? "Object" : columnLabel(column)));
    if (share) head.push("Share of heap");
    const line = (row: Selected) => {
      const cells = drawn.map(({ column, at: n }) => {
        if (joined && column.name === treeColumn) return objectText(row.cells, columns, row.name, row.about);
        // A size not worked out is left empty.
        if (n === retained) return row.cells[n] === null ? "" : `${row.atLeast ? "≥ " : ""}${sizeCell(Number(row.cells[n]))}`;
        const text = cellText(column, row.cells[n]!);
        return column.name === "class" && row.name !== undefined ? `${text} "${row.name}"` : text;
      });
      if (share) {
        const part = row.cells[retained] ?? row.cells[columns.findIndex((column) => column.name === share.of)];
        const atLeast = typeof row.cells[retained] === "number" && row.atLeast;
        cells.push(
          share.whole === undefined || typeof part !== "number"
            ? NOT_AVAILABLE
            : `${atLeast ? "≥ " : ""}${cellText(SHARE_COLUMN, [part, share.whole])}`,
        );
      }
      return cells;
    };
    try {
      const rows = await inShownOrder(table, tab.selected);
      const text = [head, ...rows.map(line)]
        .map((cells) => cells.map((cell) => cell.replace(/[\t\r\n]+/g, " ")).join("\t"))
        .join("\n");
      await navigator.clipboard.writeText(text);
    } catch (error) {
      setRangeError(`Copy failed: ${message(error)}`);
    }
  }

  // The row menu's "Copy selection" is this table's.
  useEffect(() => {
    if (inactive) return;
    selectionCopier.run = () => void copy();
    return () => {
      selectionCopier.run = undefined;
    };
  });

  function onKey(event: KeyboardEvent<HTMLDivElement>) {
    const target = event.target as HTMLElement;
    // The header has keys of its own.
    if (target.closest("thead") || event.altKey) return;
    const key = event.key.toLowerCase();
    const control = event.ctrlKey || event.metaKey;
    // Text marked with the mouse is copied as it is.
    if (control && key === "c" && tab.selected.length > 0 && (window.getSelection()?.isCollapsed ?? true)) {
      event.preventDefault();
      void copy();
      return;
    }
    // With Ctrl the arrows and Space work on the cursor; other chords are not the table's.
    if (control && key !== "arrowdown" && key !== "arrowup" && key !== " ") return;
    const at = place();
    const item = at && at.line < lines.length ? lines.at(at.line) : undefined;
    /** The next line from `from` that is a row, not a "Show more". */
    const next = (from: number, step: number) => {
      let line = from + step;
      while (line >= 0 && line < lines.length && lines.at(line).kind === "more") line += step;
      return line >= 0 && line < lines.length ? line : undefined;
    };
    let line: number | undefined;
    // Space adds the cursor's row or takes it out; with Shift, the rows up to it. As a click does.
    if (key === " ") {
      if (target.closest("button")) return;
      if (item?.kind === "row") {
        const keys = { ctrlKey: !event.shiftKey, metaKey: false, shiftKey: event.shiftKey };
        void choose(keys, at!.line, picked(item.path, item.row));
      }
    } else if (key === "arrowdown" || key === "arrowup") {
      line = at ? next(at.line, key === "arrowdown" ? 1 : -1) : lines.length > 0 ? first : undefined;
    } else if ((key === "arrowright" || key === "arrowleft") && table.tree && item?.kind === "row") {
      const open = Boolean(table.open[keyOf(item.path)]);
      if (key === "arrowright") {
        if (item.row.hasChildren && !open) toggle(item.path, true);
        else if (open) line = next(at!.line, 1);
      } else if (open) toggle(item.path, false);
      else if (item.path.length > 1) line = lineOf(keyOf(item.path.slice(0, -1)));
    } else if (key === "enter" && !target.closest("button")) {
      onQuery("list_objects");
    } else if (key in LETTERS) {
      onQuery(LETTERS[key]!);
    } else {
      return;
    }
    event.preventDefault();
    if (line === undefined) return;
    if (!control) {
      void move(line, event.shiftKey);
      return;
    }
    // The cursor goes on its own, and the selection stays.
    const there = lines.at(line);
    reveal(line);
    put(tab.selected, line, at?.anchor ?? line, there.kind === "row" ? keyOf(there.path) : undefined);
  }

  // A result shown again is where it was left, and takes the keys if nothing else has them.
  useEffect(() => {
    const at = place();
    if (at) reveal(at.line);
    if (document.activeElement === document.body) box.current?.focus();
  }, []);

  async function choose(event: Pick<MouseEvent, "ctrlKey" | "metaKey" | "shiftKey">, line: number, row: Selected) {
    setRangeError(undefined);
    const rest = tab.selected.filter((other) => other.key !== row.key);
    if (event.ctrlKey || event.metaKey) {
      put(selected.has(row.key) ? rest : [...rest, row], line, line, row.key);
      return;
    }
    const anchor = tab.selected[tab.selected.length - 1];
    const from = event.shiftKey && anchor ? lineOf(anchor.key) : undefined;
    if (from === undefined) {
      put([row], line, line, row.key);
      return;
    }
    const rows = await range(from, line);
    if (!rows) return;
    const taken = new Set(rows.map((other) => other.key));
    put([...tab.selected.filter((other) => !taken.has(other.key)), ...rows], line, from, row.key);
  }

  function toggle(path: number[], open: boolean) {
    change((now) => ({ ...now, open: { ...now.open, [keyOf(path)]: open } }));
  }

  function line(item: Item, at: number) {
    if (item.kind === "loading") {
      return (
        <tr key={`loading ${at}`} className="wb-loading">
          <td colSpan={drawn.length + (share ? 1 : 0)}>
            <i style={{ paddingLeft: item.depth * 18 }}>Loading…</i>
          </td>
        </tr>
      );
    }
    if (item.kind === "more") {
      const key = keyOf(item.level);
      return (
        <tr key={`more ${key}`}>
          {drawn.map(({ column }, n) => (
            <td key={column.name} data-number={isNumber(column) || undefined}>
              {n === 0 ? (
                <button
                  type="button"
                  className="wb-link"
                  style={{ paddingLeft: item.depth * 18 }}
                  onClick={() =>
                    change((now) => ({
                      ...now,
                      listed: { ...now.listed, [key]: (now.listed[key] ?? TREE_FIRST) + TREE_MORE },
                    }))
                  }
                >
                  Show {count(Math.min(TREE_MORE, item.remaining))} more of {count(item.remaining)}
                </button>
              ) : column.name in item.sums ? (
                <i>
                  <ResultValue column={column} value={item.sums[column.name]!} />
                </i>
              ) : null}
            </td>
          ))}
          {share ? <td /> : null}
        </tr>
      );
    }
    const key = keyOf(item.path);
    const open = Boolean(table.open[key]);
    return (
      <tr
        key={key}
        aria-selected={selected.has(key)}
        data-cursor={(held && (held.key === undefined ? held.line === at : held.key === key)) || undefined}
        aria-level={table.tree ? item.depth + 1 : undefined}
        onClick={(event) => void choose(event, at, picked(item.path, item.row))}
        onContextMenu={(event) => {
          event.preventDefault();
          // A row outside the selection is selected in its place.
          if (!selected.has(key)) select(tab.id, [picked(item.path, item.row)]);
          onMenu({ x: event.clientX, y: event.clientY });
        }}
      >
        {drawn.map(({ column, at: n }) => (
          <td key={column.name} data-number={isNumber(column) || undefined}>
            {table.tree && column.name === treeColumn ? (
              <span className="wb-tree" style={{ paddingLeft: item.depth * 18 }}>
                {item.row.hasChildren ? (
                  <button
                    type="button"
                    aria-label={open ? "Close row" : "Open row"}
                    aria-expanded={open}
                    title={table.objects && item.row.about ? `${count(item.row.about.children)} references` : undefined}
                    onClick={(event) => {
                      event.stopPropagation();
                      toggle(item.path, !open);
                    }}
                  >
                    {open ? "▾" : "▸"}
                  </button>
                ) : (
                  <span />
                )}
                {joined ? (
                  <ObjectValue cells={item.row.cells} columns={columns} name={item.row.name} about={item.row.about} />
                ) : (
                  <NamedValue column={column} value={item.row.cells[n]!} name={item.row.name} />
                )}
              </span>
            ) : n === retained ? (
              // A group in a tree of objects has no size, and nothing to calculate one.
              joined && item.row.cells[n] === null ? null : <Retained value={item.row.cells[n]!} atLeast={item.row.atLeast} busy={busy} onAsk={() => ask(item.path)} />
            ) : (
              <NamedValue column={column} value={item.row.cells[n]!} name={item.row.name} />
            )}
          </td>
        ))}
        {share ? (
          <td data-column="heap_share">
            {/* By retained size once it is there, by shallow size until then. */}
            <ShareValue
              value={item.row.cells[retained] ?? item.row.cells[columns.findIndex((column) => column.name === share.of)]!}
              atLeast={typeof item.row.cells[retained] === "number" && item.row.atLeast}
              whole={share.whole}
            />
          </td>
        ) : null}
      </tr>
    );
  }

  const top = table.levels[""]!;
  const filtered = Object.keys(table.filters).length > 0;
  const covers = filtered ? `${count(top.total)} filtered rows` : `${count(top.total)} rows`;
  // The label takes the columns before the first one that is summed.
  const summed = drawn.findIndex(({ column }) => column.name in top.totals);
  const label = summed < 1 ? drawn.length : summed;
  return (
    <>
      {table.loadError || rangeError ? (
        <p className="wb-message wb-bad" role="alert">
          {table.loadError ?? rangeError}
        </p>
      ) : null}
      <div
        className="wb-scroll"
        ref={box}
        role="group"
        aria-label="Result rows"
        tabIndex={0}
        onKeyDown={onKey}
        onScroll={measure}
      >
        <table className="wb-table" data-tree={table.tree || undefined} data-objects={joined || undefined} aria-rowcount={lines.length}>
          <colgroup>
            {drawn.map(({ column }) => (
              <col key={column.name} data-column={column.name} style={{ width: widths[column.name] }} />
            ))}
            {share ? <col data-column="heap_share" /> : null}
          </colgroup>
          <thead>
            <tr>
              {drawn.map(({ column }) => (
                <Header
                  key={column.name}
                  tab={tab}
                  column={column}
                  label={joined && column.name === "class" ? "Object" : columnLabel(column)}
                  defaultSort={defaultSort}
                  filter={!unfiltered?.includes(column.name)}
                />
              ))}
              {share ? (
                <th scope="col" data-column="heap_share">
                  Share of heap
                </th>
              ) : null}
            </tr>
          </thead>
          <tbody>
            {above > 0 ? <tr aria-hidden="true" className="wb-space" style={{ height: above }} /> : null}
            {shown.map((item, n) => line(item, start + n))}
            {below > 0 ? <tr aria-hidden="true" className="wb-space" style={{ height: below }} /> : null}
          </tbody>
          {top.total > 0 ? (
            <tfoot>
              <tr>
                <td colSpan={label}>Total of {covers}</td>
                {drawn.slice(label).map(({ column }) => (
                  <td key={column.name} data-number={isNumber(column) || undefined}>
                    {column.name in top.totals ? (
                      <ResultValue column={column} value={top.totals[column.name]!} />
                    ) : null}
                  </td>
                ))}
                {share ? <td /> : null}
              </tr>
            </tfoot>
          ) : null}
        </table>
        {top.total === 0 ? (
          <p className="wb-message">
            {table.allRows === 0 ? "The result has no rows." : "No rows match the filter."}
          </p>
        ) : null}
      </div>
    </>
  );
}

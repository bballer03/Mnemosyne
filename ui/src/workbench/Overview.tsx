import { useEffect, type KeyboardEvent } from "react";

import { useArtifactStore } from "../features/artifact-loader/use-artifact-store";
import { columnLabel, cellText, count, NOT_AVAILABLE, sharePercent, size } from "./format";
import { selectionCopier } from "./copy";
import type { At } from "./Menu";
import type { QueryRow } from "./query-client";
import { LETTERS } from "./ResultTable";
import { useWorkbenchStore, type HeapFacts, type Tab } from "./store";

type Props = {
  tab: Tab;
  heap: HeapFacts | undefined;
  /** A query is running, so none can be started. */
  busy: boolean;
  onMenu: (at: At) => void;
  onQuery: (query: string) => void;
};

const NEXT = [
  { query: "histogram", title: "Histogram", text: "Which classes have the most objects" },
  { query: "dominator_tree", title: "Dominator tree", text: "What each object keeps alive" },
];

/** A class name without its package; a class object keeps its `class `. */
function shortName(name: string): string {
  const array = name.indexOf("[");
  const at = name.lastIndexOf(".", array < 0 ? name.length : array) + 1;
  return `${name.startsWith("class ") && at > 0 ? "class " : ""}${name.slice(at)}`;
}

function Bars({ tab, onMenu, onQuery }: Pick<Props, "tab" | "onMenu" | "onQuery">) {
  const table = tab.table!;
  const level = table.levels[""]!;
  const rows = Object.values(level.chunks).flat();
  const at = (name: string) => table.columns.findIndex((column) => column.name === name);
  const [address, name, retained, share] = ["address", "class", "retained_size", "retained_share"].map(at);
  const selected = new Set(tab.selected.map((row) => row.key));
  // The remainder stands for no object, so it cannot be selected.
  const objects = rows.filter((row) => row.cells[address!] !== null);
  const select = (row: QueryRow) =>
    useWorkbenchStore.getState().select(tab.id, [
      { key: String(row.id), path: [row.id], cells: row.cells, subject: row.subject },
    ]);

  function copy() {
    const picked = objects.filter((row) => selected.has(String(row.id)));
    const text = [
      table.columns.map(columnLabel),
      ...picked.map((row) => table.columns.map((column, n) => cellText(column, row.cells[n]!))),
    ];
    void navigator.clipboard.writeText(text.map((cells) => cells.join("\t")).join("\n"));
  }

  useEffect(() => {
    selectionCopier.run = copy;
    return () => {
      selectionCopier.run = undefined;
    };
  });

  function onKey(event: KeyboardEvent<HTMLTableRowElement>, row: QueryRow) {
    const key = event.key.toLowerCase();
    if (event.altKey) return;
    if (event.ctrlKey || event.metaKey) {
      if (key === "c" && (window.getSelection()?.isCollapsed ?? true)) copy();
      return;
    }
    if (key === "arrowdown" || key === "arrowup") {
      const line = event.currentTarget;
      const next = key === "arrowdown" ? line.nextElementSibling : line.previousElementSibling;
      (next as HTMLElement | null)?.focus();
    } else if (key === "enter" || key === " ") {
      // The first press selects, as a click does.
      if (!selected.has(String(row.id))) select(row);
      else if (key === "enter") onQuery("list_objects");
    } else if (key in LETTERS) {
      onQuery(LETTERS[key]!);
    } else {
      return;
    }
    event.preventDefault();
  }

  return (
    <table className="wb-table wb-bars" aria-label="Biggest objects by retained size">
      <tbody>
        {rows.map((row) => {
          const object = row.cells[address!] !== null;
          const part = row.cells[share!] as [number, number];
          const percent = sharePercent(part);
          return (
            <tr
              key={row.id}
              aria-selected={object ? selected.has(String(row.id)) : undefined}
              tabIndex={object ? 0 : undefined}
              title={object ? `${String(row.cells[name!])} @ ${String(row.cells[address!])}${row.name === undefined ? "" : ` "${row.name}"`}` : undefined}
              onFocus={object ? () => select(row) : undefined}
              onClick={object ? () => select(row) : undefined}
              onKeyDown={object ? (event) => onKey(event, row) : undefined}
              onContextMenu={
                object
                  ? (event) => {
                      event.preventDefault();
                      select(row);
                      onMenu({ x: event.clientX, y: event.clientY });
                    }
                  : undefined
              }
            >
              <td className="wb-mono">
                {object ? shortName(String(row.cells[name!])) : <span className="wb-muted">Everything else</span>}
                {object && row.name !== undefined ? <span className="wb-muted"> "{row.name}"</span> : null}
              </td>
              <td className="wb-track">
                <b data-rest={!object || undefined} style={{ width: `${percent}%` }} />
              </td>
              <td data-number>
                {size(Number(row.cells[retained!]))} · {percent.toFixed(1)}%
              </td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

/** The facts of the heap as [label, value]. */
function facts(heap: HeapFacts, path: string, fileSize: number | undefined): [string, string][] {
  const number = (name: string) => count(Number(heap[name]));
  const text = (name: string) => String(heap[name]);
  const compressed = text("compressed_references");
  return [
    ["Used heap", size(Number(heap.used_heap))],
    ["Objects", number("objects")],
    ["Classes", number("classes")],
    ["Class loaders", number("class_loaders")],
    ["GC roots", number("gc_roots")],
    [
      `Unreachable, ${text("unreachable_fate")}`,
      `${number("unreachable_objects")} objects, ${size(Number(heap.unreachable_size))}`,
    ],
    ["JVM", text("jvm_version")],
    ["Identifier size", text("identifier_size")],
    ["Compressed references", compressed],
    ["Taken", text("taken")],
    ["File", path],
    ["File size", fileSize === undefined ? NOT_AVAILABLE : `${count(fileSize)} bytes`],
  ];
}

/** What the dump is and what holds most of it. */
export function Overview({ tab, heap, busy, onMenu, onQuery }: Props) {
  const summary = useArtifactStore((state) => state.artifact?.summary);
  const open = (query: string) => void useWorkbenchStore.getState().open(query);
  return (
    <div className="wb-overview">
      <section aria-labelledby="wb-biggest">
        <h2 id="wb-biggest">Biggest objects by retained size</h2>
        {tab.table ? (
          <Bars tab={tab} onMenu={onMenu} onQuery={onQuery} />
        ) : tab.status === "failed" ? (
          <p className="wb-bad" role="alert">
            {tab.error}
          </p>
        ) : (
          <p className="wb-muted">{tab.status === "cancelled" ? "Cancelled. Not available." : "Running…"}</p>
        )}
      </section>
      <section aria-labelledby="wb-facts">
        <h2 id="wb-facts">Heap facts</h2>
        {heap ? (
          <dl>
            {facts(heap, summary?.heapPath ?? NOT_AVAILABLE, summary?.fileSizeBytes).map(([label, value]) => (
              <div key={label}>
                <dt>{label}</dt>
                <dd className="wb-mono">{value}</dd>
              </div>
            ))}
          </dl>
        ) : (
          <p className="wb-muted">{tab.status === "running" ? "Running…" : NOT_AVAILABLE}</p>
        )}
      </section>
      <section aria-labelledby="wb-next">
        <h2 id="wb-next">Where to go next</h2>
        <ul>
          {NEXT.map(({ query, title, text }) => (
            <li key={query}>
              <div>
                <strong>{title}</strong>
                <span className="wb-muted">{text}</span>
              </div>
              <button
                type="button"
                className="wb-link"
                aria-label={`Open ${title.toLowerCase()}`}
                disabled={busy}
                onClick={() => open(query)}
              >
                Open
              </button>
            </li>
          ))}
        </ul>
      </section>
    </div>
  );
}

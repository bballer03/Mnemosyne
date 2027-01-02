import { useEffect, useState, type KeyboardEvent, type PointerEvent } from "react";

import { count, NOT_AVAILABLE, size } from "./format";
import type { At } from "./Menu";
import { queryBridge, type QueryCell, type QueryPage, type QueryRow } from "./query-client";
import { ClassName } from "./ResultTable";
import type { Tab } from "./store";
import { message } from "./table";

const MIN_WIDTH = 260;
const MAX_WIDTH = 560;
const COLLAPSE_BELOW = 1280;
/** Fields shown before more are asked for. */
const FIELDS = 25;

const TABS = [
  { section: "statics", label: "Statics" },
  { section: "attributes", label: "Attributes" },
  { section: "class_hierarchy", label: "Class hierarchy" },
  { section: "value", label: "Value" },
] as const;

type Section = (typeof TABS)[number]["section"];

type Links = {
  /** The address of the link clicked last. */
  selected?: string;
  onSelect: (address: string) => void;
  onMenu: (at: At, address: string) => void;
  onOpen: (address: string) => void;
};

/** A reference: it can be selected, takes the row menu, and Enter lists it. */
function Reference({ address, name, called, links }: { address: string; name: string; called?: string; links: Links }) {
  const menu = (at: At) => {
    links.onSelect(address);
    links.onMenu(at, address);
  };
  return (
    <button
      type="button"
      className="wb-reference"
      aria-pressed={links.selected === address}
      title={`${name} @ ${address}${called === undefined ? "" : ` "${called}"`}`}
      onClick={() => links.onSelect(address)}
      onContextMenu={(event) => {
        event.preventDefault();
        menu({ x: event.clientX, y: event.clientY });
      }}
      onKeyDown={(event) => {
        const asksMenu = event.key === "ContextMenu" || (event.shiftKey && event.key === "F10");
        if (!asksMenu && event.key !== "Enter") return;
        event.preventDefault();
        event.stopPropagation();
        const { left, bottom } = event.currentTarget.getBoundingClientRect();
        if (asksMenu) menu({ x: left, y: bottom });
        else links.onOpen(address);
      }}
    >
      {name.startsWith('"') ? name : <ClassName name={name} />}
      {called === undefined ? null : <i> "{called}"</i>}
    </button>
  );
}

/** A value of `object_info`: a link where it names an object. */
function Value({ row, links }: { row: QueryRow; links: Links }) {
  const [, , value, address] = row.cells;
  // A value that is the object's text already says what it is called.
  const called = / @ 0x[0-9A-F]+$/.test(String(value)) ? row.name : undefined;
  if (typeof address === "string") return <Reference address={address} name={String(value)} called={called} links={links} />;
  if (value === null || value === "null") return <span className="wb-muted">null</span>;
  return <>{String(value)}</>;
}

/** The rows of one section, asked for as they are shown. */
function Rows({ page, head, links }: { page: QueryPage; head: QueryRow; links: Links }) {
  const [rows, setRows] = useState<QueryRow[]>([]);
  const [wanted, setWanted] = useState(FIELDS);
  const [error, setError] = useState<string>();
  const total = Number(head.cells[2]);

  useEffect(() => {
    if (rows.length >= Math.min(wanted, total)) return;
    let current = true;
    queryBridge()
      ?.getQueryRows({
        resultId: page.resultId,
        path: [head.id],
        filters: [],
        offset: rows.length,
        limit: wanted - rows.length,
      })
      .then((more) => current && setRows([...rows, ...more.rows]))
      .catch((error) => current && setError(message(error)));
    return () => {
      current = false;
    };
  }, [page, head, total, rows, wanted]);

  if (error !== undefined) return <p className="wb-bad" role="alert">{error}</p>;
  if (total === 0) return <p className="wb-muted">None.</p>;
  return (
    <>
      <table className="wb-fields-table wb-mono">
        <tbody>
          {rows.map((row) => (
            <tr key={row.id}>
              <td className="wb-muted">{String(row.cells[1])}</td>
              <td title={String(row.cells[0])}>{String(row.cells[0])}</td>
              <td title={String(row.cells[2])}>
                <Value row={row} links={links} />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      {rows.length < total ? (
        <button type="button" className="wb-link" onClick={() => setWanted(rows.length + FIELDS)}>
          Show more of {count(total)}
        </button>
      ) : null}
    </>
  );
}

/** What the object behind `page`, a result of `object_info`, is. */
function Facts({
  page,
  picked,
  onPick,
  links,
}: {
  page: QueryPage;
  picked: Section | undefined;
  onPick: (section: Section) => void;
  links: Links;
}) {
  const of = new Map(page.rows.map((row) => [String(row.cells[0]), row]));
  const object = of.get("object")!;
  const what = String(object.cells[2]);
  const isClass = what.startsWith("class ");
  const name = isClass ? what.slice("class ".length) : what;
  const simple = name.slice(name.lastIndexOf(".", name.includes("[") ? name.indexOf("[") : name.length) + 1);
  const shown = picked ?? (isClass ? "statics" : "attributes");
  const head = of.get(shown)!;
  const bytes = (cell: QueryCell) => (typeof cell === "number" ? size(cell) : String(cell));
  const instances = of.get("instances")?.cells[2];
  return (
    <>
      <h2 className="wb-mono" title={what}>
        {isClass ? "class " : ""}
        {simple}
        {object.name === undefined ? null : <span className="wb-muted"> "{object.name}"</span>}
      </h2>
      <p className="wb-muted wb-mono">
        {simple === name ? "(default package)" : name.slice(0, -simple.length - 1)}
        <br />@ {String(object.cells[3])}
        {typeof instances === "number" ? ` · ${count(instances)} instances` : ""}
      </p>
      <dl className="wb-facts">
        {(
          [
            ["class", "Class"],
            ["superclass", "Superclass"],
            ["class_loader", "Class loader"],
          ] as const
        ).map(([key, label]) => (
          <div key={key}>
            <dt>{label}</dt>
            <dd className="wb-mono">
              <Value row={of.get(key)!} links={links} />
            </dd>
          </div>
        ))}
        <div>
          <dt>Shallow size</dt>
          <dd className="wb-mono">{bytes(of.get("shallow_size")!.cells[2]!)}</dd>
        </div>
        <div>
          <dt>Retained size</dt>
          <dd className="wb-mono">{bytes(of.get("retained_size")!.cells[2]!)}</dd>
        </div>
        <div>
          <dt>GC root</dt>
          <dd>{String(of.get("gc_roots")!.cells[2])}</dd>
        </div>
      </dl>
      <div className="wb-sections" role="tablist" aria-label="Details">
        {TABS.map(({ section, label }) => (
          <button key={section} type="button" role="tab" aria-selected={shown === section} onClick={() => onPick(section)}>
            {label}
          </button>
        ))}
      </div>
      <div role="tabpanel">
        {shown === "value" ? (
          head.cells[2] === null ? (
            <p className="wb-muted">This object has no text value.</p>
          ) : (
            <p className="wb-mono wb-text">{String(head.cells[2])}</p>
          )
        ) : typeof head.cells[2] === "number" ? (
          <Rows key={`${page.resultId} ${shown}`} page={page} head={head} links={links} />
        ) : (
          <p className="wb-muted">{NOT_AVAILABLE}</p>
        )}
      </div>
    </>
  );
}

/** `object_info` of the object at `address`; its result is closed after use. */
function useObject(address: string | undefined) {
  const [answer, setAnswer] = useState<{ address: string; page?: QueryPage; error?: string }>();

  useEffect(() => {
    const bridge = queryBridge();
    if (!bridge || address === undefined) return;
    let current = true;
    let held: string | undefined;
    const release = (id: string) => void bridge.closeQueryResult(id).catch(() => undefined);
    bridge
      .inspect(address)
      .then((page) => {
        if (!current) return release(page.resultId);
        held = page.resultId;
        setAnswer({ address, page });
      })
      .catch((error) => current && setAnswer({ address, error: message(error) }));
    return () => {
      current = false;
      if (held !== undefined) release(held);
    };
  }, [address]);

  return answer !== undefined && answer.address === address ? answer : undefined;
}

/** Collapsed below 1280 px until asked for; wider above 1920 px. */
export function useInspector() {
  const [narrow, setNarrow] = useState(() => window.innerWidth < COLLAPSE_BELOW);
  const [open, setOpen] = useState(() => !(window.innerWidth < COLLAPSE_BELOW));
  const [width, setWidth] = useState(() => (window.innerWidth > 1920 ? 420 : 340));

  useEffect(() => {
    const check = () => setNarrow(window.innerWidth < COLLAPSE_BELOW);
    window.addEventListener("resize", check);
    return () => window.removeEventListener("resize", check);
  }, []);
  // Only crossing the width changes it: the user's choice stays otherwise.
  useEffect(() => setOpen(!narrow), [narrow]);

  return {
    open,
    width,
    toggle: () => setOpen((value) => !value),
    resize: (value: number) => setWidth(Math.min(MAX_WIDTH, Math.max(MIN_WIDTH, value))),
  };
}

export function Inspector({
  tab,
  width,
  onResize,
  onMenu,
  onOpen,
}: {
  tab: Tab | undefined;
  width: number;
  onResize: (width: number) => void;
  onMenu: Links["onMenu"];
  onOpen: Links["onOpen"];
}) {
  const row = tab?.selected[tab.selected.length - 1];
  const answer = useObject(row?.subject);
  // The tab the user picked stays for the objects selected after.
  const [picked, setPicked] = useState<Section>();
  const [link, setLink] = useState<string>();
  const links: Links = { selected: link, onSelect: setLink, onMenu, onOpen };
  // A row that stands for several objects says how many.
  const named = row && tab?.table ? row.cells[tab.table.columns.findIndex((c) => c.name === "objects")] : undefined;
  // The row of what nothing dominates counts the root, which is no object.
  const objects = tab?.table?.otherSet && row?.cells[0] === "<ROOT>" ? 0 : named;

  function byKey(event: KeyboardEvent) {
    if (event.key === "ArrowLeft") onResize(width + 20);
    else if (event.key === "ArrowRight") onResize(width - 20);
    else return;
    event.preventDefault();
  }
  function byPointer(event: PointerEvent<HTMLDivElement>) {
    if (event.buttons === 1) onResize(window.innerWidth - event.clientX);
  }

  return (
    <aside className="wb-inspector" aria-label="Inspector" style={{ width }}>
      <div
        className="wb-resize"
        role="separator"
        aria-label="Resize inspector"
        aria-orientation="vertical"
        aria-valuemin={MIN_WIDTH}
        aria-valuemax={MAX_WIDTH}
        aria-valuenow={width}
        tabIndex={0}
        onKeyDown={byKey}
        onPointerDown={(event) => event.currentTarget.setPointerCapture(event.pointerId)}
        onPointerMove={byPointer}
      />
      {row ? (
        <p className="wb-muted">
          {tab!.selected.length > 1 ? `Inspector · last selected of ${tab!.selected.length}` : "Inspector"}
        </p>
      ) : (
        <p className="wb-muted">Select a row to inspect it.</p>
      )}
      {!row ? null : row.subject === undefined ? (
        <p>{typeof objects === "number" ? `${count(objects)} objects` : `Number of objects ${NOT_AVAILABLE}`}</p>
      ) : answer?.error !== undefined ? (
        <p className="wb-bad" role="alert">
          {answer.error}
        </p>
      ) : answer?.page ? (
        <Facts key={answer.page.resultId} page={answer.page} picked={picked} onPick={setPicked} links={links} />
      ) : (
        <p className="wb-muted">Reading…</p>
      )}
    </aside>
  );
}

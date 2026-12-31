import "@fontsource/ibm-plex-mono/400.css";
import "@fontsource/ibm-plex-mono/500.css";
import "@fontsource/ibm-plex-sans/400.css";
import "@fontsource/ibm-plex-sans/500.css";
import "@fontsource/ibm-plex-sans/600.css";
import "./workbench.css";

import { useEffect, useState } from "react";
import { Link } from "react-router-dom";

import { getRememberedDesktopHeapSource } from "../features/artifact-loader/desktop-heap-session";
import { useArtifactStore } from "../features/artifact-loader/use-artifact-store";
import { DesktopOpenHeapMenuHandler } from "../features/investigation/DesktopOpenHeapMenuHandler";
import { useInvestigationStore } from "../features/investigation/investigation-store";
import { cancelOperation } from "../host/tauri-bridge";
import { count, sentenceCase, size } from "./format";
import { Inspector, useInspector } from "./Inspector";
import { queryBridge, type QueryInfo } from "./query-client";
import { ResultTable } from "./ResultTable";
import { OVERVIEW, runningTab, useWorkbenchStore, type HeapFacts, type Tab } from "./store";
import { TREE_FIRST } from "./table";

const NOT_AVAILABLE = "not available";

function title(id: string): string {
  return id === OVERVIEW ? "Overview" : sentenceCase(id);
}

function facts(heap: HeapFacts | undefined): [string, string][] {
  return [
    ["Used heap", heap ? size(heap.usedBytes) : NOT_AVAILABLE],
    ["Objects", heap ? count(heap.objects) : NOT_AVAILABLE],
    ["Classes", heap ? count(heap.classes) : NOT_AVAILABLE],
  ];
}

/** Objects and shallow size of the selected rows. A row without a count is one object. */
function selectionSummary(tab: Tab): string {
  const { columns } = tab.table!;
  const grouped = columns.some((column) => column.name === "objects");
  const keys = new Set(tab.selected.map((row) => row.key));
  // A group counts the rows under it, so those are not counted again.
  const counted = tab.selected.filter(
    (row) => !grouped || !row.path.some((_, at) => at > 0 && keys.has(row.path.slice(0, at).join("."))),
  );
  const sum = (name: string, without: number) => {
    const at = columns.findIndex((column) => column.name === name);
    return counted.reduce((total, row) => total + (at < 0 ? without : Number(row.cells[at])), 0);
  };
  return `${count(tab.selected.length)} selected · ${count(sum("objects", 1))} objects · ${size(sum("shallow_size", 0))} shallow`;
}

function RunningStatus() {
  const operation = useInvestigationStore((state) => state.activeOperation);
  const tab = useWorkbenchStore((state) => runningTab(state.tabs));
  if (!tab) return null;

  async function cancel() {
    const store = useInvestigationStore.getState();
    const active = store.activeOperation;
    if (!active || !store.requestOperationCancellation(active)) return;
    try {
      const result = await cancelOperation(active.operationId);
      if (!result.accepted) useInvestigationStore.getState().rejectOperationCancellation(active);
    } catch {
      useInvestigationStore.getState().rejectOperationCancellation(active);
    }
  }

  const percent =
    operation && !operation.indeterminate && operation.total
      ? ` ${Math.round(((operation.completed ?? 0) * 100) / operation.total)}%`
      : "";
  return (
    <span className="wb-running">
      {operation?.status === "cancelling" ? "Cancelling" : "Running"} {title(tab.id)}
      {percent}
      <button type="button" disabled={operation?.status === "cancelling"} onClick={() => void cancel()}>
        Cancel
      </button>
    </span>
  );
}

function QueryMenu({ open, onOpenChange }: { open: boolean; onOpenChange: (open: boolean) => void }) {
  const [queries, setQueries] = useState<QueryInfo[]>([]);
  const [error, setError] = useState<string>();
  const busy = useWorkbenchStore((state) => runningTab(state.tabs) !== undefined);

  useEffect(() => {
    queryBridge()
      ?.listQueries()
      // Queries that need objects start from a row (P2-03).
      .then((all) => setQueries(all.filter((query) => query.objects !== "required")))
      .catch((reason) => setError(String(reason)));
  }, []);

  return (
    <div className="wb-run">
      <button type="button" aria-haspopup="menu" aria-expanded={open} onClick={() => onOpenChange(!open)}>
        <span>Run a query</span>
        <span className="wb-mono">Ctrl K</span>
      </button>
      {open ? (
        <div role="menu" aria-label="Queries">
          {error ? <p className="wb-bad">{error}</p> : null}
          {queries.map((query, at) => (
            <button
              key={query.name}
              type="button"
              role="menuitem"
              className="wb-mono"
              autoFocus={at === 0}
              disabled={busy}
              title={query.help}
              onClick={() => {
                onOpenChange(false);
                void useWorkbenchStore.getState().open(query.name);
              }}
            >
              {query.name}
            </button>
          ))}
        </div>
      ) : null}
    </div>
  );
}

function Result({ tab }: { tab: Tab }) {
  if (tab.status === "running") return <p className="wb-message">Running…</p>;
  if (tab.status === "cancelled") return <p className="wb-message">Cancelled. No result was kept.</p>;
  if (tab.status === "failed") {
    return (
      <p className="wb-message wb-bad" role="alert">
        {tab.error}
      </p>
    );
  }
  return <ResultTable key={tab.table!.resultId} tab={tab} />;
}

function Overview({ heap }: { heap: HeapFacts | undefined }) {
  return (
    <div className="wb-message">
      <dl>
        {facts(heap).map(([label, value]) => (
          <div key={label}>
            <dt>{label}</dt>
            <dd>{value}</dd>
          </div>
        ))}
      </dl>
      {["histogram", "dominator_tree"].map((query) => (
        <button
          key={query}
          type="button"
          className="wb-link"
          onClick={() => void useWorkbenchStore.getState().open(query)}
        >
          {title(query)}
        </button>
      ))}
    </div>
  );
}

export function Workbench() {
  const artifact = useArtifactStore((state) => state.artifact);
  const artifactName = useArtifactStore((state) => state.artifactName);
  const tabs = useWorkbenchStore((state) => state.tabs);
  const activeId = useWorkbenchStore((state) => state.activeId);
  const heap = useWorkbenchStore((state) => state.facts);
  const { activate, close, open, reset } = useWorkbenchStore.getState();
  const inspector = useInspector();
  const [menu, setMenu] = useState(false);
  const ready = Boolean(artifact) && queryBridge() !== undefined;
  const tab = tabs.find((other) => other.id === activeId);

  useEffect(() => {
    reset(artifact);
    if (ready && useWorkbenchStore.getState().tabs.length === 0) void open("histogram");
  }, [artifact, ready, reset, open]);

  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      const key = event.key.toLowerCase();
      // A browser keeps Ctrl W for itself, so Alt W closes a tab there.
      if ((event.ctrlKey || event.altKey) && key === "w") {
        event.preventDefault();
        const id = useWorkbenchStore.getState().activeId;
        if (id !== OVERVIEW) close(id);
      } else if (event.ctrlKey && key === "k") {
        event.preventDefault();
        setMenu((value) => !value);
      } else if (event.key === "Escape") {
        setMenu(false);
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [close]);

  if (!ready) {
    return (
      <div className="wb">
        <DesktopOpenHeapMenuHandler />
        <p className="wb-message">
          No heap is open. <Link to="/">Open a heap dump</Link>
        </p>
      </div>
    );
  }

  const table = tab?.table;
  const top = table?.levels[""];
  // A tree lists only some of its rows until asked for more.
  const listed = table?.tree ? Math.min(table.listed[""] ?? TREE_FIRST, top!.total) : top?.total;
  return (
    <div className="wb">
      <DesktopOpenHeapMenuHandler />
      <header>
        <strong>Mnemosyne</strong>
        <span className="wb-mono">{getRememberedDesktopHeapSource()?.displayName ?? artifactName}</span>
        <span className="wb-muted">
          {heap
            ? `${size(heap.usedBytes)} heap · ${count(heap.objects)} objects · ${count(heap.classes)} classes`
            : `Heap size and counts ${NOT_AVAILABLE}`}
        </span>
        <QueryMenu open={menu} onOpenChange={setMenu} />
        <Link to="/assistant" className="wb-button">
          Ask AI
        </Link>
        <Link to="/dashboard" className="wb-muted">
          Old views
        </Link>
      </header>
      <nav className="wb-tabs" role="tablist" aria-label="Results">
        {[OVERVIEW, ...tabs.map((other) => other.id)].map((id) => (
          <div key={id} className="wb-tab" data-active={id === activeId || undefined}>
            <button type="button" role="tab" aria-selected={id === activeId} onClick={() => activate(id)}>
              {title(id)}
            </button>
            {id === OVERVIEW ? null : (
              <button type="button" className="wb-close" aria-label={`Close ${title(id)}`} onClick={() => close(id)}>
                ×
              </button>
            )}
          </div>
        ))}
        <button type="button" className="wb-new" aria-label="New query tab" onClick={() => setMenu(true)}>
          +
        </button>
      </nav>
      <div className="wb-body">
        <main>
          <div className="wb-toolbar">
            <span className="wb-muted">{title(activeId)}</span>
            {table ? <span className="wb-muted wb-end">Units: MB</span> : null}
            <button
              type="button"
              className={table ? undefined : "wb-end"}
              aria-pressed={inspector.open}
              onClick={inspector.toggle}
            >
              Inspector
            </button>
          </div>
          <div className="wb-result">{tab ? <Result tab={tab} /> : <Overview heap={heap} />}</div>
        </main>
        {inspector.open ? <Inspector tab={tab} width={inspector.width} onResize={inspector.resize} /> : null}
      </div>
      <footer>
        {table ? (
          <span>
            {count(listed!)} of {count(table.allRows)} rows
          </span>
        ) : null}
        {table && tab!.selected.length > 0 ? <span className="wb-strong">{selectionSummary(tab!)}</span> : null}
        {table?.note ? <span>{table.note}</span> : null}
        <RunningStatus />
      </footer>
    </div>
  );
}

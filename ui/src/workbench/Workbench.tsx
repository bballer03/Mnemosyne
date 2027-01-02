import "@fontsource/ibm-plex-mono/400.css";
import "@fontsource/ibm-plex-mono/500.css";
import "@fontsource/ibm-plex-sans/400.css";
import "@fontsource/ibm-plex-sans/500.css";
import "@fontsource/ibm-plex-sans/600.css";
import "./workbench.css";

import { useEffect, useState } from "react";
import { Link, useNavigate } from "react-router-dom";

import { chooseHeap } from "../features/artifact-loader/desktop-heap-client";
import { getRememberedDesktopHeapSource } from "../features/artifact-loader/desktop-heap-session";
import { useArtifactStore } from "../features/artifact-loader/use-artifact-store";
import { DesktopOpenHeapMenuHandler } from "../features/investigation/DesktopOpenHeapMenuHandler";
import { useInvestigationStore } from "../features/investigation/investigation-store";
import { applyOpenedHeap, openDesktopHeapFromSource } from "../features/investigation/workspace-actions";
import { cancelOperation } from "../host/tauri-bridge";
import { count, NOT_AVAILABLE, size } from "./format";
import { Inspector, useInspector } from "./Inspector";
import { queryBridge, type QueryInfo } from "./query-client";
import { ResultTable } from "./ResultTable";
import { Menu, type At } from "./Menu";
import { ArgumentDialog, Palette, type Asked } from "./Palette";
import { PathChoices, RowMenu } from "./RowMenu";
import { excludedWords, MERGE_GROUPINGS, MERGED, offerPathPresets, withArguments } from "./paths";
import { DominatorBar, HistogramBar, isDominators, isHistogram } from "./Histogram";
import { Overview } from "./Overview";
import { isBusy, OVERVIEW, runningTab, useWorkbenchStore, visitAt, type From, type Tab } from "./store";
import { TREE_FIRST } from "./table";

/** Objects and shallow size of the selected rows. A row without a count is one object. */
function selectionTotals(tab: Tab): { objects: number; shallow: number; dominated: number } {
  const { columns } = tab.table!;
  // The rows of merged paths stand for other objects than those under them,
  // while their referenced objects hold those of the rows under them.
  const merged = columns.some((column) => column.name === "referenced_objects");
  const grouped = !merged && columns.some((column) => column.name === "objects");
  const keys = new Set(tab.selected.map((row) => row.key));
  // A group counts the rows under it, so those are not counted again.
  const counted = tab.selected.filter(
    (row) => !grouped || !row.path.some((_, at) => at > 0 && keys.has(row.path.slice(0, at).join("."))),
  );
  // An object listed under two rows of a tree is two selected rows and one object.
  const once =
    grouped || merged ? counted : [...new Map(counted.map((row) => [row.subject ?? row.key, row])).values()];
  const sum = (name: string, without: number, rows = once) => {
    const at = columns.findIndex((column) => column.name === name);
    return rows.reduce((total, row) => total + (at < 0 ? without : Number(row.cells[at])), 0);
  };
  // The row of what nothing dominates counts the root, which is no object.
  const real = tab.table!.otherSet ? once.filter((row) => row.cells[0] !== "<ROOT>") : once;
  const outermost = tab.selected.filter(
    (row) => !row.path.some((_, at) => at > 0 && keys.has(row.path.slice(0, at).join("."))),
  );
  return {
    objects: merged ? sum("objects", 1) : sum("objects", 1, real),
    shallow: sum("shallow_size", 0),
    dominated: merged ? sum("referenced_objects", 0, outermost) : sum("dominated_objects", 0),
  };
}

function selectionSummary(tab: Tab): string {
  const { objects, shallow } = selectionTotals(tab);
  // Rows without a shallow size, as merged paths by class, have no sum of it.
  const sized = tab.table!.columns.some((column) => column.name === "shallow_size");
  const said = `${count(tab.selected.length)} selected · ${count(objects)} objects`;
  return sized ? `${said} · ${size(shallow)} shallow` : said;
}

/** What the selected rows are called in the title of a result. */
function subject(tab: Tab): string {
  if (tab.selected.length > 1) return `${count(tab.selected.length)} rows`;
  const at = Math.max(0, tab.table!.columns.findIndex((column) => column.name === "class"));
  const name = String(tab.selected[0]!.cells[at]);
  const array = name.indexOf("[");
  return name.slice(name.lastIndexOf(".", array < 0 ? name.length : array) + 1);
}

/** The selected rows of a result, as a query takes them. */
function selectedRows(tab: Tab | undefined) {
  if (!tab?.table || tab.selected.length === 0) return undefined;
  const from: From = {
    resultId: tab.table.resultId,
    rows: tab.selected.map((row) => row.path),
    subject: subject(tab),
  };
  // One row is named in full where the field of a dialog has the room.
  const column = tab.table.columns.findIndex((other) => other.name === "class");
  const named = tab.selected.length === 1 && column >= 0 ? String(tab.selected[0]!.cells[column]) : from.subject;
  return { from, named, rows: tab.selected.length, objects: selectionTotals(tab).objects };
}

async function cancelRunning() {
  const workbench = useWorkbenchStore.getState();
  if (!isBusy(workbench)) workbench.cancelArranging();
  workbench.stopCalculating();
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

function RunningStatus() {
  const operation = useInvestigationStore((state) => state.activeOperation);
  const tab = useWorkbenchStore((state) => runningTab(state.tabs));
  const calculating = useWorkbenchStore((state) => state.calculating);
  const arranging = useWorkbenchStore((state) => Object.values(state.arranging)[0]);
  if (!tab && !calculating) {
    if (!arranging) return null;
    return (
      <span className="wb-running">
        {arranging.label}
        <button type="button" onClick={() => useWorkbenchStore.getState().cancelArranging()}>
          Cancel
        </button>
      </span>
    );
  }

  const percent =
    operation && !operation.indeterminate && operation.total
      ? ` ${Math.round(((operation.completed ?? 0) * 100) / operation.total)}%`
      : "";
  return (
    <span className="wb-running">
      {calculating
        ? `${calculating.stopped ? "Cancelling" : "Calculating"} retained size, ${count(calculating.done)} of ${count(calculating.of)}`
        : `${operation?.status === "cancelling" ? "Cancelling" : "Running"} ${tab!.title}${percent}`}
      <button type="button" disabled={operation?.status === "cancelling"} onClick={() => void cancelRunning()}>
        Cancel
      </button>
    </span>
  );
}

/** The registry, from which the menu, the palette and the dialog are built. */
function useQueries(ready: boolean) {
  const [queries, setQueries] = useState<QueryInfo[]>([]);
  const [error, setError] = useState<string>();
  useEffect(() => {
    if (!ready) return;
    queryBridge()
      ?.listQueries()
      .then((listed) => {
        offerPathPresets(listed);
        setQueries(listed);
      })
      .catch((reason) => setError(String(reason)));
  }, [ready]);
  return { queries, error };
}

/** Back, forward, and the list of what was run. */
function History({ at, onOpenChange }: { at?: At; onOpenChange: (at?: At) => void }) {
  const history = useWorkbenchStore((state) => state.history);
  const tabs = useWorkbenchStore((state) => state.tabs);
  const closed = useWorkbenchStore((state) => state.closed);
  const busy = useWorkbenchStore(isBusy);
  const back = useWorkbenchStore((state) => visitAt(state, -1) !== undefined);
  const forward = useWorkbenchStore((state) => visitAt(state, 1) !== undefined);
  const { go, reopen } = useWorkbenchStore.getState();

  return (
    <div className="wb-history">
      <button type="button" aria-label="Back" title="Back (Alt Left)" disabled={!back} onClick={() => go(-1)}>
        ←
      </button>
      <button type="button" aria-label="Forward" title="Forward (Alt Right)" disabled={!forward} onClick={() => go(1)}>
        →
      </button>
      <button
        type="button"
        aria-haspopup="menu"
        aria-expanded={at !== undefined}
        disabled={history.length === 0}
        // The menu closes on a press outside it, which this button is not.
        onPointerDown={(event) => event.stopPropagation()}
        onClick={(event) => {
          const { left, bottom } = event.currentTarget.getBoundingClientRect();
          onOpenChange(at ? undefined : { x: left, y: bottom + 2 });
        }}
      >
        History
      </button>
      {at ? (
        <Menu at={at} label="History" onClose={() => onOpenChange(undefined)}>
          {history.map((run) => {
            const open = tabs.some((tab) => tab.id === run.id);
            const kept = open || run.id in closed;
            return (
              <button
                key={run.id}
                type="button"
                role="menuitem"
                // A result that is gone is computed again, one query at a time.
                disabled={!kept && busy}
                onClick={() => {
                  onOpenChange(undefined);
                  void reopen(run);
                }}
              >
                {run.title}
                {open ? null : <span className="wb-muted">{kept ? "closed" : "runs again"}</span>}
              </button>
            );
          })}
        </Menu>
      ) : null}
    </div>
  );
}

type ResultProps = {
  tab: Tab;
  /** Set for a histogram: the used heap its rows are parts of. */
  dominators?: boolean;
  histogram?: { heap: number | undefined };
  onMenu: (at: At) => void;
  onQuery: (query: string) => void;
  /** Ask for the fields a tab of paths is not to follow. */
  onCustom?: (tab: Tab) => void;
};

/** How the rows of merged paths are made. */
function MergedBar({ tab, command, busy }: { tab: Tab; command: string[]; busy: boolean }) {
  const shown = command[command.indexOf("-groupBy") + 1];
  const grouped = MERGE_GROUPINGS.find((grouping) => grouping.value === shown)?.value;
  return (
    <div className="wb-groups" role="group" aria-label="Show as">
      <span className="wb-muted">Show as</span>
      {MERGE_GROUPINGS.map((grouping) => (
        <button
          key={grouping.label}
          type="button"
          aria-pressed={grouping.value === grouped}
          disabled={busy}
          onClick={() => {
            const words = grouping.value ? ["-groupBy", grouping.value] : [];
            useWorkbenchStore.getState().rerun(tab.id, withArguments(command, "groupBy", words));
          }}
        >
          {grouping.label}
        </button>
      ))}
    </div>
  );
}

/** How many paths a result of `path2gc` or of merged paths holds, and what it follows. */
function PathsBar({ tab, onCustom }: { tab: Tab; onCustom: () => void }) {
  const [menu, setMenu] = useState<At>();
  const run = useWorkbenchStore((state) => state.history.find((other) => other.id === tab.id));
  const busy = useWorkbenchStore(isBusy);
  const { count: found, more, excluding, of } = tab.table!.paths!;
  const said =
    of !== undefined
      ? `${count(found)} of ${count(of)} objects have a path`
      : found === 0
      ? excluding
        ? "No path with these exclusions"
        : "No path to a GC root"
      : `${count(found)} path${found === 1 ? "" : "s"} found${more ? "" : ", no more"}`;
  return (
    <div className="wb-paths">
      {of === undefined ? (
        <button type="button" disabled={busy || !more} onClick={() => void useWorkbenchStore.getState().nextPath(tab.id)}>
          Find next path
        </button>
      ) : null}
      <span>
        {said} · {excludedWords(run?.command ?? [])} ·
      </span>
      <button
        type="button"
        className="wb-link"
        aria-haspopup="menu"
        aria-expanded={menu !== undefined}
        disabled={busy}
        onPointerDown={(event) => event.stopPropagation()}
        onClick={(event) => {
          const { left, top } = event.currentTarget.getBoundingClientRect();
          setMenu(menu ? undefined : { x: left, y: top });
        }}
      >
        change
      </button>
      {menu ? (
        <Menu at={menu} label="References to follow" onClose={() => setMenu(undefined)}>
          <PathChoices
            busy={busy}
            onPick={(flags) => {
              setMenu(undefined);
              void useWorkbenchStore.getState().exclude(tab.id, flags);
            }}
            onCustom={() => {
              setMenu(undefined);
              onCustom();
            }}
          />
        </Menu>
      ) : null}
    </div>
  );
}

function Result({ tab, histogram, dominators, onMenu, onQuery, onCustom }: ResultProps) {
  if (tab.status === "running") return <p className="wb-message">Running…</p>;
  if (tab.status === "cancelled") return <p className="wb-message">Cancelled. No result was kept.</p>;
  if (tab.status === "failed") {
    return (
      <p className="wb-message wb-bad" role="alert">
        {tab.error}
      </p>
    );
  }
  if (tab.other) return <References tab={tab} onMenu={onMenu} onQuery={onQuery} />;
  const result = (
    <ResultTable
      key={tab.table!.resultId}
      tab={tab}
      onMenu={onMenu}
      onQuery={onQuery}
      share={histogram && { of: "shallow_size", whole: histogram.heap }}
      defaultSort={
        histogram
          ? { column: "shallow_size", descending: true }
          : dominators
            ? { column: "retained_size", descending: true }
            : undefined
      }
      // The class filter of both is in the toolbar.
      unfiltered={histogram || dominators ? ["class"] : undefined}
    />
  );
  if (!tab.table!.paths) return result;
  return (
    <div className="wb-with-paths">
      {result}
      <PathsBar tab={tab} onCustom={() => onCustom?.(tab)} />
    </div>
  );
}

const DIRECTIONS = [
  { incoming: true, name: "Incoming", help: "What points at this object" },
  { incoming: false, name: "Outgoing", help: "What this object points at" },
];

/** One object's references, both ways. Using a pane makes it the tab's own. */
function References({ tab, onMenu, onQuery }: Pick<ResultProps, "tab" | "onMenu" | "onQuery">) {
  const { swap } = useWorkbenchStore.getState();
  return (
    <div className="wb-references">
      {DIRECTIONS.map(({ incoming, name, help }) => {
        const used = Boolean(tab.incoming) === incoming;
        const shown: Tab = used ? tab : { ...tab, ...tab.other! };
        const use = () => {
          if (!used) swap(tab.id);
        };
        return (
          <section key={name} aria-label={name} onPointerDownCapture={use} onKeyDownCapture={use}>
            <h2>
              {name} <span className="wb-muted">{help}</span>
            </h2>
            <ResultTable
              key={shown.table!.resultId}
              tab={shown}
              onMenu={onMenu}
              onQuery={onQuery}
              inactive={!used}
            />
          </section>
        );
      })}
    </div>
  );
}

/** Which heap of a file of several is open, and the others to open instead. */
function HeapChooser() {
  const heaps = useWorkbenchStore((state) => state.heaps);
  const navigate = useNavigate();
  const [menu, setMenu] = useState<At>();
  const [opening, setOpening] = useState<number>();
  const [failed, setFailed] = useState<string>();
  // A heap opened from a snapshot or an artifact may have no source to read again.
  const source = getRememberedDesktopHeapSource();
  if (opening !== undefined) {
    return <span role="status">Opening heap {opening}…</span>;
  }
  if (!heaps) return null;
  const { read, seconds } = heaps;
  // HotSpot records no times, so they are shown only if a file has some.
  const timed = seconds.some((at) => at > 0);

  async function choose(number: number) {
    setMenu(undefined);
    if (number === read || !source) return;
    setOpening(number);
    setFailed(undefined);
    try {
      await chooseHeap(source.sourceId, number);
      const result = await openDesktopHeapFromSource(source.sourceId, source.displayName);
      if (result.status === "ready") applyOpenedHeap(result.displayName, result.artifact, result.sourceId);
      // A failed open can close the old heap; the home page then says why.
      else if (!useArtifactStore.getState().artifact) navigate("/");
      else if (result.status === "error") setFailed(result.message);
    } catch (error) {
      setFailed(error instanceof Error ? error.message : String(error));
    } finally {
      setOpening(undefined);
    }
  }

  return (
    <>
      <button
        type="button"
        aria-haspopup="menu"
        aria-expanded={menu !== undefined}
        disabled={!source}
        onPointerDown={(event) => event.stopPropagation()}
        onClick={(event) => {
          const { left, bottom } = event.currentTarget.getBoundingClientRect();
          setMenu(menu ? undefined : { x: left, y: bottom });
        }}
      >
        Heap {read} of {seconds.length}<span aria-hidden> ⌄</span>
      </button>
      {menu ? (
        <Menu at={menu} label="Heaps of this file" onClose={() => setMenu(undefined)}>
          {seconds.map((at, index) => (
            <button key={index} type="button" role="menuitem" onClick={() => void choose(index + 1)}>
              Heap {index + 1}
              {timed ? ` at +${at.toFixed(1)} s` : ""}
              {index + 1 === read ? " (open)" : ""}
            </button>
          ))}
        </Menu>
      ) : null}
      {failed ? <span role="alert" className="wb-bad">{failed}</span> : null}
    </>
  );
}

export function Workbench() {
  const artifact = useArtifactStore((state) => state.artifact);
  const artifactName = useArtifactStore((state) => state.artifactName);
  const tabs = useWorkbenchStore((state) => state.tabs);
  const activeId = useWorkbenchStore((state) => state.activeId);
  const heap = useWorkbenchStore((state) => state.facts);
  const { activate, close, open, reset, load } = useWorkbenchStore.getState();
  const inspector = useInspector();
  // Open, with what was typed and why it failed where an address led nowhere.
  const [palette, setPalette] = useState<boolean | { text: string; error: string }>(false);
  const [asked, setAsked] = useState<Asked>();
  const recent = useWorkbenchStore((state) => state.history);
  const [history, setHistory] = useState<At>();
  const ready = Boolean(artifact) && queryBridge() !== undefined;
  const tab = tabs.find((other) => other.id === activeId);
  const { queries, error } = useQueries(ready);
  // The row menu belongs to the tab it was opened on.
  // One opened in the inspector is on the object at `address`, not on the rows.
  const [rowMenu, setRowMenu] = useState<At & { id: string; address?: string }>();
  const openRowMenu = (at: At) => setRowMenu({ ...at, id: useWorkbenchStore.getState().activeId });
  // Why something asked of the row menu was not done; the next menu clears it.
  const [said, setSaid] = useState<string>();
  useEffect(() => {
    if (rowMenu) setSaid(undefined);
  }, [rowMenu]);
  const busy = useWorkbenchStore(isBusy);
  const histogram = isHistogram(recent.find((run) => run.id === activeId));
  const dominators = isDominators(recent.find((run) => run.id === activeId));
  const merged = recent.find((run) => run.id === activeId && run.command[0] === MERGED)?.command;

  useEffect(() => {
    reset(artifact);
    if (ready) void load();
  }, [artifact, ready, reset, load]);

  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      const key = event.key.toLowerCase();
      // A browser keeps Ctrl W for itself, so Alt W closes a tab there.
      if ((event.ctrlKey || event.altKey) && key === "w") {
        event.preventDefault();
        const id = useWorkbenchStore.getState().activeId;
        close(id);
      } else if (event.altKey && (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
        event.preventDefault();
        useWorkbenchStore.getState().go(event.key === "ArrowLeft" ? -1 : 1);
      } else if (event.ctrlKey && key === "f") {
        const filter = document.querySelector<HTMLInputElement>(".wb-class-filter input, .wb-table thead input");
        if (!filter) return;
        event.preventDefault();
        filter.focus();
        filter.select();
      } else if (event.ctrlKey && key === "k") {
        event.preventDefault();
        setAsked(undefined);
        setPalette((value) => !value);
      } else if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
        const { tabs, activeId } = useWorkbenchStore.getState();
        if (!tabs.find((other) => other.id === activeId)?.selected.length) return;
        event.preventDefault();
        const row = document.querySelector('.wb-table tr[aria-selected="true"]') ?? document.querySelector(".wb-result")!;
        const { left, bottom } = row.getBoundingClientRect();
        setRowMenu({ x: left + 48, y: bottom, id: activeId });
      } else if (event.key === "Escape") {
        // With nothing open over the page, it stops the running query.
        if (!document.querySelector(".wb-over, .wb-menu")) void cancelRunning();
        setPalette(false);
        setAsked(undefined);
        setRowMenu(undefined);
        setHistory(undefined);
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [close]);

  function runOnSelection(name: string) {
    const { tabs, activeId } = useWorkbenchStore.getState();
    const from = selectedRows(tabs.find((other) => other.id === activeId));
    const query = queries.find((other) => other.name === name);
    if (from && from.objects > 0 && query && query.objects !== "none") void open(name, from.from);
  }

  /** Run `command`; one that fails leaves no tab. Gives why it failed. */
  async function tried(command: string[], from?: From) {
    const before = new Set(useWorkbenchStore.getState().tabs.map((tab) => tab.id));
    const error = await open(command, from);
    if (error === undefined) return;
    const failed = useWorkbenchStore.getState().tabs.find((tab) => tab.status === "failed" && !before.has(tab.id));
    if (failed) useWorkbenchStore.getState().discard(failed.id);
    return error;
  }

  async function openAddress(address: string) {
    const error = await tried(["list_objects", address]);
    if (error !== undefined) setPalette({ text: address, error });
  }

  /** A run from the dialog that fails leaves no tab, and asks again. */
  async function runAsked(command: string[], from: From | undefined, values: NonNullable<Asked["values"]>) {
    const request = asked!;
    setAsked(undefined);
    const { replaces } = request;
    // Asked from a tab of paths, its exclusions change where they are.
    const error = replaces
      ? await useWorkbenchStore
          .getState()
          .exclude(replaces, command.flatMap((word, at) => (word === "-excludes" ? [word, command[at + 1]!] : [])))
      : await tried(command, from);
    if (error !== undefined) setAsked({ ...request, values, error });
  }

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

  // The overview draws its table its own way.
  const table = tab?.id === OVERVIEW ? undefined : tab?.table;
  const top = table?.levels[""];
  // A tree lists only some of its rows until asked for more.
  const listed = table?.tree && !table.objects ? Math.min(table.listed[""] ?? TREE_FIRST, top!.total) : top?.total;
  return (
    <div className="wb">
      <DesktopOpenHeapMenuHandler />
      <header>
        <strong>Mnemosyne</strong>
        <span className="wb-mono">{getRememberedDesktopHeapSource()?.displayName ?? artifactName}</span>
        <HeapChooser />
        <span className="wb-muted">
          {heap
            ? `${size(Number(heap.used_heap))} heap · ${count(Number(heap.objects))} objects · ${count(Number(heap.classes))} classes`
            : `Heap size and counts ${NOT_AVAILABLE}`}
        </span>
        <button type="button" className="wb-search" aria-haspopup="dialog" onClick={() => setPalette(true)}>
          <span>Run a query</span>
          <span className="wb-mono">Ctrl K</span>
        </button>
        <Link to="/assistant" className="wb-button">
          Ask AI
        </Link>
        <Link to="/" className="wb-muted">
          Open or close
        </Link>
        <Link to="/dashboard" className="wb-muted">
          Old views
        </Link>
      </header>
      <nav className="wb-tabs" role="tablist" aria-label="Results">
        {tabs.map(({ id, title }) => (
          <div key={id} className="wb-tab" data-active={id === activeId || undefined}>
            <button type="button" role="tab" aria-selected={id === activeId} onClick={() => activate(id)}>
              {title}
            </button>
            {id === OVERVIEW ? null : (
              <button type="button" className="wb-close" aria-label={`Close ${title}`} onClick={() => close(id)}>
                ×
              </button>
            )}
          </div>
        ))}
        <button type="button" className="wb-new" aria-label="New query tab" onClick={() => setPalette(true)}>
          +
        </button>
      </nav>
      <div className="wb-body">
        <main>
          <div className="wb-toolbar">
            <History at={history} onOpenChange={setHistory} />
            {tab && histogram ? (
              <HistogramBar tab={tab} command={histogram} busy={busy} />
            ) : tab && dominators ? (
              <DominatorBar tab={tab} command={dominators} busy={busy} />
            ) : tab && merged ? (
              <MergedBar tab={tab} command={merged} busy={busy} />
            ) : (
              <span className="wb-muted">{tab?.title}</span>
            )}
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
          <div className="wb-result">
            {tab?.id === OVERVIEW ? (
              <Overview tab={tab} heap={heap} busy={busy} onMenu={openRowMenu} onQuery={runOnSelection} />
            ) : tab ? (
              <Result
                tab={tab}
                histogram={histogram && { heap: heap && Number(heap.used_heap) }}
                dominators={dominators !== undefined}
                onMenu={openRowMenu}
                onQuery={runOnSelection}
                onCustom={(tab) => {
                  const run = recent.find((other) => other.id === tab.id);
                  const query = queries.find((other) => other.name === run?.command[0]);
                  // The object of the paths, by its address; a merged set, as it was first given.
                  const from = query?.name === MERGED ? run!.from : undefined;
                  const address = tab.table!.levels[""]?.chunks[0]?.[0]?.subject;
                  const named = query?.name === MERGED ? (from?.subject ?? run!.command[1]) : address;
                  if (query && named) setAsked({ query, from, named, replaces: tab.id });
                }}
              />
            ) : null}
          </div>
        </main>
        {inspector.open ? (
          <Inspector
            tab={tab}
            width={inspector.width}
            onResize={inspector.resize}
            onMenu={(at, address) => setRowMenu({ ...at, id: activeId, address })}
            onOpen={(address) => void openAddress(address)}
          />
        ) : null}
      </div>
      <footer>
        {table ? (
          <span>
            {count(listed!)} of {count(table.allRows)} rows
          </span>
        ) : null}
        {tab?.table && tab.selected.length > 0 ? <span className="wb-strong">{selectionSummary(tab)}</span> : null}
        {said ? <span role="alert">{said}</span> : null}
        <RunningStatus />
      </footer>
      {rowMenu && tab && rowMenu.id === tab.id && (rowMenu.address || (tab.table && tab.selected.length > 0)) ? (
        <RowMenu
          at={rowMenu}
          // A query is offered only when the rows stand for as much as it needs.
          groups={(() => {
            const taking = (objects: number) =>
              queries.filter((query) => {
                if (query.objects === "one") return objects === 1;
                return query.objects === "optional" || (query.objects === "required" && objects > 0);
              });
            if (rowMenu.address) return [{ queries: taking(1), dominated: false }];
            const { objects, dominated } = selectionTotals(tab);
            const other = tab.table!.otherSet;
            if (!other) return [{ queries: taking(objects), dominated: false }];
            // Rows with two sets are offered each by its name.
            return [
              {
                label: tab.table!.paths ? "These objects" : "Dominating objects",
                queries: objects > 0 ? taking(objects) : [],
                dominated: false,
              },
              { label: other, queries: taking(dominated), dominated: true },
            ].filter((group) => group.queries.length > 0);
          })()}
          busy={busy}
          onRun={(query, flags, dominated) => {
            const { address } = rowMenu;
            const selection = address === undefined ? selectedRows(tab)! : undefined;
            if (selection && dominated) {
              const through = tab.table!.paths ? "reached through" : "dominated by";
              selection.from = { ...selection.from, dominated, subject: `${through} ${selection.from.subject}` };
              selection.objects = selectionTotals(tab).dominated;
            }
            const of = selection?.from ?? address!;
            const store = useWorkbenchStore.getState();
            // Of one object, both directions are shown, as the design has them.
            if (query === "list_objects" && (selection?.objects ?? 1) === 1) {
              void store.references(of, flags.length > 0);
            } else if (typeof of === "string") void open([query, of, ...flags]);
            else void open([query, ...flags], of);
          }}
          onCustom={(name, dominated) => {
            const { address } = rowMenu;
            const query = queries.find((other) => other.name === name)!;
            const selection = address === undefined ? selectedRows(tab)! : undefined;
            if (selection && dominated) selection.from = { ...selection.from, dominated };
            const totals = selection && selectionTotals(tab);
            const objects = (dominated ? totals?.dominated : totals?.objects) ?? 1;
            setAsked({ query, from: selection?.from, named: selection?.named ?? address, objects });
          }}
          copy={
            rowMenu.address
              ? undefined
              : {
                  table: tab.table!,
                  rows: tab.selected,
                  command: recent.find((run) => run.id === tab.id)?.command ?? [],
                  objects: selectionTotals(tab).objects,
                  said: setSaid,
                }
          }
          onClose={() => setRowMenu(undefined)}
        />
      ) : null}
      {palette ? (
        <Palette
          queries={queries}
          error={error}
          initial={typeof palette === "object" ? palette : undefined}
          busy={busy}
          selection={selectedRows(tab)}
          recent={recent.slice(0, 3)}
          onRun={(command, from) => void open(command, from)}
          onArguments={(query, from) => {
            const { named, objects } = (from && selectedRows(tab)) || {};
            setAsked({ query, from, named, objects });
          }}
          onAddress={(address) => void openAddress(address)}
          onReopen={(run) => void useWorkbenchStore.getState().reopen(run)}
          onClose={() => setPalette(false)}
        />
      ) : null}
      {asked ? (
        <ArgumentDialog
          key={asked.query.name}
          asked={asked}
          busy={busy}
          onRun={(command, from, values) => void runAsked(command, from, values)}
          onClose={() => setAsked(undefined)}
        />
      ) : null}
    </div>
  );
}

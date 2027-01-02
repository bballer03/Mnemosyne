import { create } from "zustand";

import { useInvestigationStore } from "../features/investigation/investigation-store";
import { createOperationId, isOperationCancelledError } from "../host/operation-protocol";
import { cancelOperation } from "../host/tauri-bridge";
import { sentenceCase } from "./format";
import { firstRun, MERGED, openPaths, PATHS, pathsTitle, withArguments, withPaths } from "./paths";
import { queryBridge, type QueryCell, type RetainedRow, type SelectedRows, type Heaps } from "./query-client";
import {
  CHUNK,
  message,
  newTable,
  rearranged,
  rowsInput,
  withRetained,
  type Arrange,
  type Selected,
  type Table,
} from "./table";

export const OVERVIEW = "overview";

export type Tab = {
  /** For a query of the whole heap its name, which selects its open tab. */
  id: string;
  /** The query, and what the rows it ran on are called. */
  title: string;
  /** The overview waits until there is a heap to ask about. */
  status: "waiting" | "running" | "done" | "failed" | "cancelled";
  table?: Table;
  error?: string;
  /** Selected rows, the last selected one last. */
  selected: Selected[];
  /** The second result of a tab of both directions; `table` is the one used last. */
  other?: { table: Table; selected: Selected[] };
  /** Whether `table` of such a tab is the incoming one. */
  incoming?: boolean;
  /**
   * Set while a tab that has a result runs again, to the number of that run. A
   * filter or a selection makes a new object of the tab, so the answer finds it
   * by this.
   */
  asking?: number;
};

/** A sort or filter the host has not answered yet. */
export type Arranging = { operationId: string; asked: string; label: "Sorting" | "Filtering" };

/** The rows a query runs on, and a few words that name them. */
export type From = SelectedRows & { subject: string };

/** A query that was run, to show or run again. */
/** `command` is the words of `run`: the query, its objects and its `-flag`s. */
/** `both`: the command is also run with `-inbound`, and the tab shows the two. */
export type Run = { id: string; title: string; command: string[]; from?: From; both?: boolean };

/** The arguments of `histogram` that make it a tree, and what each groups by. */
export const GROUPINGS = [
  { flag: undefined, label: "Class" },
  { flag: "-by_package", label: "Package" },
  { flag: "-by_superclass", label: "Superclass" },
  { flag: "-by_class_loader", label: "Class loader" },
] as const;

/** The same of `dominator_tree`. */
export const DOMINATOR_GROUPINGS = [
  { flag: undefined, label: "Objects" },
  { flag: "-by_class", label: "Class" },
  { flag: "-by_package", label: "Package" },
  { flag: "-by_class_loader", label: "Class loader" },
] as const;

const groupingOf = (word: string) =>
  [...GROUPINGS, ...DOMINATOR_GROUPINGS].find((grouping) => grouping.flag === word);

/** A closed result with more rows than this is dropped, not kept for history. */
const KEEP_ROWS = 1_000_000;

/** The row of `heap_dump_overview`, by column name. */
export type HeapFacts = Record<string, QueryCell>;

/** The first tab, which is always there: its table is the biggest objects. */
const overview = (): Tab => ({ id: OVERVIEW, title: "Overview", status: "waiting", selected: [] });

type WorkbenchState = {
  /** The open artifact. Results number the objects of one heap. */
  heap: unknown;
  tabs: Tab[];
  activeId: string;
  /** What was run on this heap, newest first. */
  history: Run[];
  /** The results of closed tabs, by id. */
  closed: Record<string, Tab>;
  /** The tabs shown, oldest first, and where Back and Forward are in it. */
  visits: string[];
  at: number;
  facts?: HeapFacts;
  /** The heaps to choose from, if the file holds several. */
  heaps?: Heaps;
  /** Retained sizes are measured, not estimated. */
  exact: boolean;
  /** The retained sizes being worked out now: rows done, of how many. */
  calculating?: { done: number; of: number; stopped?: boolean };
  /** By result id. It does not make the workbench busy: a click must not be lost to it. */
  arranging: Record<string, Arranging>;
  /** Stop every sort and filter that is being worked out, and keep the rows as they are. */
  cancelArranging: () => void;
  /** Column widths the user set, by column name. */
  widths: Record<string, number>;
  reset: (heap: unknown) => void;
  /** Ask what the overview shows, once for each heap. */
  load: () => Promise<void>;
  /** Open what the one object of `from` references and what references it. */
  references: (of: From | string, inbound: boolean) => Promise<string | undefined>;
  /** Use the other result of a tab of both directions. */
  swap: (id: string) => void;
  /** Every run on selected rows has a tab of its own. Gives why a run failed. */
  open: (command: string | string[], from?: From) => Promise<string | undefined>;
  /** Show a query of the history, running it only if its result is gone. */
  reopen: (run: Run) => Promise<string | undefined>;
  /** Show a tab's query grouped another way, in the tab's place. */
  regroup: (id: string, flag: string | undefined) => void;
  /** Run a tab's query again with other words, in its place. */
  rerun: (id: string, command: string[]) => void;
  /** Find one path more to the GC roots, in the tab that has them. */
  nextPath: (id: string) => Promise<unknown>;
  /** Search a tab's paths again under other exclusions, in its place. */
  exclude: (id: string, excludes: string[]) => Promise<string | undefined>;
  /** Drop the tab of a run that gave nothing, and go back to the tab before. */
  discard: (id: string) => void;
  activate: (id: string) => void;
  /** Back (-1) or forward (1) through the tabs shown that are still open. */
  go: (step: 1 | -1) => void;
  close: (id: string) => void;
  select: (id: string, selected: Selected[]) => void;
  changeTable: (resultId: string, change: (table: Table) => Table) => void;
  /** Sort and filter anew. `column` is the box that says why it cannot be done. */
  arrange: (id: string, arrange: Arrange, column: string) => Promise<void>;
  resize: (column: string, width: number) => void;
  toggleExact: () => void;
  /** Work out the retained size of the rows at `paths` of a tab. */
  calculate: (id: string, paths: number[][]) => Promise<void>;
  /** Ask for no more rows; the one being worked on is cancelled apart. */
  stopCalculating: () => void;
  /** The histogram in which the palette looks for classes: made once a heap. */
  classes?: Promise<string>;
  heapClasses: () => Promise<string>;
  /** After a failure, so that it is asked for again. */
  forgetClasses: () => void;
};

/** One query or calculation runs at a time. */
export function isBusy({ tabs, calculating }: Pick<WorkbenchState, "tabs" | "calculating">): boolean {
  return calculating !== undefined || runningTab(tabs) !== undefined;
}

export function runningTab(tabs: Tab[]): Tab | undefined {
  return tabs.find((tab) => tab.status === "running");
}

/** Where Back (-1) or Forward (1) goes: an index into `visits`. */
export function visitAt(
  { visits, at, tabs, activeId }: Pick<WorkbenchState, "visits" | "at" | "tabs" | "activeId">,
  step: 1 | -1,
): number | undefined {
  for (let next = at + step; next >= 0 && next < visits.length; next += step) {
    const id = visits[next]!;
    if (id !== activeId && (id === OVERVIEW || tabs.some((tab) => tab.id === id))) return next;
  }
  return undefined;
}

function release(resultId: string) {
  // The host has dropped it already when the heap is gone.
  void queryBridge()?.closeQueryResult(resultId).catch(() => undefined);
}

/** How a run that gave no result ended. */
function outcome(error: unknown): Pick<Tab, "status" | "error"> {
  const cancelled =
    isOperationCancelledError(error) ||
    useInvestigationStore.getState().activeOperation?.status === "cancelling";
  return cancelled ? { status: "cancelled" } : { status: "failed", error: message(error) };
}

function cancel(operationId: string) {
  // One that has ended meanwhile is not there to cancel.
  void cancelOperation(operationId).catch(() => undefined);
}

let runs = 0;

const TITLE_CHARS = 48;

/** The query, then what it ran on: class names without their packages. */
function titleOf([query, ...args]: string[], from?: From): string {
  const on = from ? [from.subject] : [];
  const paths = query === PATHS || query === MERGED;
  const own = paths ? pathsTitle(args) : args;
  const words = own.map((word) => {
    if (word === "-inbound") return "incoming";
    if (word === "-skip") return "skip";
    if (word === "-x") return "excluding";
    if (word === "-f") return "only through";
    if (word === "") return "nothing";
    if (word.startsWith("(")) return word;
    const grouping = groupingOf(word);
    if (grouping) return `by ${grouping.label.toLowerCase()}`;
    return /^[\w$.\[\]]+$/.test(word) ? word.slice(word.lastIndexOf(".") + 1) : word;
  });
  const title = [sentenceCase(query!), ...on, ...words].join(" ");
  // Paths and retained sets say which references they leave out, at the end.
  const leftOut = paths || args.includes("-x") || args.includes("-f");
  const room = leftOut ? TITLE_CHARS + 48 : TITLE_CHARS;
  return title.length > room ? `${title.slice(0, room)}…` : title;
}

export const useWorkbenchStore = create<WorkbenchState>((set, get) => {
  const update = (id: string, change: Partial<Tab>) =>
    set({ tabs: get().tabs.map((tab) => (tab.id === id ? { ...tab, ...change } : tab)) });

  const show = (id: string) => {
    const { activeId, visits, at } = get();
    if (id === activeId) return;
    set({ activeId: id, visits: [...visits.slice(0, at + 1), id], at: at + 1 });
  };

  const fresh = () => ({
    tabs: [overview()],
    activeId: OVERVIEW,
    history: [],
    closed: {},
    visits: [OVERVIEW],
    at: 0,
    arranging: {},
    classes: undefined,
  });

  /**
   * The paths of a tab searched again: for one more, or with `excludes` (the
   * `-excludes` arguments of the run) for the first under other exclusions.
   */
  const repath = async (id: string, excludes?: string[]) => {
    const bridge = queryBridge();
    const { heap, tabs, history } = get();
    const before = tabs.find((tab) => tab.id === id);
    const run = history.find((other) => other.id === id);
    const table = before?.table;
    // The object by its address: the rows it was chosen from may be gone.
    const address = table?.levels[""]?.chunks[0]?.[0]?.subject;
    if (!bridge || !before || !run || !table?.paths || !address || isBusy(get())) return;
    const kept = run.command.flatMap((word, at) => (word === "-excludes" ? [word, run.command[at + 1]!] : []));
    const words = [PATHS, address, ...(excludes ?? kept)];
    const command = withPaths(words, excludes ? 1 : table.paths.count + 1);
    const turn = (runs += 1);
    const tab: Tab = { ...before, status: "running", asking: turn };
    /** The tab as it is now, unless it was closed or the heap replaced. */
    const now = () => (get().heap === heap ? get().tabs.find((other) => other.asking === turn) : undefined);
    const put = (next: Tab) =>
      set({
        tabs: get().tabs.map((other) =>
          other.asking === turn ? { ...next, status: "done", asking: undefined } : other,
        ),
      });
    set({ tabs: tabs.map((other) => (other === before ? tab : other)) });
    let resultId: string | undefined;
    try {
      const page = await bridge.runQuery(command);
      resultId = page.resultId;
      // Under other exclusions these are other paths, so nothing stays shut.
      const paths = await openPaths(bridge, newTable(page), excludes ? undefined : table);
      const shown = now();
      if (!shown) {
        release(resultId);
        return;
      }
      release(table.resultId);
      const done = { ...shown, table: paths.table, selected: paths.selected ? [paths.selected] : shown.selected };
      if (!excludes) {
        put(done);
        return;
      }
      // Another run, so the tab has its name; the words that ran the old one open it again.
      runs += 1;
      const next = `${command.join(" ")} ${runs}`;
      // The tab is named by the object, whatever it was first run on.
      const name = String(paths.table.levels[""]!.chunks[0]![0]!.cells[1]);
      const title = titleOf(
        command.filter((word) => word !== address),
        { resultId: "", rows: [], subject: name.slice(name.lastIndexOf(".") + 1) },
      );
      const renamed = (other: string) => (other === id ? next : other);
      put({ ...done, id: next, title });
      set({
        history: get().history.map((other) => (other.id === id ? { id: next, title, command } : other)),
        visits: get().visits.map(renamed),
        activeId: renamed(get().activeId),
      });
    } catch (error) {
      if (resultId) release(resultId);
      // The paths found already stay; a failure is said beside them.
      const ended = outcome(error);
      const shown = now();
      // A failed change of exclusions is the dialog's to say.
      if (shown) put(ended.error && !excludes ? { ...shown, table: { ...shown.table!, loadError: ended.error } } : shown);
      return ended.error;
    }
  };

  return {
    heap: undefined,
    ...fresh(),
    widths: {},
    exact: false,
    toggleExact: () => set({ exact: !get().exact }),
    heapClasses: () => {
      const held = get().classes ?? queryBridge()!.heapClasses().then((page) => page.resultId);
      set({ classes: held });
      return held;
    },
    forgetClasses: () => set({ classes: undefined }),
    stopCalculating: () => {
      const { calculating } = get();
      if (calculating) set({ calculating: { ...calculating, stopped: true } });
    },
    calculate: async (id, paths) => {
      const bridge = queryBridge();
      const { heap, exact, tabs } = get();
      const resultId = tabs.find((tab) => tab.id === id)?.table?.resultId;
      if (!bridge || !resultId || paths.length === 0 || isBusy(get())) return;
      set({ calculating: { done: 0, of: paths.length } });
      // Each measured size is a walk of the heap, so they are asked one by one
      // and shown as they come. One walk estimates them all.
      const batches = exact ? paths.map((path) => [path]) : [paths];
      const write = (change: Partial<Table> | undefined, found: RetainedRow[]) =>
        set({
          tabs: get().tabs.map((tab) => {
            if (tab.table?.resultId !== resultId) return tab;
            const written = withRetained(tab.table, tab.selected, found);
            return { ...tab, table: { ...written.table, ...change }, selected: written.selected };
          }),
        });
      try {
        for (const batch of batches) {
          const now = get().calculating;
          if (!now || now.stopped || get().heap !== heap) break;
          const found = await bridge.calculateRetained(resultId, batch, exact);
          write(undefined, found);
          set({ calculating: { ...get().calculating!, done: now.done + batch.length } });
        }
      } catch (error) {
        if (outcome(error).status !== "cancelled") write({ loadError: message(error) }, []);
      }
      set({ calculating: undefined });
      // Sorted or filtered by these sizes, the rows are now to be arranged anew.
      const table = get().tabs.find((tab) => tab.table?.resultId === resultId)?.table;
      if (table && (table.sort?.column === "retained_size" || "retained_size" in table.filters)) {
        await get().arrange(id, { sort: table.sort, filters: table.filters }, "retained_size");
      }
    },
    reset: (heap) => {
      if (heap !== get().heap) set({ heap, ...fresh(), facts: undefined, heaps: undefined });
    },
    load: async () => {
      const bridge = queryBridge();
      const { heap, tabs } = get();
      const first = tabs[0]!;
      if (!bridge || first.status !== "waiting") return;
      const tab: Tab = { ...first, status: "running" };
      set({ tabs: [tab, ...tabs.slice(1)] });
      const wanted = () => get().heap === heap && get().tabs.includes(tab);
      try {
        const told = await bridge.runQuery(["heap_dump_overview"]);
        release(told.resultId);
        if (!wanted()) return;
        const { cells } = told.rows[0]!;
        set({
          facts: Object.fromEntries(told.columns.map((column, at) => [column.name, cells[at]!])),
          heaps: told.heaps ?? undefined,
        });
        const biggest = await bridge.runQuery(["biggest_objects"]);
        if (!wanted()) {
          release(biggest.resultId);
          return;
        }
        update(OVERVIEW, { status: "done", table: newTable(biggest) });
      } catch (error) {
        if (!wanted()) return;
        update(OVERVIEW, outcome(error));
      }
    },
    references: (of, inbound) => {
      runs += 1;
      const from = typeof of === "string" ? undefined : of;
      return get().reopen({
        id: `references ${runs}${inbound ? " inbound" : ""}`,
        title: `References ${typeof of === "string" ? of : of.subject}`.slice(0, TITLE_CHARS),
        command: from ? ["list_objects"] : ["list_objects", of as string],
        from,
        both: true,
      });
    },
    swap: (id) => {
      const tab = get().tabs.find((tab) => tab.id === id);
      if (!tab?.table || !tab.other) return;
      const { table, selected, other } = tab;
      update(id, { table: other.table, selected: other.selected, other: { table, selected }, incoming: !tab.incoming });
    },
    open: (command, from) => {
      const words = typeof command === "string" ? [command] : command;
      const line = words.join(" ");
      const id = from ? `${line} ${(runs += 1)}` : line;
      return get().reopen({ id, title: titleOf(words, from), command: words, from });
    },
    reopen: async (run) => {
      const { id, title, command, from, both } = run;
      const bridge = queryBridge();
      const { heap, tabs, closed, history } = get();
      const open = tabs.find((tab) => tab.id === id);
      if (open && (open.status === "done" || open.status === "running")) {
        show(id);
        return;
      }
      const latest = [run, ...history.filter((other) => other.id !== id)];
      const kept = closed[id];
      if (kept) {
        const { [id]: _, ...rest } = closed;
        set({ tabs: [...tabs, kept], closed: rest, history: latest });
        show(id);
        return;
      }
      // One query at a time: the progress and Cancel belong to one operation.
      if (!bridge || isBusy(get())) return;
      const tab: Tab = { id, title, status: "running", selected: [] };
      set({
        tabs: open ? tabs.map((other) => (other.id === id ? tab : other)) : [...tabs, tab],
        history: latest,
      });
      show(id);
      // The tab may be closed, or the heap replaced, before the answer comes.
      const wanted = () => get().heap === heap && get().tabs.includes(tab);
      try {
        const rows = from && { resultId: from.resultId, rows: from.rows, dominated: from.dominated };
        const page = await bridge.runQuery(firstRun(command), rows);
        if (!wanted()) {
          release(page.resultId);
          return;
        }
        if (command[0] === PATHS) {
          const paths = await openPaths(bridge, newTable(page));
          if (!wanted()) {
            release(page.resultId);
            return;
          }
          update(id, { status: "done", table: paths.table, selected: paths.selected ? [paths.selected] : [] });
          return;
        }
        if (!both) {
          update(id, { status: "done", table: newTable(page) });
          return;
        }
        const turned = await bridge.runQuery([...command, "-inbound"], rows).catch((error) => {
          release(page.resultId);
          throw error;
        });
        if (!wanted()) {
          release(page.resultId);
          release(turned.resultId);
          return;
        }
        // The one object is shown open, so that both directions are there to see.
        const opened = (table: Table) => ({
          ...table,
          open: Object.fromEntries(table.levels[""]!.chunks[0]!.map((row) => [String(row.id), true])),
        });
        const incoming = id.endsWith(" inbound");
        const [first, second] = [opened(newTable(page)), opened(newTable(turned))];
        update(id, {
          status: "done",
          table: incoming ? second : first,
          other: { table: incoming ? first : second, selected: [] },
          incoming,
        });
      } catch (error) {
        if (!wanted()) return;
        const ended = outcome(error);
        update(id, ended);
        return ended.error;
      }
    },
    regroup: (id, flag) => {
      const run = get().history.find((other) => other.id === id);
      if (!run) return;
      const command = run.command.filter((word) => !groupingOf(word));
      if (flag) command.push(flag);
      get().rerun(id, command);
    },
    rerun: (id, command) => {
      const run = get().history.find((other) => other.id === id);
      if (!run) return;
      // Runs on selected rows are numbered; the number stays with the tab.
      const number = run.from ? ` ${id.slice(id.lastIndexOf(" ") + 1)}` : "";
      const next = `${command.join(" ")}${number}`;
      if (next === id) return;
      const at = get().tabs.findIndex((tab) => tab.id === id);
      void get().reopen({ id: next, title: titleOf(command, run.from), command, from: run.from });
      const tabs = get().tabs.slice();
      const moved = tabs.findIndex((tab) => tab.id === next);
      if (moved < 0) return;
      tabs.splice(at, 0, ...tabs.splice(moved, 1));
      set({ tabs });
      get().close(id);
    },
    nextPath: (id) => repath(id),
    exclude: (id, excludes) => {
      const command = get().history.find((run) => run.id === id)?.command;
      if (command?.[0] !== MERGED) return repath(id, excludes);
      get().rerun(id, withArguments(command, "excludes", excludes));
      return Promise.resolve(undefined);
    },
    discard: (id) => {
      const { visits, at, tabs } = get();
      const before = visits[at - 1];
      get().close(id);
      set({ history: get().history.filter((run) => run.id !== id) });
      if (before === OVERVIEW || tabs.some((tab) => tab.id === before && tab.id !== id)) {
        set({ activeId: before!, visits: visits.slice(0, at), at: at - 1 });
      }
    },
    activate: show,
    go: (step) => {
      const at = visitAt(get(), step);
      if (at !== undefined) set({ at, activeId: get().visits[at]! });
    },
    close: (id) => {
      const { tabs, activeId, closed } = get();
      const at = tabs.findIndex((tab) => tab.id === id);
      if (at < 0 || id === OVERVIEW) return;
      const tab = tabs[at]!;
      const { table } = tab;
      const keep = table !== undefined && table.allRows <= KEEP_ROWS;
      const rest = tabs.filter((tab) => tab.id !== id);
      // A tab closed while it runs again keeps the result it had, and drops the answer.
      const stays: Tab = tab.asking === undefined ? tab : { ...tab, status: "done", asking: undefined };
      set({
        tabs: rest,
        activeId: activeId === id ? (rest[at]?.id ?? rest[at - 1]?.id ?? OVERVIEW) : activeId,
        closed: keep ? { ...closed, [id]: stays } : closed,
      });
      if (table && !keep) {
        release(table.resultId);
        if (tab.other) release(tab.other.table.resultId);
      }
    },
    select: (id, selected) => update(id, { selected }),
    changeTable: (resultId, change) =>
      set({
        tabs: get().tabs.map((tab) => {
          if (tab.table?.resultId === resultId) return { ...tab, table: change(tab.table) };
          if (tab.other?.table.resultId !== resultId) return tab;
          return { ...tab, other: { ...tab.other, table: change(tab.other.table) } };
        }),
      }),
    arrange: async (id, arrange, column) => {
      const table = get().tabs.find((tab) => tab.id === id)?.table;
      const bridge = queryBridge();
      if (!table || !bridge) return;
      const { resultId } = table;
      const asked = JSON.stringify(arrange);
      const before = get().arranging[resultId];
      // Enter in a filter box and then leaving it ask for the same rows twice.
      if (before?.asked === asked) return;
      // Only the last sort or filter asked of a result counts.
      if (before) cancel(before.operationId);
      const operationId = createOperationId();
      const label = JSON.stringify(arrange.filters) === JSON.stringify(table.filters) ? "Sorting" : "Filtering";
      set({ arranging: { ...get().arranging, [resultId]: { operationId, asked, label } } });
      const last = () => get().arranging[resultId]?.operationId === operationId;
      const answered = () => {
        const { [resultId]: _, ...rest } = get().arranging;
        set({ arranging: rest });
      };
      try {
        const page = await bridge.getQueryRows(rowsInput(table, arrange, [], 0, CHUNK), operationId);
        if (!last()) return;
        answered();
        get().changeTable(resultId, (now) => rearranged(now, arrange, page));
      } catch (error) {
        if (!last()) return;
        answered();
        const filterError = { column, message: message(error) };
        get().changeTable(resultId, (now) => ({ ...now, filterError }));
      }
    },
    cancelArranging: () => {
      const { arranging, changeTable } = get();
      set({ arranging: {} });
      for (const [resultId, { operationId }] of Object.entries(arranging)) {
        cancel(operationId);
        // The filter boxes go back to what the rows shown were filtered by.
        changeTable(resultId, (now) => ({ ...now, cancelled: (now.cancelled ?? 0) + 1 }));
      }
    },
    resize: (column, width) => set({ widths: { ...get().widths, [column]: Math.max(48, width) } }),
  };
});

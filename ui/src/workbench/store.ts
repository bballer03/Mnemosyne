import { create } from "zustand";

import { useInvestigationStore } from "../features/investigation/investigation-store";
import { isOperationCancelledError } from "../host/operation-protocol";
import { sentenceCase } from "./format";
import { queryBridge, type SelectedRows } from "./query-client";
import {
  CHUNK,
  message,
  newTable,
  rearranged,
  rowsInput,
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
  status: "running" | "done" | "failed" | "cancelled";
  table?: Table;
  error?: string;
  /** Selected rows, the last selected one last. */
  selected: Selected[];
};

/** The rows a query runs on, and a few words that name them. */
export type From = SelectedRows & { subject: string };

/** A query that was run, to show or run again. */
export type Run = { id: string; title: string; query: string; from?: From };

/** A closed result with more rows than this is dropped, not kept for history. */
const KEEP_ROWS = 1_000_000;

export type HeapFacts = { usedBytes: number; objects: number; classes: number };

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
  /** Column widths the user set, by column name. */
  widths: Record<string, number>;
  reset: (heap: unknown) => void;
  /** Every run on selected rows has a tab of its own. */
  open: (query: string, from?: From) => Promise<void>;
  /** Show a query of the history, running it only if its result is gone. */
  reopen: (run: Run) => Promise<void>;
  activate: (id: string) => void;
  /** Back (-1) or forward (1) through the tabs shown that are still open. */
  go: (step: 1 | -1) => void;
  close: (id: string) => void;
  select: (id: string, selected: Selected[]) => void;
  changeTable: (resultId: string, change: (table: Table) => Table) => void;
  /** Sort and filter anew. `column` is the box that says why it cannot be done. */
  arrange: (id: string, arrange: Arrange, column: string) => Promise<void>;
  resize: (column: string, width: number) => void;
};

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

/** Only the last sort or filter asked of a result counts. */
const asked = new Map<string, number>();

let runs = 0;

export const useWorkbenchStore = create<WorkbenchState>((set, get) => {
  const update = (id: string, change: Partial<Tab>) =>
    set({ tabs: get().tabs.map((tab) => (tab.id === id ? { ...tab, ...change } : tab)) });

  const show = (id: string) => {
    const { activeId, visits, at } = get();
    if (id === activeId) return;
    set({ activeId: id, visits: [...visits.slice(0, at + 1), id], at: at + 1 });
  };

  const fresh = () => ({
    tabs: [],
    activeId: OVERVIEW,
    history: [],
    closed: {},
    visits: [OVERVIEW],
    at: 0,
  });

  return {
    heap: undefined,
    ...fresh(),
    widths: {},
    reset: (heap) => {
      if (heap !== get().heap) set({ heap, ...fresh(), facts: undefined });
    },
    open: async (query, from) => {
      const id = from ? `${query} ${(runs += 1)}` : query;
      const title = from ? `${sentenceCase(query)} ${from.subject}` : sentenceCase(query);
      await get().reopen({ id, title, query, from });
    },
    reopen: async (run) => {
      const { id, title, query, from } = run;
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
      if (!bridge || runningTab(tabs)) return;
      const tab: Tab = { id, title, status: "running", selected: [] };
      set({
        tabs: open ? tabs.map((other) => (other.id === id ? tab : other)) : [...tabs, tab],
        history: latest,
      });
      show(id);
      // The tab may be closed, or the heap replaced, before the answer comes.
      const wanted = () => get().heap === heap && get().tabs.includes(tab);
      try {
        const page = await bridge.runQuery([query], from && { resultId: from.resultId, rows: from.rows });
        if (!wanted()) {
          release(page.resultId);
          return;
        }
        // Only a histogram of the whole heap counts the heap.
        if (query === "histogram" && !from) {
          set({
            facts: {
              usedBytes: page.totals.shallow_size,
              objects: page.totals.objects,
              classes: page.totalRows,
            },
          });
        }
        update(id, { status: "done", table: newTable(page) });
      } catch (error) {
        if (!wanted()) return;
        const cancelled =
          isOperationCancelledError(error) ||
          useInvestigationStore.getState().activeOperation?.status === "cancelling";
        update(
          id,
          cancelled
            ? { status: "cancelled" }
            : { status: "failed", error: error instanceof Error ? error.message : String(error) },
        );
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
      if (at < 0) return;
      const tab = tabs[at]!;
      const { table } = tab;
      const keep = table !== undefined && table.allRows <= KEEP_ROWS;
      const rest = tabs.filter((tab) => tab.id !== id);
      set({
        tabs: rest,
        activeId: activeId === id ? (rest[at]?.id ?? rest[at - 1]?.id ?? OVERVIEW) : activeId,
        closed: keep ? { ...closed, [id]: tab } : closed,
      });
      if (table && !keep) release(table.resultId);
    },
    select: (id, selected) => update(id, { selected }),
    changeTable: (resultId, change) =>
      set({
        tabs: get().tabs.map((tab) =>
          tab.table?.resultId === resultId ? { ...tab, table: change(tab.table) } : tab,
        ),
      }),
    arrange: async (id, arrange, column) => {
      const table = get().tabs.find((tab) => tab.id === id)?.table;
      const bridge = queryBridge();
      if (!table || !bridge) return;
      const turn = (asked.get(table.resultId) ?? 0) + 1;
      asked.set(table.resultId, turn);
      const last = () => asked.get(table.resultId) === turn;
      try {
        const page = await bridge.getQueryRows(rowsInput(table, arrange, [], 0, CHUNK));
        if (last()) get().changeTable(table.resultId, (now) => rearranged(now, arrange, page));
      } catch (error) {
        if (!last()) return;
        const filterError = { column, message: message(error) };
        get().changeTable(table.resultId, (now) => ({ ...now, filterError }));
      }
    },
    resize: (column, width) => set({ widths: { ...get().widths, [column]: Math.max(48, width) } }),
  };
});

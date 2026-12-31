import { create } from "zustand";

import { useInvestigationStore } from "../features/investigation/investigation-store";
import { isOperationCancelledError } from "../host/operation-protocol";
import { queryBridge } from "./query-client";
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
  /** The query as typed; the same one selects its open tab. */
  id: string;
  status: "running" | "done" | "failed" | "cancelled";
  table?: Table;
  error?: string;
  /** Selected rows, the last selected one last. */
  selected: Selected[];
};

export type HeapFacts = { usedBytes: number; objects: number; classes: number };

type WorkbenchState = {
  /** The open artifact. Results number the objects of one heap. */
  heap: unknown;
  tabs: Tab[];
  activeId: string;
  facts?: HeapFacts;
  /** Column widths the user set, by column name. */
  widths: Record<string, number>;
  reset: (heap: unknown) => void;
  open: (query: string) => Promise<void>;
  activate: (id: string) => void;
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

function release(resultId: string) {
  // The host has dropped it already when the heap is gone.
  void queryBridge()?.closeQueryResult(resultId).catch(() => undefined);
}

/** Only the last sort or filter asked of a result counts. */
const asked = new Map<string, number>();

export const useWorkbenchStore = create<WorkbenchState>((set, get) => {
  const update = (id: string, change: Partial<Tab>) =>
    set({ tabs: get().tabs.map((tab) => (tab.id === id ? { ...tab, ...change } : tab)) });

  return {
    heap: undefined,
    tabs: [],
    activeId: OVERVIEW,
    widths: {},
    reset: (heap) => {
      if (heap !== get().heap) set({ heap, tabs: [], activeId: OVERVIEW, facts: undefined });
    },
    open: async (query) => {
      const bridge = queryBridge();
      const { heap, tabs } = get();
      const open = tabs.find((tab) => tab.id === query);
      if (open && (open.status === "done" || open.status === "running")) {
        set({ activeId: query });
        return;
      }
      // One query at a time: the progress and Cancel belong to one operation.
      if (!bridge || runningTab(tabs)) return;
      const tab: Tab = { id: query, status: "running", selected: [] };
      set({
        activeId: query,
        tabs: open ? tabs.map((other) => (other.id === query ? tab : other)) : [...tabs, tab],
      });
      // The tab may be closed, or the heap replaced, before the answer comes.
      const wanted = () => get().heap === heap && get().tabs.includes(tab);
      try {
        const page = await bridge.runQuery([query]);
        if (!wanted()) {
          release(page.resultId);
          return;
        }
        // Only a histogram of the whole heap counts the heap.
        if (query === "histogram") {
          set({
            facts: {
              usedBytes: page.totals.shallow_size,
              objects: page.totals.objects,
              classes: page.totalRows,
            },
          });
        }
        update(query, { status: "done", table: newTable(page) });
      } catch (error) {
        if (!wanted()) return;
        const cancelled =
          isOperationCancelledError(error) ||
          useInvestigationStore.getState().activeOperation?.status === "cancelling";
        update(
          query,
          cancelled
            ? { status: "cancelled" }
            : { status: "failed", error: error instanceof Error ? error.message : String(error) },
        );
      }
    },
    activate: (activeId) => set({ activeId }),
    close: (id) => {
      const { tabs, activeId } = get();
      const at = tabs.findIndex((tab) => tab.id === id);
      if (at < 0) return;
      const { table } = tabs[at];
      const rest = tabs.filter((tab) => tab.id !== id);
      set({
        tabs: rest,
        activeId: activeId === id ? (rest[at]?.id ?? rest[at - 1]?.id ?? OVERVIEW) : activeId,
      });
      if (table) release(table.resultId);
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

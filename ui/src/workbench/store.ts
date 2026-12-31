import { create } from "zustand";

import { useInvestigationStore } from "../features/investigation/investigation-store";
import { isOperationCancelledError } from "../host/operation-protocol";
import { queryBridge, type QueryPage } from "./query-client";

export const OVERVIEW = "overview";

export type Tab = {
  /** The query as typed; the same one selects its open tab. */
  id: string;
  status: "running" | "done" | "failed" | "cancelled";
  page?: QueryPage;
  error?: string;
  /** Selected rows by place in `page.rows`, the last selected one last. */
  selected: number[];
};

export type HeapFacts = { usedBytes: number; objects: number; classes: number };

type WorkbenchState = {
  /** The open artifact. Results number the objects of one heap. */
  heap: unknown;
  tabs: Tab[];
  activeId: string;
  facts?: HeapFacts;
  reset: (heap: unknown) => void;
  open: (query: string) => Promise<void>;
  activate: (id: string) => void;
  close: (id: string) => void;
  select: (id: string, selected: number[]) => void;
};

export function runningTab(tabs: Tab[]): Tab | undefined {
  return tabs.find((tab) => tab.status === "running");
}

function release(resultId: string) {
  // The host has dropped it already when the heap is gone.
  void queryBridge()?.closeQueryResult(resultId).catch(() => undefined);
}

export const useWorkbenchStore = create<WorkbenchState>((set, get) => {
  const update = (id: string, change: Partial<Tab>) =>
    set({ tabs: get().tabs.map((tab) => (tab.id === id ? { ...tab, ...change } : tab)) });

  return {
    heap: undefined,
    tabs: [],
    activeId: OVERVIEW,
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
        update(query, { status: "done", page });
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
      const { page } = tabs[at];
      const rest = tabs.filter((tab) => tab.id !== id);
      set({
        tabs: rest,
        activeId: activeId === id ? (rest[at]?.id ?? rest[at - 1]?.id ?? OVERVIEW) : activeId,
      });
      if (page) release(page.resultId);
    },
    select: (id, selected) => update(id, { selected }),
  };
});

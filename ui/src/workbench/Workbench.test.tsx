import "../test/setup";

import { cleanup, fireEvent, render, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "bun:test";
import { MemoryRouter } from "react-router-dom";

import { useArtifactStore } from "../features/artifact-loader/use-artifact-store";
import { OPERATION_CANCELLED_CODE } from "../host/operation-protocol";
import type { QueryBridge, QueryPage } from "./query-client";
import { useWorkbenchStore } from "./store";
import { Workbench } from "./Workbench";

const page: QueryPage = {
  resultId: "r1",
  columns: [
    { name: "class", type: "text" },
    { name: "objects", type: "count" },
    { name: "shallow_size", type: "bytes" },
  ],
  totalRows: 1,
  totals: { objects: 3, shallow_size: 48 },
  rows: [{ cells: ["a.B", 3, 48], hasChildren: false }],
  note: null,
};

/** Each run waits for the test to answer it. */
function fakeHost() {
  const runs: { resolve: (page: QueryPage) => void; reject: (error: Error) => void }[] = [];
  const closed: string[] = [];
  const bridge: QueryBridge = {
    listQueries: async () => [
      { name: "histogram", help: "", objects: "optional" },
      { name: "list_objects", help: "", objects: "required" },
    ],
    runQuery: () => new Promise((resolve, reject) => runs.push({ resolve, reject })),
    closeQueryResult: async (resultId) => void closed.push(resultId),
  };
  window.__MNEMOSYNE_QUERY_BRIDGE__ = bridge;
  return { runs, closed };
}

function show() {
  useArtifactStore.setState({ artifact: {} as never, artifactName: "heap.hprof" });
  return render(
    <MemoryRouter>
      <Workbench />
    </MemoryRouter>,
  );
}

afterEach(() => {
  cleanup();
  delete window.__MNEMOSYNE_QUERY_BRIDGE__;
  useArtifactStore.setState({ artifact: undefined, artifactName: undefined });
  useWorkbenchStore.getState().reset(undefined);
});

describe("Workbench", () => {
  it("says that no heap is open", () => {
    const view = render(
      <MemoryRouter>
        <Workbench />
      </MemoryRouter>,
    );
    expect(view.getByText("No heap is open.")).toBeInTheDocument();
  });

  it("shows a running query in its tab, then counts the heap from the result", async () => {
    const { runs } = fakeHost();
    const view = show();
    await waitFor(() => expect(runs).toHaveLength(1));
    expect(view.getByRole("tab", { name: "Histogram" })).toBeInTheDocument();
    expect(view.getByRole("button", { name: "Cancel" })).toBeInTheDocument();
    expect(view.getByText("Heap size and counts not available")).toBeInTheDocument();
    runs[0].resolve(page);
    await view.findByText("48 B heap · 3 objects · 1 classes");
    expect(view.getByText("1 of 1 rows")).toBeInTheDocument();
  });

  it("offers only the queries that need no objects", async () => {
    fakeHost();
    const view = show();
    fireEvent.click(view.getByRole("button", { name: /^Run a query/ }));
    await view.findByRole("menuitem", { name: "histogram" });
    expect(view.queryByRole("menuitem", { name: "list_objects" })).toBeNull();
  });

  it("says that a query was cancelled and keeps no part of it", async () => {
    const { runs } = fakeHost();
    const view = show();
    await waitFor(() => expect(runs).toHaveLength(1));
    runs[0].reject(new Error(OPERATION_CANCELLED_CODE));
    await view.findByText("Cancelled. No result was kept.");
    expect(view.queryByRole("table")).toBeNull();
  });

  it("shows the query's own error in the tab, and runs it again when asked", async () => {
    const { runs } = fakeHost();
    const view = show();
    await waitFor(() => expect(runs).toHaveLength(1));
    runs[0].reject(new Error("no such class"));
    expect((await view.findByRole("alert")).textContent).toBe("no such class");
    void useWorkbenchStore.getState().open("histogram");
    expect(runs).toHaveLength(2);
  });

  it("closes the result of a tab closed while it ran", async () => {
    const { runs, closed } = fakeHost();
    const view = show();
    await waitFor(() => expect(runs).toHaveLength(1));
    fireEvent.click(view.getByRole("button", { name: "Close Histogram" }));
    runs[0].resolve(page);
    await waitFor(() => expect(closed).toEqual(["r1"]));
    expect(view.queryByRole("tab", { name: "Histogram" })).toBeNull();
  });
});

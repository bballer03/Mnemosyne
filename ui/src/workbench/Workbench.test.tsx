import "../test/setup";

import { cleanup, fireEvent, render, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "bun:test";
import { MemoryRouter } from "react-router-dom";

import { useArtifactStore } from "../features/artifact-loader/use-artifact-store";
import { OPERATION_CANCELLED_CODE } from "../host/operation-protocol";
import type { QueryBridge, QueryPage, RowsInput, SelectedRows } from "./query-client";
import { words } from "./Palette";
import { useWorkbenchStore } from "./store";
import { Workbench } from "./Workbench";

const page: QueryPage = {
  resultId: "r1",
  columns: [
    { name: "class", type: "text" },
    { name: "objects", type: "count" },
    { name: "shallow_size", type: "bytes" },
  ],
  tree: false,
  totalRows: 1,
  totals: { objects: 3, shallow_size: 48 },
  rows: [{ id: 0, cells: ["a.B", 3, 48], hasChildren: false }],
};

const facts: QueryPage = {
  resultId: "facts",
  columns: ["used_heap", "objects", "classes"].map((name) => ({ name, type: "count" })),
  tree: false,
  totalRows: 1,
  totals: {},
  rows: [{ id: 0, cells: [48, 3, 1], hasChildren: false }],
};

const biggest: QueryPage = {
  resultId: "biggest",
  columns: [
    { name: "address", type: "address" },
    { name: "class", type: "text" },
    { name: "retained_size", type: "bytes" },
    { name: "retained_share", type: "share" },
  ],
  tree: false,
  totalRows: 2,
  totals: {},
  rows: [
    { id: 0, cells: ["0x00000010", "a.Big", 36, [36, 48]], hasChildren: false },
    { id: 1, cells: [null, "Remainder", 12, [12, 48]], hasChildren: false },
  ],
};

/** Each run waits for the test to answer it. */
function fakeHost() {
  const runs: {
    command: string[];
    from?: SelectedRows;
    resolve: (page: QueryPage) => void;
    reject: (error: Error) => void;
  }[] = [];
  const closed: string[] = [];
  const asked: RowsInput[] = [];
  const answer: { rows?: (input: RowsInput) => QueryPage } = {};
  const bridge: QueryBridge = {
    listQueries: async () => [
      { name: "histogram", category: "Overview", help: "", objects: "optional", flags: [] },
      {
        name: "list_objects",
        category: "Objects",
        help: "",
        objects: "required",
        flags: [{ name: "retained", help: "" }],
      },
      // A query the UI has never heard of.
      { name: "new_query", category: "Objects", help: "", objects: "required", flags: [] },
      { name: "dominator_tree", category: "Dominators", help: "", objects: "none", flags: [] },
    ],
    // The overview's two queries are answered at once and are not counted as runs.
    runQuery: async (command, from) =>
      command[0] === "heap_dump_overview"
        ? facts
        : command[0] === "biggest_objects"
          ? biggest
          : new Promise((resolve, reject) => runs.push({ command, from, resolve, reject })),
    getQueryRows: async (input) => {
      asked.push(input);
      return answer.rows!(input);
    },
    heapClasses: () => new Promise(() => {}),
    // No row of these tables names an object.
    inspect: () => new Promise(() => {}),
    calculateRetained: async () => [],
    getSelection: () => new Promise(() => {}),
    objectValues: () => new Promise(() => {}),
    referenceFields: () => new Promise(() => {}),
    closeQueryResult: async (resultId) => void closed.push(resultId),
  };
  window.__MNEMOSYNE_QUERY_BRIDGE__ = bridge;
  return { runs, closed, asked, answer };
}

function showOverview() {
  useArtifactStore.setState({ artifact: {} as never, artifactName: "heap.hprof" });
  return render(
    <MemoryRouter>
      <Workbench />
    </MemoryRouter>,
  );
}

/** Opens the heap and then its histogram, from the overview. */
async function show() {
  const view = showOverview();
  const open = await view.findByRole("button", { name: "Open histogram" });
  await waitFor(() => expect(open).toBeEnabled());
  fireEvent.click(open);
  return view;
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

  it("opens on the overview, whose bars can be selected except the remainder", async () => {
    const { runs, closed } = fakeHost();
    const view = showOverview();
    const bar = (await view.findByText("Big")).closest("tr")!;
    expect(view.getByRole("tab", { name: "Overview" })).toHaveAttribute("aria-selected", "true");
    expect(view.queryByRole("button", { name: "Close Overview" })).toBeNull();
    expect(view.getByText("48 B heap · 3 objects · 1 classes")).toBeInTheDocument();
    expect(closed).toEqual(["facts"]);
    const rest = view.getByText("Everything else").closest("tr")!;
    fireEvent.click(rest);
    expect(rest).not.toHaveAttribute("aria-selected");
    fireEvent.contextMenu(bar);
    expect(bar).toHaveAttribute("aria-selected", "true");
    fireEvent.click(view.getByRole("menuitem", { name: "List objects" }));
    expect(runs[0]!.from).toEqual({ resultId: "biggest", rows: [[0]] });
  });

  it("shows a running query in its tab", async () => {
    const { runs } = fakeHost();
    const view = await show();
    await waitFor(() => expect(runs).toHaveLength(1));
    expect(view.getByRole("tab", { name: "Histogram" })).toBeInTheDocument();
    expect(view.getByRole("button", { name: "Cancel" })).toBeInTheDocument();
    runs[0].resolve(page);
    await view.findByTitle("a.B");
    expect(view.getByText("1 of 1 rows")).toBeInTheDocument();
    expect(view.getByText("Total of 1 rows")).toBeInTheDocument();
  });

  it("lists every query of the registry in the palette, by what it can run on", async () => {
    const { runs } = fakeHost();
    const view = await show();
    await waitFor(() => expect(runs).toHaveLength(1));
    runs[0].resolve(page);
    const row = (await view.findByTitle("a.B")).closest("tr")!;
    fireEvent.click(view.getByRole("button", { name: /^Run a query/ }));
    const listed = () =>
      [...view.getByRole("listbox").querySelectorAll('.wb-section, [role="option"] > span:first-child')].map(
        (line) => line.textContent,
      );
    expect(listed()).toEqual([
      "Recent",
      "Histogram",
      "Run on the whole heap",
      "Histogram",
      "Dominator tree",
      "Choose the objects first",
      "List objects",
      "New query",
    ]);

    fireEvent.click(view.getByRole("button", { name: /^Run a query/ }));
    fireEvent.click(row);
    expect(listed()).toEqual([
      "Recent",
      "Histogram",
      "Run on 1 selected row",
      "Histogram",
      "List objects",
      "New query",
      "Run on the whole heap",
      "Histogram",
      "Dominator tree",
    ]);
  });

  it("asks for the objects of a query and keeps no tab of a run that fails", async () => {
    const { runs } = fakeHost();
    const view = await show();
    await waitFor(() => expect(runs).toHaveLength(1));
    runs[0].resolve(page);
    await view.findByTitle("a.B");
    fireEvent.click(view.getByRole("button", { name: /^Run a query/ }));
    fireEvent.click(await view.findByRole("option", { name: /^List objects/ }));
    fireEvent.click(view.getByRole("checkbox", { name: /Retained/ }));
    fireEvent.click(view.getByRole("button", { name: "Run" }));
    expect(runs[1].command).toEqual(["list_objects", "-retained"]);
    runs[1].reject(new Error("query 'list_objects' needs objects"));
    expect(await view.findByRole("alert")).toHaveTextContent("query 'list_objects' needs objects");
    expect(view.getAllByRole("tab").map((tab) => tab.textContent)).toEqual(["Overview", "Histogram"]);
    expect(view.getByRole("tab", { name: "Histogram" })).toHaveAttribute("aria-selected", "true");
    expect((view.getByRole("checkbox", { name: /Retained/ }) as HTMLInputElement).checked).toBe(true);
  });

  it("reads a typed command line into the words of run", () => {
    expect(words('histogram  "a b" -retained')).toEqual(["histogram", "a b", "-retained"]);
    expect(words("list_objects SELECT * FROM java.lang.String s WHERE s.hash = 0;")).toEqual([
      "list_objects",
      "SELECT * FROM java.lang.String s WHERE s.hash = 0;",
    ]);
  });

  it("offers every query of the registry that takes objects in the row menu", async () => {
    const { runs } = fakeHost();
    const view = await show();
    await waitFor(() => expect(runs).toHaveLength(1));
    runs[0].resolve(page);
    const row = (await view.findByTitle("a.B")).closest("tr")!;
    fireEvent.contextMenu(row);
    const menu = view.getByRole("menu", { name: "Queries for the selected rows" });
    expect([...menu.querySelectorAll('[role="menuitem"]')].map((item) => item.textContent)).toEqual([
      "Histogram",
      "List objects",
      "New query",
      "Copy›",
    ]);
    expect(row.getAttribute("aria-selected")).toBe("true");

    fireEvent.click(view.getByRole("menuitem", { name: "New query" }));
    expect(view.queryByRole("menu", { name: "Queries for the selected rows" })).toBeNull();
    expect(runs[1].command).toEqual(["new_query"]);
    expect(runs[1].from).toEqual({ resultId: "r1", rows: [[0]] });
    expect(view.getByRole("tab", { name: "New query B" })).toBeInTheDocument();
  });

  it("leaves out queries that need objects when the rows stand for none", async () => {
    const { runs } = fakeHost();
    const view = await show();
    await waitFor(() => expect(runs).toHaveLength(1));
    runs[0].resolve({ ...page, rows: [{ id: 0, cells: ["a.B", 0, 0], hasChildren: false }] });
    fireEvent.contextMenu((await view.findByTitle("a.B")).closest("tr")!);
    expect(view.getByRole("menuitem", { name: "Histogram" })).toBeInTheDocument();
    expect(view.queryByRole("menuitem", { name: "List objects" })).toBeNull();
  });

  it("says that a query was cancelled and keeps no part of it", async () => {
    const { runs } = fakeHost();
    const view = await show();
    await waitFor(() => expect(runs).toHaveLength(1));
    runs[0].reject(new Error(OPERATION_CANCELLED_CODE));
    await view.findByText("Cancelled. No result was kept.");
    expect(view.queryByRole("table")).toBeNull();
  });

  it("shows the query's own error in the tab, and runs it again when asked", async () => {
    const { runs } = fakeHost();
    const view = await show();
    await waitFor(() => expect(runs).toHaveLength(1));
    runs[0].reject(new Error("no such class"));
    expect((await view.findByRole("alert")).textContent).toBe("no such class");
    void useWorkbenchStore.getState().open("histogram");
    expect(runs).toHaveLength(2);
  });

  it("closes the result of a tab closed while it ran", async () => {
    const { runs, closed } = fakeHost();
    const view = await show();
    await waitFor(() => expect(runs).toHaveLength(1));
    fireEvent.click(view.getByRole("button", { name: "Close Histogram" }));
    runs[0].resolve(page);
    await waitFor(() => expect(closed).toEqual(["facts", "r1"]));
    expect(view.queryByRole("tab", { name: "Histogram" })).toBeNull();
  });

  it("stops a sort that is not answered yet, and drops its late answer", async () => {
    const { runs, answer, asked } = fakeHost();
    const view = await show();
    await waitFor(() => expect(runs).toHaveLength(1));
    runs[0].resolve(page);
    await view.findByTitle("a.B");
    let late: (rows: QueryPage) => void = () => {};
    answer.rows = () => new Promise<QueryPage>((resolve) => (late = resolve)) as never;
    const id = useWorkbenchStore.getState().activeId;
    const sort = { column: "class", descending: false };
    void useWorkbenchStore.getState().arrange(id, { sort, filters: {} }, "class");
    void useWorkbenchStore.getState().arrange(id, { sort, filters: {} }, "class");
    expect(asked).toHaveLength(1);
    fireEvent.click(await view.findByRole("button", { name: "Cancel" }));
    expect(view.queryByRole("button", { name: "Cancel" })).toBeNull();
    late({ ...page, rows: [] });
    await Promise.resolve();
    expect(view.getByTitle("a.B")).toBeInTheDocument();
  });

  it("keeps a closed result for the history, unless it has more than a million rows", async () => {
    const { runs, closed } = fakeHost();
    const view = await show();
    await waitFor(() => expect(runs).toHaveLength(1));
    runs[0].resolve(page);
    await view.findByTitle("a.B");
    fireEvent.click(view.getByRole("button", { name: "Close Histogram" }));
    await useWorkbenchStore.getState().open("histogram");
    expect(runs).toHaveLength(1);
    expect(closed).toEqual(["facts"]);

    void useWorkbenchStore.getState().open("dominator_tree");
    runs[1]!.resolve({ ...page, resultId: "big", totalRows: 1_000_001 });
    await view.findByRole("button", { name: "Close Dominator tree" });
    await waitFor(() => expect(useWorkbenchStore.getState().tabs.slice(-1)[0]!.status).toBe("done"));
    fireEvent.click(view.getByRole("button", { name: "Close Dominator tree" }));
    expect(closed).toEqual(["facts", "big"]);
    void useWorkbenchStore.getState().open("dominator_tree");
    expect(runs).toHaveLength(3);
  });

  const two: QueryPage = {
    ...page,
    totalRows: 2,
    rows: [page.rows[0]!, { id: 1, cells: ["c.D", 5, 80], hasChildren: false }],
  };

  it("sorts and filters in the host, and keeps the selected row by its id", async () => {
    const { runs, asked, answer } = fakeHost();
    const view = await show();
    await waitFor(() => expect(runs).toHaveLength(1));
    runs[0]!.resolve(two);
    fireEvent.click(await view.findByTitle("c.D"));

    answer.rows = () => ({ ...two, rows: [two.rows[1]!, two.rows[0]!] });
    fireEvent.click(view.getByRole("button", { name: "Objects" }));
    await waitFor(() => expect(view.getByRole("columnheader", { name: /^Objects/ })).toHaveAttribute("aria-sort", "descending"));
    expect(asked[0]).toMatchObject({ sort: "objects:desc", filters: [], offset: 0 });
    const selected = () => view.container.querySelector('tr[aria-selected="true"]')!.textContent;
    expect(selected()).toContain("c.D");

    const box = view.getByRole("textbox", { name: "Filter Class" });
    answer.rows = () => ({ ...two, totalRows: 0, rows: [] });
    fireEvent.change(box, { target: { value: "zz" } });
    fireEvent.blur(box);
    await view.findByText("No rows match the filter.");
    expect(asked[1]!.filters).toEqual(["class=zz"]);
    expect(view.getByText("0 of 2 rows")).toBeInTheDocument();
  });

  it("says at its box why a filter is bad, and changes nothing", async () => {
    const { runs, answer } = fakeHost();
    const view = await show();
    await waitFor(() => expect(runs).toHaveLength(1));
    runs[0]!.resolve(two);
    const box = await view.findByRole("textbox", { name: "Filter Objects" });
    answer.rows = () => {
      throw new Error("'x' is not a number filter");
    };
    fireEvent.change(box, { target: { value: "x" } });
    fireEvent.blur(box);
    expect((await view.findByRole("alert")).textContent).toBe("'x' is not a number filter");
    expect(box).toHaveAttribute("aria-invalid", "true");
    expect(view.getByTitle("c.D")).toBeInTheDocument();
    expect(view.getByText("2 of 2 rows")).toBeInTheDocument();
  });

  it("opens a tree row, listing 25 and then 50 more", async () => {
    const { runs, asked, answer } = fakeHost();
    const view = await show();
    await waitFor(() => expect(runs).toHaveLength(1));
    runs[0]!.resolve({ ...page, tree: true, rows: [{ id: 4, cells: ["a.Parent", 3, 48], hasChildren: true }] });
    answer.rows = () => ({
      ...page,
      tree: true,
      totalRows: 90,
      totals: { objects: 90, shallow_size: 900 },
      rows: Array.from({ length: 90 }, (_, id) => ({ id, cells: [`a.Child${id}`, 1, 10], hasChildren: false })),
    });
    fireEvent.click(await view.findByRole("button", { name: "Open row" }));
    await view.findByTitle("a.Child0");
    expect(asked[0]!.path).toEqual([4]);
    expect(view.getByRole("button", { name: "Show 50 more of 65" })).toBeInTheDocument();
    expect(view.queryByTitle("a.Child25")).toBeNull();
    // What the rows not listed add up to.
    expect(view.getByRole("button", { name: /^Show 50/ }).closest("tr")!.textContent).toContain("65650 B");
    fireEvent.click(view.getByRole("button", { name: "Close row" }));
    expect(view.queryByTitle("a.Child0")).toBeNull();
  });

  it("keeps the rows in the page few, however many the result has", async () => {
    const { runs } = fakeHost();
    const view = await show();
    await waitFor(() => expect(runs).toHaveLength(1));
    const rows = Array.from({ length: 500 }, (_, id) => ({ id, cells: [`a.C${id}`, 1, 16], hasChildren: false }));
    runs[0]!.resolve({ ...page, totalRows: 863, rows });
    await view.findByTitle("a.C0");
    expect(view.container.querySelectorAll("tbody tr").length).toBeLessThan(100);
  });

  it("reaches the last row of a result taller than a browser can scroll", async () => {
    const { runs, asked, answer } = fakeHost();
    const view = await show();
    await waitFor(() => expect(runs).toHaveLength(1));
    const row = (id: number) => ({ id, cells: [`a.C${id}`, 1, 16], hasChildren: false });
    answer.rows = ({ offset, limit }) => ({
      ...page,
      totalRows: 1_000_000,
      rows: Array.from({ length: limit }, (_, n) => row(offset + n)),
    });
    runs[0]!.resolve({ ...page, totalRows: 1_000_000, rows: Array.from({ length: 500 }, (_, id) => row(id)) });
    await view.findByTitle("a.C0");
    // The view is 600 px high here, of which 54 px are the header and totals.
    const box = view.container.querySelector(".wb-scroll")!;
    Object.defineProperty(box, "scrollTop", { value: 10_000_000 - (600 - 54), writable: true });
    fireEvent.scroll(box);
    await view.findByTitle("a.C999999");
    expect(asked.map((input) => input.offset)).toContain(999_800);
    expect(view.container.querySelectorAll("tbody tr").length).toBeLessThan(100);
  });
});

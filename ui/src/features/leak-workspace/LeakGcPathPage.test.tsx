import "../../test/setup";

import { act, cleanup, render, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "bun:test";
import { createMemoryRouter, RouterProvider } from "react-router-dom";

import { useArtifactStore } from "../artifact-loader/use-artifact-store";
import { useInvestigationStore } from "../investigation/investigation-store";

import { LeakGcPathPage } from "./LeakGcPathPage";
import { useLeakWorkspaceStore } from "./leak-workspace-store";

function seedArtifact(heapPath = "fixture.hprof") {
  act(() => {
    useArtifactStore.setState({
      artifactName: "fixture.json",
      loadError: undefined,
      artifact: {
        summary: {
          heapPath,
          totalObjects: 42,
          totalSizeBytes: 2048,
          totalRecords: 2,
        },
        leaks: [
          {
            id: "leak-1",
            className: "com.example.Cache",
            leakKind: "CACHE",
            severity: "HIGH",
            retainedSizeBytes: 1024,
            shallowSizeBytes: 64,
            suspectScore: 0.98,
            retainedObjects: 4,
            description: "Cache retains request objects",
            provenance: [],
          },
        ],
        recommendations: [],
        elapsedSeconds: 1,
        graph: {
          nodeCount: 200,
          edgeCount: 400,
          dominatorCount: 10,
          dominators: [],
        },
        provenance: [],
      },
    });
  });
}

function createDeferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((resolver) => {
    resolve = resolver;
  });

  return { promise, resolve };
}

describe("LeakGcPathPage", () => {
  const globalWindow = globalThis as typeof globalThis & {
    window?: Window & {
      __MNEMOSYNE_LEAK_WORKSPACE_BRIDGE__?: unknown;
    };
  };

  function clearLeakWorkspaceBridge() {
    if (globalWindow.window) {
      delete globalWindow.window.__MNEMOSYNE_LEAK_WORKSPACE_BRIDGE__;
    }
  }

  beforeEach(() => {
    act(() => {
      useArtifactStore.getState().reset();
      useLeakWorkspaceStore.getState().reset();
      useInvestigationStore.getState().clearSelection();
    });

    clearLeakWorkspaceBridge();
  });

  afterEach(() => {
    cleanup();

    act(() => {
      useArtifactStore.getState().reset();
      useLeakWorkspaceStore.getState().reset();
      useInvestigationStore.getState().clearSelection();
    });

    clearLeakWorkspaceBridge();
  });

  it("renders gc-path unavailable when no object target exists", () => {
    seedArtifact();

    const router = createMemoryRouter([{ path: "/leaks/:leakId/gc-path", element: <LeakGcPathPage /> }], {
      initialEntries: ["/leaks/leak-1/gc-path"],
    });
    const view = render(<RouterProvider router={router} />);

    expect(view.getByText(/gc path is unavailable for this leak until an object target is present/i)).toBeInTheDocument();
  });

  it("renders gc-path unavailable when the host bridge is absent", async () => {
    seedArtifact();

    act(() => {
      useLeakWorkspaceStore.getState().setSelection({ objectId: "0x1000" });
    });

    const router = createMemoryRouter([{ path: "/leaks/:leakId/gc-path", element: <LeakGcPathPage /> }], {
      initialEntries: ["/leaks/leak-1/gc-path"],
    });
    const view = render(<RouterProvider router={router} />);

    expect(await view.findByText(/gc path unavailable: local gc path bridge is unavailable\./i)).toBeInTheDocument();
  });

  it("renders a bridge-backed gc path with root and edge details", async () => {
    if (!globalWindow.window) {
      throw new Error("Expected window to exist in UI tests.");
    }

    seedArtifact();
    globalWindow.window.__MNEMOSYNE_LEAK_WORKSPACE_BRIDGE__ = {
      findGcPath: async () => ({
        object_id: "0x0000000000001000",
        path_length: 2,
        path: [
          {
            object_id: "0x0000000000000001",
            class_name: "java.lang.Thread",
            field: "ROOT",
            is_root: true,
          },
          {
            object_id: "0x0000000000001000",
            class_name: "com.example.Cache",
            field: "entries",
            is_root: false,
          },
        ],
        truncated: true,
        provenance: [],
      }),
    };

    act(() => {
      useLeakWorkspaceStore.getState().setSelection({ objectId: "0x1000" });
    });

    const router = createMemoryRouter([{ path: "/leaks/:leakId/gc-path", element: <LeakGcPathPage /> }], {
      initialEntries: ["/leaks/leak-1/gc-path"],
    });
    const view = render(<RouterProvider router={router} />);

    expect(await view.findByText(/current object target: 0x1000/i)).toBeInTheDocument();
    expect(view.getByText(/root node/i)).toBeInTheDocument();
    expect(view.getByText(/via: entries/i)).toBeInTheDocument();
    expect(view.getByText(/gc path response was truncated by the backend/i)).toBeInTheDocument();
  });

  it("navigates a real shortest-path node through shared object selection and leaves synthetic roots inert", async () => {
    if (!globalWindow.window) {
      throw new Error("Expected window to exist in UI tests.");
    }

    seedArtifact();
    const user = userEvent.setup();
    globalWindow.window.__MNEMOSYNE_LEAK_WORKSPACE_BRIDGE__ = {
      findGcPath: async () => ({
        object_id: "0x00af",
        path_length: 2,
        path: [
          {
            object_id: "GC_ROOT_thread",
            class_name: "synthetic.Root",
            field: "ROOT",
            is_root: true,
          },
          {
            object_id: "0x00af",
            class_name: "com.example.Cache",
            field: "entries",
            is_root: false,
          },
        ],
        provenance: [{ kind: "FALLBACK", detail: "Synthetic root only; real target retained." }],
      }),
    };
    act(() => {
      useLeakWorkspaceStore.getState().setSelection({ objectId: "0x00af" });
    });

    const router = createMemoryRouter(
      [
        { path: "/leaks/:leakId/gc-path", element: <LeakGcPathPage /> },
        { path: "/heap-explorer/object-inspector", element: <div>Inspector target</div> },
      ],
      { initialEntries: ["/leaks/leak-1/gc-path"] },
    );
    const view = render(<RouterProvider router={router} />);

    const targetLink = await view.findByRole("link", { name: /com\.example\.cache/i });
    const syntheticCard = view.getByText("synthetic.Root").closest("article");

    expect(targetLink).toHaveAttribute("href", "/heap-explorer/object-inspector?objectId=0x00af");
    expect(syntheticCard).not.toBeNull();
    expect(within(syntheticCard as HTMLElement).queryByRole("link")).toBeNull();
    expect(within(syntheticCard as HTMLElement).getByText(/not navigable: synthetic\/root identifier/i)).toBeInTheDocument();

    await user.click(targetLink);
    expect(useInvestigationStore.getState()).toMatchObject({
      objectId: "0x00af",
      originPane: "gc-path",
    });
    expect(router.state.location.pathname).toBe("/heap-explorer/object-inspector");
    expect(router.state.location.search).toBe("?objectId=0x00af");
  });

  it("renders fallback provenance details for a bridge-backed fallback gc path", async () => {
    if (!globalWindow.window) {
      throw new Error("Expected window to exist in UI tests.");
    }

    seedArtifact();
    globalWindow.window.__MNEMOSYNE_LEAK_WORKSPACE_BRIDGE__ = {
      findGcPath: async () => ({
        object_id: "0x1000",
        path_length: 2,
        path: [
          {
            object_id: "GC_ROOT_thread",
            class_name: "java.lang.Thread",
            field: "ROOT",
            is_root: true,
          },
          {
            object_id: "0x1000",
            class_name: "com.example.Cache",
            field: "entries",
            is_root: false,
          },
        ],
        provenance: [
          { kind: "SYNTHETIC", detail: "GC path was synthesized from summary-level heap information." },
          { kind: "FALLBACK", detail: "No real GC root chain could be resolved; best-effort fallback path returned." },
        ],
      }),
    };

    act(() => {
      useLeakWorkspaceStore.getState().setSelection({ objectId: "0x1000" });
    });

    const router = createMemoryRouter([{ path: "/leaks/:leakId/gc-path", element: <LeakGcPathPage /> }], {
      initialEntries: ["/leaks/leak-1/gc-path"],
    });
    const view = render(<RouterProvider router={router} />);

    expect(await view.findByText(/gc path includes backend-reported fallback provenance\./i)).toBeInTheDocument();
    expect(view.getByText(/gc path was synthesized from summary-level heap information\./i)).toBeInTheDocument();
    expect(view.getByText(/no real gc root chain could be resolved; best-effort fallback path returned\./i)).toBeInTheDocument();
    expect(view.queryByText(/\bcomplete\b/i)).toBeNull();
  });

  it("refreshes the current gc path when the operator requests it", async () => {
    if (!globalWindow.window) {
      throw new Error("Expected window to exist in UI tests.");
    }

    seedArtifact();
    const calls: string[] = [];
    const user = userEvent.setup();
    globalWindow.window.__MNEMOSYNE_LEAK_WORKSPACE_BRIDGE__ = {
      findGcPath: async ({ objectId }) => {
        if (!objectId) {
          throw new Error("Expected objectId for refresh test.");
        }

        calls.push(objectId);
        return {
          object_id: objectId,
          path_length: 1,
          path: [
            {
              object_id: objectId,
              class_name: "com.example.Cache",
              field: "ROOT",
              is_root: true,
            },
          ],
          provenance: [],
        };
      },
    };

    act(() => {
      useLeakWorkspaceStore.getState().setSelection({ objectId: "0x1000" });
    });

    const router = createMemoryRouter([{ path: "/leaks/:leakId/gc-path", element: <LeakGcPathPage /> }], {
      initialEntries: ["/leaks/leak-1/gc-path"],
    });
    const view = render(<RouterProvider router={router} />);

    await view.findByText(/current object target: 0x1000/i);
    await user.click(view.getByRole("button", { name: /refresh gc path/i }));

    expect(calls).toEqual(["0x1000", "0x1000"]);
  });

  it("does not show stale gc-path data while a new heap request is loading", async () => {
    if (!globalWindow.window) {
      throw new Error("Expected window to exist in UI tests.");
    }

    const deferred = createDeferred<{
      object_id: string;
      path_length: number;
      path: Array<{ object_id: string; class_name: string; field: string; is_root: boolean }>;
      provenance: [];
    }>();

    seedArtifact("fixture.hprof");
    globalWindow.window.__MNEMOSYNE_LEAK_WORKSPACE_BRIDGE__ = {
      findGcPath: ({ heapPath }: { heapPath: string }) => {
        if (heapPath === "fixture.hprof") {
          return Promise.resolve({
            object_id: "0x1234",
            path_length: 1,
            path: [
              {
                object_id: "0x1234",
                class_name: "old.heap.Node",
                field: "ROOT",
                is_root: true,
              },
            ],
            provenance: [],
          });
        }

        return deferred.promise;
      },
    };

    act(() => {
      useLeakWorkspaceStore.getState().setSelection({ objectId: "0x1234" });
    });

    const router = createMemoryRouter([{ path: "/leaks/:leakId/gc-path", element: <LeakGcPathPage /> }], {
      initialEntries: ["/leaks/leak-1/gc-path"],
    });
    const view = render(<RouterProvider router={router} />);

    expect(await view.findByText(/^old\.heap\.node$/i)).toBeInTheDocument();

    act(() => {
      seedArtifact("fixture-2.hprof");
    });

    expect(view.queryByText(/^old\.heap\.node$/i)).toBeNull();
    expect(await view.findByText(/loading gc path/i)).toBeInTheDocument();

    act(() => {
      deferred.resolve({
        object_id: "0x1234",
        path_length: 1,
        path: [
          {
            object_id: "0x1234",
            class_name: "new.heap.Node",
            field: "ROOT",
            is_root: true,
          },
        ],
        provenance: [],
      });
    });

    expect(await view.findByText(/^new\.heap\.node$/i)).toBeInTheDocument();
  });

  it("renders today's single-path view unchanged when the bridge lacks findAllGcPaths (regression gate)", async () => {
    if (!globalWindow.window) {
      throw new Error("Expected window to exist in UI tests.");
    }

    seedArtifact();
    globalWindow.window.__MNEMOSYNE_LEAK_WORKSPACE_BRIDGE__ = {
      findGcPath: async () => ({
        object_id: "0x1000",
        path_length: 1,
        path: [
          { object_id: "0x1000", class_name: "com.example.Cache", field: "ROOT", is_root: true },
        ],
        provenance: [],
      }),
    };

    act(() => {
      useLeakWorkspaceStore.getState().setSelection({ objectId: "0x1000" });
    });

    const router = createMemoryRouter([{ path: "/leaks/:leakId/gc-path", element: <LeakGcPathPage /> }], {
      initialEntries: ["/leaks/leak-1/gc-path"],
    });
    const view = render(<RouterProvider router={router} />);

    await view.findByText(/current object target: 0x1000/i);

    expect(view.queryByLabelText(/path count/i)).toBeNull();
    expect(view.queryByText(/path 1 of/i)).toBeNull();
  });

  it("shows a path-count selector and a multi-path list when the bridge supports findAllGcPaths", async () => {
    if (!globalWindow.window) {
      throw new Error("Expected window to exist in UI tests.");
    }

    seedArtifact();
    const user = userEvent.setup();
    const calls: Array<{ objectId: string; maxPaths: number | undefined }> = [];
    globalWindow.window.__MNEMOSYNE_LEAK_WORKSPACE_BRIDGE__ = {
      findAllGcPaths: async (objectId: string, maxPaths?: number) => {
        calls.push({ objectId, maxPaths });
        return {
          object_id: "0x1000",
          path_length: 1,
          path: [
            { object_id: "0x1000", class_name: "com.example.Cache", field: "ROOT", is_root: true },
          ],
          all_paths: [
            [{ object_id: "0x1000", class_name: "com.example.Cache", field: "ROOT", is_root: true }],
            [
              { object_id: "0x2000", class_name: "java.lang.Thread", field: "ROOT", is_root: true },
              { object_id: "0x1000", class_name: "com.example.Cache", field: "entries", is_root: false },
            ],
          ],
          truncated: false,
          provenance: [],
        };
      },
    };

    act(() => {
      useLeakWorkspaceStore.getState().setSelection({ objectId: "0x1000" });
    });

    const router = createMemoryRouter(
      [
        { path: "/leaks/:leakId/gc-path", element: <LeakGcPathPage /> },
        { path: "/heap-explorer/object-inspector", element: <div>Inspector target</div> },
      ],
      { initialEntries: ["/leaks/leak-1/gc-path"] },
    );
    const view = render(<RouterProvider router={router} />);

    expect(await view.findByLabelText(/path count/i)).toBeInTheDocument();
    expect(await view.findByText(/path 1 of 2/i)).toBeInTheDocument();
    expect(view.getByText(/path 2 of 2/i)).toBeInTheDocument();
    expect(view.getByText(/java\.lang\.thread/i)).toBeInTheDocument();
    expect(calls[0]).toEqual({ objectId: "0x1000", maxPaths: 5 });

    const pathNodeLink = view.getByRole("link", { name: /java\.lang\.thread/i });
    expect(pathNodeLink).toHaveAttribute("href", "/heap-explorer/object-inspector?objectId=0x2000");

    await user.click(pathNodeLink);
    expect(useInvestigationStore.getState()).toMatchObject({
      objectId: "0x2000",
      originPane: "gc-path",
    });
    expect(router.state.location.search).toBe("?objectId=0x2000");
  });

  it("re-requests multi-path results with the newly selected path count", async () => {
    if (!globalWindow.window) {
      throw new Error("Expected window to exist in UI tests.");
    }

    seedArtifact();
    const calls: Array<number | undefined> = [];
    globalWindow.window.__MNEMOSYNE_LEAK_WORKSPACE_BRIDGE__ = {
      findAllGcPaths: async (_objectId: string, maxPaths?: number) => {
        calls.push(maxPaths);
        return {
          object_id: "0x1000",
          path_length: 1,
          path: [{ object_id: "0x1000", class_name: "com.example.Cache", field: "ROOT", is_root: true }],
          all_paths: [[{ object_id: "0x1000", class_name: "com.example.Cache", field: "ROOT", is_root: true }]],
          truncated: false,
          provenance: [],
        };
      },
    };

    act(() => {
      useLeakWorkspaceStore.getState().setSelection({ objectId: "0x1000" });
    });

    const router = createMemoryRouter([{ path: "/leaks/:leakId/gc-path", element: <LeakGcPathPage /> }], {
      initialEntries: ["/leaks/leak-1/gc-path"],
    });
    const view = render(<RouterProvider router={router} />);

    await view.findByText(/path 1 of 1/i);

    const select = view.getByLabelText(/path count/i) as HTMLSelectElement;
    const user = userEvent.setup();
    await user.selectOptions(select, "10");

    expect(calls).toEqual([5, 10]);
  });

  it("shows a truncation notice when multi-path enumeration was capped", async () => {
    if (!globalWindow.window) {
      throw new Error("Expected window to exist in UI tests.");
    }

    seedArtifact();
    globalWindow.window.__MNEMOSYNE_LEAK_WORKSPACE_BRIDGE__ = {
      findAllGcPaths: async () => ({
        object_id: "0x1000",
        path_length: 1,
        path: [{ object_id: "0x1000", class_name: "com.example.Cache", field: "ROOT", is_root: true }],
        all_paths: [[{ object_id: "0x1000", class_name: "com.example.Cache", field: "ROOT", is_root: true }]],
        truncated: true,
        provenance: [],
      }),
    };

    act(() => {
      useLeakWorkspaceStore.getState().setSelection({ objectId: "0x1000" });
    });

    const router = createMemoryRouter([{ path: "/leaks/:leakId/gc-path", element: <LeakGcPathPage /> }], {
      initialEntries: ["/leaks/leak-1/gc-path"],
    });
    const view = render(<RouterProvider router={router} />);

    expect(await view.findByText(/truncated/i)).toBeInTheDocument();
  });
});

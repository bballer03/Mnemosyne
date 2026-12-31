import { useEffect, useState, type KeyboardEvent, type PointerEvent } from "react";

import { ResultValue } from "./ResultTable";
import { columnLabel } from "./format";
import type { Tab } from "./store";

const MIN_WIDTH = 260;
const MAX_WIDTH = 560;
const COLLAPSE_BELOW = 1280;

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
}: {
  tab: Tab | undefined;
  width: number;
  onResize: (width: number) => void;
}) {
  const last = tab?.selected[tab.selected.length - 1];
  const row = last === undefined ? undefined : tab?.page?.rows[last];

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
      {row && tab?.page ? (
        <>
          <p className="wb-muted">
            {tab.selected.length > 1 ? `Inspector · last selected of ${tab.selected.length}` : "Inspector"}
          </p>
          <dl className="wb-mono">
            {tab.page.columns.map((column, n) => (
              <div key={column.name}>
                <dt>{columnLabel(column)}</dt>
                <dd>
                  <ResultValue column={column} value={row.cells[n]} />
                </dd>
              </div>
            ))}
          </dl>
        </>
      ) : (
        <p className="wb-muted">Select a row to inspect it.</p>
      )}
    </aside>
  );
}

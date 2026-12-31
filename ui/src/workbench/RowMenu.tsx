import { useLayoutEffect, useRef, type KeyboardEvent } from "react";

import { sentenceCase } from "./format";
import type { QueryInfo } from "./query-client";

export type At = { x: number; y: number };

type Props = {
  at: At;
  /** The queries that take the selected rows, in the registry's order. */
  queries: QueryInfo[];
  busy: boolean;
  onRun: (query: string) => void;
  onClose: () => void;
};

/** What can be run on the selected rows, grouped by category. */
export function RowMenu({ at, queries, busy, onRun, onClose }: Props) {
  const menu = useRef<HTMLDivElement>(null);
  const categories = [...new Set(queries.map((query) => query.category))];
  const items = () => [...menu.current!.querySelectorAll<HTMLElement>('[role="menuitem"]:enabled')];

  // Kept inside the window, with the focus, which goes back when it closes.
  useLayoutEffect(() => {
    const box = menu.current!;
    const { width, height } = box.getBoundingClientRect();
    box.style.left = `${Math.max(0, Math.min(at.x, window.innerWidth - width - 4))}px`;
    box.style.top = `${Math.max(0, Math.min(at.y, window.innerHeight - height - 4))}px`;
    const before = document.activeElement as HTMLElement | null;
    (items()[0] ?? box).focus();
    return () => before?.focus();
  }, [at, queries.length]);

  useLayoutEffect(() => {
    function outside(event: Event) {
      if (!menu.current?.contains(event.target as Node)) onClose();
    }
    window.addEventListener("pointerdown", outside);
    window.addEventListener("resize", onClose);
    return () => {
      window.removeEventListener("pointerdown", outside);
      window.removeEventListener("resize", onClose);
    };
  }, [onClose]);

  function move(event: KeyboardEvent) {
    const all = items();
    const now = all.indexOf(document.activeElement as HTMLElement);
    let next: number;
    if (event.key === "ArrowDown") next = (now + 1) % all.length;
    else if (event.key === "ArrowUp") next = (Math.max(now, 0) - 1 + all.length) % all.length;
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = all.length - 1;
    else {
      if (event.key === "Tab") onClose();
      return;
    }
    event.preventDefault();
    all[next]?.focus();
  }

  return (
    <div
      ref={menu}
      className="wb-menu"
      role="menu"
      aria-label="Queries for the selected rows"
      tabIndex={-1}
      onKeyDown={move}
      onContextMenu={(event) => event.preventDefault()}
    >
      {categories.map((category, group) => (
        <div key={category} role="group" aria-label={category} style={{ display: "contents" }}>
          {group > 0 ? <div role="separator" /> : null}
          {queries
            .filter((query) => query.category === category)
            .map((query) => (
              <button
                key={query.name}
                type="button"
                role="menuitem"
                disabled={busy}
                title={query.help}
                onClick={() => {
                  onClose();
                  onRun(query.name);
                }}
              >
                {sentenceCase(query.name)}
              </button>
            ))}
        </div>
      ))}
    </div>
  );
}

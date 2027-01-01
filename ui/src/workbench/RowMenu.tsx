import { sentenceCase } from "./format";
import { Menu, type At } from "./Menu";
import type { QueryInfo } from "./query-client";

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
  const categories = [...new Set(queries.map((query) => query.category))];

  return (
    <Menu at={at} label="Queries for the selected rows" onClose={onClose}>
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
    </Menu>
  );
}

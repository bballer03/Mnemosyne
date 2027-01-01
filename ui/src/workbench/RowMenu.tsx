import { sentenceCase } from "./format";
import { Menu, type At } from "./Menu";
import type { QueryInfo } from "./query-client";

/** The queries that take one set of the selected rows, in the registry's order. */
type Group = { label?: string; queries: QueryInfo[]; dominated: boolean };

type Props = {
  at: At;
  /** One group, or one for each set where the rows have two. */
  groups: Group[];
  busy: boolean;
  onRun: (query: string, flags: string[], dominated: boolean) => void;
  onClose: () => void;
};

/** What can be run on the selected rows, grouped by set and category. */
export function RowMenu({ at, groups, busy, onRun, onClose }: Props) {
  return (
    <Menu at={at} label="Queries for the selected rows" onClose={onClose}>
      {groups.map((set, place) => (
        <div key={set.label ?? ""} role="group" aria-label={set.label} style={{ display: "contents" }}>
          {place > 0 ? <div role="separator" /> : null}
          {set.label ? <div className="wb-menu-heading">{set.label}</div> : null}
          <Queries queries={set.queries} busy={busy} onRun={(query, flags) => onRun(query, flags, set.dominated)} onClose={onClose} />
        </div>
      ))}
    </Menu>
  );
}

type QueriesProps = Pick<Props, "busy" | "onClose"> & {
  queries: QueryInfo[];
  onRun: (query: string, flags: string[]) => void;
};

function Queries({ queries, busy, onRun, onClose }: QueriesProps) {
  const categories = [...new Set(queries.map((query) => query.category))];

  return (
    <>
      {categories.map((category, group) => (
        <div key={category} role="group" aria-label={category} style={{ display: "contents" }}>
          {group > 0 ? <div role="separator" /> : null}
          {queries
            .filter((query) => query.category === category)
            // A list of objects opens to what they point at, or to what points at them.
            .flatMap((query) =>
              query.flags.some((flag) => flag.name === "inbound")
                ? [
                    { query, label: `${sentenceCase(query.name)}: outgoing references`, flags: [] },
                    { query, label: `${sentenceCase(query.name)}: incoming references`, flags: ["-inbound"] },
                  ]
                : [{ query, label: sentenceCase(query.name), flags: [] }],
            )
            .map(({ query, label, flags }) => (
              <button
                key={label}
                type="button"
                role="menuitem"
                disabled={busy}
                title={query.help}
                onClick={() => {
                  onClose();
                  onRun(query.name, flags);
                }}
              >
                {label}
              </button>
            ))}
        </div>
      ))}
    </>
  );
}

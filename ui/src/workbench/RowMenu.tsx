import { useLayoutEffect, useRef, useState } from "react";

import { sentenceCase } from "./format";
import { Menu, type At } from "./Menu";
import { PATHS, presetArguments, PRESETS } from "./paths";
import type { QueryInfo } from "./query-client";

/** The queries that take one set of the selected rows, in the registry's order. */
type Group = { label?: string; queries: QueryInfo[]; dominated: boolean };

type Props = {
  at: At;
  /** One group, or one for each set where the rows have two. */
  groups: Group[];
  busy: boolean;
  onRun: (query: string, flags: string[], dominated: boolean) => void;
  /** Ask for the fields that paths to GC roots are not to follow. */
  /** Asks for the arguments of `query` first. */
  onCustom: (query: string, dominated: boolean) => void;
  onClose: () => void;
};

/** What can be run on the selected rows, grouped by set and category. */
export function RowMenu({ at, groups, busy, onRun, onCustom, onClose }: Props) {
  return (
    <Menu at={at} label="Queries for the selected rows" onClose={onClose}>
      {groups.map((set, place) => (
        <div key={set.label ?? ""} role="group" aria-label={set.label} style={{ display: "contents" }}>
          {place > 0 ? <div role="separator" /> : null}
          {set.label ? <div className="wb-menu-heading">{set.label}</div> : null}
          <Queries
            queries={set.queries}
            busy={busy}
            onRun={(query, flags) => onRun(query, flags, set.dominated)}
            onCustom={(query) => onCustom(query, set.dominated)}
            onClose={onClose}
          />
        </div>
      ))}
    </Menu>
  );
}

type QueriesProps = Pick<Props, "busy" | "onClose"> & {
  queries: QueryInfo[];
  onRun: (query: string, flags: string[]) => void;
  onCustom: (query: string) => void;
};

type PathsMenuProps = {
  busy: boolean;
  /** The arguments of the chosen exclusions. */
  onPick: (flags: string[]) => void;
  onCustom: () => void;
};

/** The choices of which references paths to GC roots follow. */
export function PathChoices({ busy, onPick, onCustom }: PathsMenuProps) {
  return (
    <>
      {PRESETS.map((preset) => (
        <button key={preset.label} type="button" role="menuitem" disabled={busy} onClick={() => onPick(presetArguments(preset))}>
          {preset.label}
          {preset.excludes === undefined ? <span className="wb-mono wb-muted">G</span> : null}
        </button>
      ))}
      <div role="separator" />
      <button type="button" role="menuitem" disabled={busy} onClick={onCustom}>
        Exclude custom fields…
      </button>
    </>
  );
}

/** An entry that opens the choices beside it, on a click or the right arrow. */
function PathsSubmenu({ busy, onPick, onCustom }: PathsMenuProps) {
  const [at, setAt] = useState<At>();
  // Opened by the keyboard, the choices take the focus.
  const keyed = useRef(false);
  const choices = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (at && keyed.current) choices.current?.querySelector("button")?.focus();
  }, [at]);
  const open = (entry: HTMLElement) => {
    const { right, left, top } = entry.getBoundingClientRect();
    // Beside the menu, on the side that has the room.
    const width = 290;
    setAt({ x: right + width > window.innerWidth ? left - width : right, y: Math.min(top, window.innerHeight - 320) });
  };
  return (
    <div style={{ display: "contents" }}>
      <button
        type="button"
        role="menuitem"
        aria-haspopup="menu"
        aria-expanded={at !== undefined}
        disabled={busy}
        onClick={(event) => {
          // Enter and Space click without a pointer.
          keyed.current = event.detail === 0;
          if (at) setAt(undefined);
          else open(event.currentTarget);
        }}
        onKeyDown={(event) => {
          if (event.key !== "ArrowRight") return;
          keyed.current = true;
          open(event.currentTarget);
        }}
      >
        Paths to GC roots<span aria-hidden="true">›</span>
      </button>
      {at ? (
        <div
          ref={choices}
          className="wb-menu wb-submenu"
          role="menu"
          aria-label="Paths to GC roots"
          style={{ left: at.x, top: at.y }}
          onKeyDown={(event) => {
            if (event.key !== "ArrowLeft") return;
            const entry = event.currentTarget.previousElementSibling as HTMLElement;
            setAt(undefined);
            entry.focus();
          }}
        >
          <PathChoices busy={busy} onPick={onPick} onCustom={onCustom} />
        </div>
      ) : null}
    </div>
  );
}

function Queries({ queries, busy, onRun, onCustom, onClose }: QueriesProps) {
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
            .map(({ query, label, flags }) =>
              query.name === PATHS ? (
                <PathsSubmenu
                  key={label}
                  busy={busy}
                  onPick={(chosen) => {
                    onClose();
                    onRun(query.name, chosen);
                  }}
                  onCustom={() => {
                    onClose();
                    onCustom(query.name);
                  }}
                />
              ) : (
              <button
                key={label}
                type="button"
                role="menuitem"
                disabled={busy}
                title={query.help}
                onClick={() => {
                  onClose();
                  // Without exclusions it is the plain retained set, so they are asked for.
                  if (query.name === "customized_retained_set") onCustom(query.name);
                  else onRun(query.name, flags);
                }}
              >
                {query.name === "customized_retained_set" ? `${label}…` : label}
              </button>
              ),
            )}
        </div>
      ))}
    </>
  );
}

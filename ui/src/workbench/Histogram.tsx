/** The toolbars of a histogram (P2-08) and a dominator tree (P2-14): how the rows are grouped, and the class filter. */
import { columnLabel, count } from "./format";
import { inView } from "./ResultTable";
import { DOMINATOR_GROUPINGS, GROUPINGS, useWorkbenchStore, type Run, type Tab } from "./store";

/** The words of a run that is a histogram. */
export function isHistogram(run: Run | undefined): string[] | undefined {
  return run?.command[0] === "histogram" ? run.command : undefined;
}

/** The same of a dominator tree. */
export function isDominators(run: Run | undefined): string[] | undefined {
  const query = run?.command[0];
  return query === "dominator_tree" || query === "show_dominator_tree" ? run?.command : undefined;
}

function ClassFilter({ tab }: { tab: Tab }) {
  const table = tab.table!;
  const error = table.filterError?.column === "class" ? table.filterError.message : undefined;

  function apply(text: string) {
    if (text === (table.filters.class ?? "") && !error) return;
    const filters = { ...table.filters, class: text };
    if (!text) delete (filters as Partial<typeof filters>).class;
    void useWorkbenchStore.getState().arrange(tab.id, { sort: table.sort, filters }, "class");
  }

  return (
    <label className="wb-class-filter">
      Filter
      <input
        aria-label={`Filter ${columnLabel({ name: "class", type: "text" })}`}
        aria-invalid={error ? true : undefined}
        spellCheck={false}
        defaultValue={table.filters.class ?? ""}
        onBlur={(event) => apply(event.currentTarget.value)}
        onKeyDown={(event) => event.key === "Enter" && apply(event.currentTarget.value)}
      />
      <span aria-hidden="true">regex</span>
      {error ? (
        <span className="wb-filter-error" role="alert">
          {error}
        </span>
      ) : null}
    </label>
  );
}

/** Estimate or exact, and one button for the selected rows or all in view. */
function RetainedControls({ tab, busy }: { tab: Tab; busy: boolean }) {
  const exact = useWorkbenchStore((state) => state.exact);
  const { toggleExact, calculate } = useWorkbenchStore.getState();
  const selected = tab.selected.length;
  return (
    <div className="wb-retained">
      <button
        type="button"
        title="Estimate: a quick lower bound. Exact: measure each row's retained set."
        disabled={busy}
        onClick={toggleExact}
      >
        Retained: {exact ? "exact" : "estimate"}
      </button>
      <button
        type="button"
        disabled={busy}
        onClick={() => void calculate(tab.id, selected ? tab.selected.map((row) => row.path) : inView.paths)}
      >
        Calculate {selected ? `${count(selected)} selected` : "shown"}
      </button>
    </div>
  );
}

type BarProps = { tab: Tab; command: string[]; busy: boolean };

function Groups({
  tab,
  command,
  busy,
  label,
  groupings,
}: BarProps & { label: string; groupings: readonly { flag: string | undefined; label: string }[] }) {
  const { regroup } = useWorkbenchStore.getState();
  const grouped = groupings.find((grouping) => grouping.flag && command.includes(grouping.flag))?.flag;
  return (
    <>
      <div className="wb-groups" role="group" aria-label={label}>
        <span className="wb-muted">{label}</span>
        {groupings.map((grouping) => (
          <button
            key={grouping.label}
            type="button"
            aria-pressed={grouping.flag === grouped}
            disabled={busy}
            onClick={() => regroup(tab.id, grouping.flag)}
          >
            {grouping.label}
          </button>
        ))}
      </div>
      {tab.table ? <ClassFilter key={tab.table.resultId} tab={tab} /> : null}
    </>
  );
}

export function DominatorBar(props: BarProps) {
  return <Groups {...props} label="Show as" groupings={DOMINATOR_GROUPINGS} />;
}

export function HistogramBar({ tab, command, busy }: BarProps) {
  return (
    <>
      <Groups tab={tab} command={command} busy={busy} label="Group by" groupings={GROUPINGS} />
      {tab.table?.columns.some((column) => column.name === "retained_size") ? (
        <RetainedControls tab={tab} busy={busy} />
      ) : null}
    </>
  );
}

import type { MouseEvent } from "react";

import { columnLabel, count, sizeCell } from "./format";
import type { QueryCell, QueryColumn, QueryPage } from "./query-client";

/** Package part dim, class name normal. */
function ClassName({ name }: { name: string }) {
  const array = name.indexOf("[");
  const at = name.lastIndexOf(".", array < 0 ? name.length : array) + 1;
  return (
    <span title={name}>
      <i>{name.slice(0, at)}</i>
      {name.slice(at)}
    </span>
  );
}

export function ResultValue({ column, value }: { column: QueryColumn; value: QueryCell }) {
  if (value === null) return <i>null</i>;
  if (Array.isArray(value)) {
    const percent = (value[0] * 100) / Math.max(value[1], 1);
    return (
      <>
        <b style={{ width: percent }} />
        {percent.toFixed(1)}%
      </>
    );
  }
  if (typeof value === "number") return <>{column.type === "bytes" ? sizeCell(value) : count(value)}</>;
  if (column.name === "class") return <ClassName name={String(value)} />;
  return <>{String(value)}</>;
}


function isNumber(column: QueryColumn) {
  return column.type === "bytes" || column.type === "count";
}

export function ResultTable({
  page,
  selected,
  onSelect,
}: {
  page: QueryPage;
  selected: number[];
  onSelect: (selected: number[]) => void;
}) {
  function choose(event: MouseEvent, at: number) {
    const rest = selected.filter((other) => other !== at);
    if (event.ctrlKey || event.metaKey) {
      onSelect(selected.includes(at) ? rest : [...rest, at]);
      return;
    }
    const from: number | undefined = selected[selected.length - 1];
    if (event.shiftKey && from !== undefined) {
      const step = from <= at ? 1 : -1;
      const range = Array.from({ length: Math.abs(at - from) + 1 }, (_, n) => from + n * step);
      onSelect([...selected.filter((other) => !range.includes(other)), ...range]);
      return;
    }
    onSelect([at]);
  }

  return (
    <table className="wb-table">
      <thead>
        <tr>
          {page.columns.map((column) => (
            <th key={column.name} scope="col" data-column={column.name} data-number={isNumber(column) || undefined}>
              {columnLabel(column)}
            </th>
          ))}
        </tr>
      </thead>
      <tbody>
        {page.rows.map((row, at) => (
          <tr key={at} aria-selected={selected.includes(at)} onClick={(event) => choose(event, at)}>
            {page.columns.map((column, n) => (
              <td key={column.name} data-number={isNumber(column) || undefined}>
                <ResultValue column={column} value={row.cells[n]} />
              </td>
            ))}
          </tr>
        ))}
      </tbody>
    </table>
  );
}

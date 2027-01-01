import type { QueryCell, QueryColumn } from "./query-client";

const COLUMN_LABELS: Record<string, string> = {
  referenced_objects: "Behind",
  referenced_shallow_size: "Their shallow",
  class: "Class",
  objects: "Objects",
  address: "Address",
  shallow_size: "Shallow",
  retained_size: "Retained",
  min_retained_size: "Min. retained",
  retained_share: "Share of heap",
};

export const NOT_AVAILABLE = "not available";

const MB = 1024 * 1024;

function oneDecimal(value: number): string {
  return value.toLocaleString("en-US", { minimumFractionDigits: 1, maximumFractionDigits: 1 });
}

/** Names that do not read as words. */
const NAMES: Record<string, string> = { path2gc: "Paths to GC roots", numberOfPaths: "Number of paths" };

export function sentenceCase(name: string): string {
  if (name in NAMES) return NAMES[name]!;
  const words = name.replace(/_/g, " ");
  return words.charAt(0).toUpperCase() + words.slice(1);
}

export function columnLabel(column: QueryColumn): string {
  return COLUMN_LABELS[column.name] ?? sentenceCase(column.name);
}

export function count(value: number): string {
  return value.toLocaleString("en-US");
}

/** A size in a sentence. */
export function size(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  return bytes < MB ? `${oneDecimal(bytes / 1024)} KB` : `${oneDecimal(bytes / MB)} MB`;
}

/** A size in a table cell: MB, with the unit written only below that. */
export function sizeCell(bytes: number): string {
  return bytes < MB ? size(bytes) : oneDecimal(bytes / MB);
}

/** A share of the heap, as [part, whole], in percent. */
export function sharePercent([part, whole]: [number, number]): number {
  return (part * 100) / Math.max(whole, 1);
}

/** A cell as the table shows it, in plain text. */
export function cellText(column: QueryColumn, value: QueryCell): string {
  if (value === null) return "null";
  if (Array.isArray(value)) return `${sharePercent(value).toFixed(1)}%`;
  if (typeof value === "number") return column.type === "bytes" ? sizeCell(value) : count(value);
  return String(value);
}

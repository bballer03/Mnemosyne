import type { QueryColumn } from "./query-client";

const COLUMN_LABELS: Record<string, string> = {
  class: "Class",
  objects: "Objects",
  address: "Address",
  shallow_size: "Shallow",
  retained_size: "Retained",
  min_retained_size: "Min. retained",
  retained_share: "Share of heap",
};

const MB = 1024 * 1024;

function oneDecimal(value: number): string {
  return value.toLocaleString("en-US", { minimumFractionDigits: 1, maximumFractionDigits: 1 });
}

export function sentenceCase(name: string): string {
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

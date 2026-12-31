/** The registry queries of the open heap, as the host answers them (P2-25). */
export type QueryColumn = {
  name: string;
  type: "address" | "text" | "count" | "bytes" | "share";
};

export type QueryInfo = { name: string; help: string; objects: "none" | "optional" | "required" };

export type QueryCell = string | number | boolean | null | [part: number, whole: number];

export type QueryPage = {
  resultId: string;
  columns: QueryColumn[];
  totalRows: number;
  totals: Record<string, number>;
  rows: { cells: QueryCell[]; hasChildren: boolean }[];
  note: string | null;
};

export type QueryBridge = {
  listQueries: () => Promise<QueryInfo[]>;
  runQuery: (command: string[]) => Promise<QueryPage>;
  closeQueryResult: (resultId: string) => Promise<void>;
};

declare global {
  interface Window {
    __MNEMOSYNE_QUERY_BRIDGE__?: QueryBridge;
  }
}

export function queryBridge(): QueryBridge | undefined {
  return globalThis.window?.__MNEMOSYNE_QUERY_BRIDGE__;
}

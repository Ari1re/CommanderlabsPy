// Collection types (the engine keeps the data: core/src/collection.rs).

export interface ScanHit {
  name: string;
  set_code?: string | null;
  collector_number?: string | null;
  set_name?: string | null;
  image?: string | null;
  confidence: number;
}

export interface CollectionEntry {
  id: string;
  name: string;
  set_code: string | null;
  collector_number: string | null;
  foil: boolean;
  qty: number;
  folder: string | null;
  added: number;
  updated: number;
  image: string;
  type_line: string;
  colors: string;
  cmc: number;
  price: number | null;
  known: boolean;
}

export interface CollectionFolder {
  id: string;
  name: string;
  color: string;
  updated: number;
}

export interface CollectionData {
  entries: CollectionEntry[];
  folders: CollectionFolder[];
  cards: number;
  value: number;
}

export interface MergeReport {
  added: number;
  updated: number;
  removed: number;
  folders: number;
}

/** Folder colours to pick from. */
export const FOLDER_COLORS = ['#c9a45c', '#4f93d6', '#d0605a', '#4fa36a', '#9a76c9', '#d48a3c', '#4fb3b0', '#c96b9e', '#8a8f99'];

/** Sync codes look like commanderlab://collection/sync?h=…&p=…&t=… */
export function isSyncLink(text: string) {
  return /collection\/sync\?/.test(text) && /[?&]t=/.test(text);
}

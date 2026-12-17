import { useSyncExternalStore } from "react";

/** Whether the panel's Running section is open, kept across visits. The
 * terminal's status pill reads it too: with the section open in a shown
 * panel, the pill would repeat it. */
const KEY = "twapp-runs-open";
const listeners = new Set<() => void>();

function read(): boolean {
  try {
    return localStorage.getItem(KEY) === "1";
  } catch {
    return false;
  }
}

let open = read();

export function setRunsOpen(next: boolean) {
  open = next;
  try {
    localStorage.setItem(KEY, next ? "1" : "0");
  } catch {
    // Not kept past this visit.
  }
  listeners.forEach((l) => l());
}

export function useRunsOpen(): boolean {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => open,
  );
}

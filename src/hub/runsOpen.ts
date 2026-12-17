/** Whether the panel's Running section is open, kept across visits. Hub
 * holds it: the section opens and folds it, and the terminal's status pill
 * hides its capsule while the open section shows the same runs. */
const KEY = "twapp-runs-open";

export function loadRunsOpen(): boolean {
  try {
    return localStorage.getItem(KEY) === "1";
  } catch {
    return false;
  }
}

export function saveRunsOpen(open: boolean) {
  try {
    localStorage.setItem(KEY, open ? "1" : "0");
  } catch {
    // Not kept past this visit.
  }
}

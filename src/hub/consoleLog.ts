import { hubApi } from "./api";

/** Lines copied to the window's log per minute, so a loop of errors cannot fill it. */
const PER_MINUTE = 20;

/**
 * Copy the page's console errors and warnings to the window's log, where
 * they outlive the page. Tauri reports a terminal output message it failed
 * to fetch only on the console, and that is what explains a terminal whose
 * output stopped.
 */
export function copyConsoleToLog() {
  let windowStart = 0;
  let sent = 0;
  for (const level of ["error", "warn"] as const) {
    const original = console[level].bind(console);
    console[level] = (...args: unknown[]) => {
      original(...args);
      const now = Date.now();
      if (now - windowStart > 60_000) {
        windowStart = now;
        sent = 0;
      }
      if (++sent > PER_MINUTE) return;
      hubApi.log(`console.${level}: ${args.map(describe).join(" ")}`);
    };
  }
}

/** The most of one console argument the log keeps. */
const ARG_CHARS = 500;

/**
 * A console argument as short text. Bytes are described, never written out:
 * they are usually terminal output, which may hold secrets.
 */
function describe(value: unknown): string {
  if (value instanceof Error) return clip(`${value.name}: ${value.message}`);
  if (typeof value === "string") return clip(value);
  const bytes = (v: unknown) =>
    v instanceof ArrayBuffer ? `<ArrayBuffer ${v.byteLength} bytes>` : ArrayBuffer.isView(v) ? `<${v.constructor.name} ${v.byteLength} bytes>` : null;
  const described = bytes(value);
  if (described) return described;
  try {
    return clip(JSON.stringify(value, (_key, v) => bytes(v) ?? (typeof v === "string" ? clip(v) : v)) ?? String(value));
  } catch {
    return clip(String(value));
  }
}

function clip(text: string): string {
  return text.length > ARG_CHARS ? `${text.slice(0, ARG_CHARS)}...(${text.length - ARG_CHARS} more)` : text;
}

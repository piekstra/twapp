import { Terminal, type ITheme, type ILink } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebglAddon } from "@xterm/addon-webgl";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { openUrl } from "@tauri-apps/plugin-opener";
import { copyText, hubApi } from "./api";
import { OutputChannel } from "./outputChannel";
import { nextReattach, type GapRun } from "./reattachBackoff";
import { pathLinks } from "./terminalLinks";
import { isImageFile } from "../utils/file";

interface HostedTerminal {
  key: string;
  tab: string;
  term: Terminal;
  fit: FitAddon;
  element: HTMLDivElement;
  started: boolean;
  starting: Promise<void> | null;
  /** The PTY exited; the screen stays, and Enter starts it again. */
  exited: boolean;
  /** Started, but nothing has arrived to draw yet. */
  waiting: boolean;
  /** The last start failure shown, so the event and the rejected call that
   * both report it print it once. */
  lastFailure?: { error: string; at: number };
  /** Where the PTY's output arrives. */
  channel: OutputChannel | null;
  /** Lost messages in a row on this terminal. */
  gaps: GapRun;
  reattachTimer: ReturnType<typeof setTimeout> | null;
}

function isResetMarker(message: unknown): boolean {
  return typeof message === "object" && message !== null && !ArrayBuffer.isView(message) &&
    !(message instanceof ArrayBuffer) && !Array.isArray(message) && (message as { reset?: boolean }).reset === true;
}

type FileOpener = (path: string, directory: string) => void;
/** An image path the pointer rests on, where it is, or null once it leaves. */
export type ImageHover = { path: string; directory: string; x: number; y: number } | null;

function id(key: string, tab: string) {
  return `${key}\u0000${tab}`;
}

function toBytes(message: unknown): Uint8Array | string {
  if (message instanceof ArrayBuffer) return new Uint8Array(message);
  if (ArrayBuffer.isView(message)) {
    return new Uint8Array(message.buffer, message.byteOffset, message.byteLength);
  }
  if (Array.isArray(message)) return Uint8Array.from(message as number[]);
  return String(message);
}

/**
 * Owns one xterm per session tab. Terminals survive switching so their screen
 * and scrollback stay intact; only the terminal on screen holds the WebGL
 * renderer, so a single WebGL context exists however many sessions are open.
 */
export class TerminalManager {
  private terminals = new Map<string, HostedTerminal>();
  private active: HostedTerminal | null = null;
  private webgl: WebglAddon | null = null;
  private theme: ITheme;
  private fontFamily = '"SF Mono", "Fira Code", "Cascadia Code", Menlo, monospace';
  private fontSize = 14;
  private copyOnSelect = true;
  private openFile: FileOpener = () => {};
  private hoverImage: (hover: ImageHover) => void = () => {};
  private resizeObserver: ResizeObserver;
  private fitTimer: ReturnType<typeof setTimeout> | null = null;
  private waitingListeners = new Set<() => void>();

  constructor(theme: ITheme) {
    this.theme = theme;
    this.resizeObserver = new ResizeObserver(() => this.scheduleFit());
  }

  /** Whether a tab started and has shown nothing yet. */
  isWaiting(key: string, tab: string): boolean {
    return this.terminals.get(id(key, tab))?.waiting ?? false;
  }

  /** Called whenever a tab starts or stops waiting for its first output. */
  onWaitingChange(listener: () => void): () => void {
    this.waitingListeners.add(listener);
    return () => this.waitingListeners.delete(listener);
  }

  private setWaiting(hosted: HostedTerminal, waiting: boolean) {
    if (hosted.waiting === waiting) return;
    hosted.waiting = waiting;
    for (const listener of this.waitingListeners) listener();
  }

  setFileOpener(fn: FileOpener) {
    this.openFile = fn;
  }

  setImageHover(fn: (hover: ImageHover) => void) {
    this.hoverImage = fn;
  }

  setFontFamily(fontFamily: string) {
    this.fontFamily = fontFamily;
    for (const t of this.terminals.values()) t.term.options.fontFamily = fontFamily;
    this.scheduleFit();
  }

  /** `copy_on_select` in config.yaml; on by default. */
  setCopyOnSelect(on: boolean) {
    this.copyOnSelect = on;
  }

  setTheme(theme: ITheme, forKey?: string) {
    if (!forKey) this.theme = theme;
    for (const t of this.terminals.values()) {
      if (!forKey || t.key === forKey) t.term.options.theme = theme;
    }
  }

  private create(key: string, tab: string, theme?: ITheme): HostedTerminal {
    const element = document.createElement("div");
    element.className = "hub-terminal";
    const term = new Terminal({
      theme: theme ?? this.theme,
      fontFamily: this.fontFamily,
      fontSize: this.fontSize,
      cursorBlink: true,
      cursorStyle: "block",
      macOptionIsMeta: true,
      allowProposedApi: true,
      scrollback: 10000,
      linkHandler: {
        activate: (_event, uri) => {
          openUrl(uri).catch(console.error);
        },
      },
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.loadAddon(new WebLinksAddon((_event, uri) => openUrl(uri).catch(console.error)));

    // Copy on select: a selection made with the mouse goes to the clipboard when the button is
    // released, wherever it is released. Only a selection made during that press counts, so a click
    // never copies an old one again. xterm reports no change when a press reselects the range it
    // last cleared, so a selection that moved counts too. Programs that capture the mouse (Claude
    // Code's fullscreen renderer, vim) make no terminal selection, and copy their own.
    let selectedDuringPress = false;
    term.onSelectionChange(() => {
      selectedDuringPress = true;
    });
    element.addEventListener(
      "mousedown",
      (e) => {
        if (e.button !== 0) return;
        const hosted = this.terminals.get(id(key, tab));
        if (hosted) this.retryNow(hosted);
        selectedDuringPress = false;
        const before = JSON.stringify(term.getSelectionPosition() ?? null);
        window.addEventListener(
          "mouseup",
          () =>
            setTimeout(() => {
              if (!this.copyOnSelect || !term.hasSelection()) return;
              if (!selectedDuringPress && JSON.stringify(term.getSelectionPosition() ?? null) === before) return;
              const text = term.getSelection();
              if (text.trim()) copyText(text).catch(console.error);
            }),
          { once: true, capture: true },
        );
      },
      true,
    );

    term.attachCustomKeyEventHandler((e) => {
      if (e.type !== "keydown" || !e.altKey || e.metaKey || e.ctrlKey) return true;
      if (e.key === "ArrowLeft") {
        term.input("\x1bb");
        return false;
      }
      if (e.key === "ArrowRight") {
        term.input("\x1bf");
        return false;
      }
      if (e.key === "Backspace") {
        term.input("\x1b\x7f");
        return false;
      }
      return true;
    });

    term.registerLinkProvider({
      provideLinks: (bufferLineNumber, callback) => {
        const row = (y: number) => {
          const line = term.buffer.active.getLine(y - 1);
          return line ? { text: line.translateToString(), wrapped: line.isWrapped } : undefined;
        };
        const links: ILink[] = pathLinks(row, bufferLineNumber, term.cols).map((link) => ({
          range: { start: link.start, end: link.end },
          text: link.text,
          decorations: { pointerCursor: true, underline: true },
          activate: (event, linkText) => {
            if (event.metaKey) {
              this.hoverImage(null);
              this.openFile(linkText.replace(/:\d+$/, ""), key);
            }
          },
          ...(isImageFile(link.text)
            ? {
                hover: (event: MouseEvent, linkText: string) =>
                  this.hoverImage({ path: linkText, directory: key, x: event.clientX, y: event.clientY }),
                leave: () => this.hoverImage(null),
              }
            : {}),
        }));
        callback(links.length > 0 ? links : undefined);
      },
    });

    term.onData((data) => {
      const hosted = this.terminals.get(id(key, tab));
      if (hosted) this.retryNow(hosted);
      if (hosted?.exited) {
        if (data.includes("\r")) this.restart(hosted);
        return;
      }
      hubApi.write(key, tab, data).catch(console.error);
    });
    term.onResize(({ rows, cols }) => {
      hubApi.resize(key, tab, rows, cols).catch(console.error);
    });

    const hosted: HostedTerminal = {
      key, tab, term, fit, element,
      started: false, starting: null, exited: false, waiting: false, channel: null,
      gaps: { count: 0, at: 0 }, reattachTimer: null,
    };
    this.terminals.set(id(key, tab), hosted);
    return hosted;
  }

  has(key: string, tab: string) {
    return this.terminals.has(id(key, tab));
  }

  /**
   * Put a tab's terminal in `host`, moving the WebGL renderer to it, and start
   * or re-attach its PTY the first time it is shown.
   */
  show(key: string, tab: string, host: HTMLElement, theme?: ITheme) {
    let hosted = this.terminals.get(id(key, tab));
    const fresh = !hosted;
    if (!hosted) hosted = this.create(key, tab, theme);

    if (this.active && this.active !== hosted) {
      this.active.element.style.display = "none";
      this.dropWebgl();
    }

    if (hosted.element.parentElement !== host) host.appendChild(hosted.element);
    hosted.element.style.display = "block";
    if (fresh) hosted.term.open(hosted.element);
    this.active = hosted;
    this.resizeObserver.disconnect();
    this.resizeObserver.observe(host);

    this.attachWebgl(hosted);
    hosted.fit.fit();
    hosted.term.focus();

    if (!hosted.started && !hosted.starting && !hosted.exited) this.begin(hosted);
    else this.retryNow(hosted);
  }

  private begin(hosted: HostedTerminal) {
    this.setWaiting(hosted, true);
    hosted.starting = this.start(hosted).finally(() => {
      hosted.starting = null;
    });
  }

  private restart(hosted: HostedTerminal) {
    hosted.exited = false;
    hosted.term.write("\r\n");
    this.begin(hosted);
  }

  /** The tab's PTY exited: keep its screen and offer a restart. */
  markExited(key: string, tab: string) {
    const hosted = this.terminals.get(id(key, tab));
    if (!hosted) return;
    hosted.started = false;
    hosted.exited = true;
    this.setWaiting(hosted, false);
    hosted.term.write("\r\n\x1b[2m[The terminal exited. Press Enter to start it again.]\x1b[0m\r\n");
  }

  /**
   * The tab's PTY was stopped outside the window (`twapp suspend`). On screen
   * the text stays and Enter resumes it; off screen it is cleared, so showing
   * it resumes the session as it does any suspended one.
   */
  markSuspended(key: string, tab: string) {
    const hosted = this.terminals.get(id(key, tab));
    if (!hosted) return;
    if (this.active !== hosted) {
      this.reset(key, tab);
      return;
    }
    hosted.started = false;
    hosted.exited = true;
    this.setWaiting(hosted, false);
    hosted.term.write("\r\n\x1b[2m[Suspended. Press Enter to resume.]\x1b[0m\r\n");
  }

  /** The tab's PTY was started outside the window (`twapp wake`): on screen, attach to it now. */
  markWoken(key: string, tab: string) {
    const hosted = this.terminals.get(id(key, tab));
    if (!hosted || hosted.started || hosted.starting) return;
    hosted.exited = false;
    if (this.active === hosted) this.begin(hosted);
  }

  /** A start failed in the backend, including one begun before this terminal showed. */
  markFailed(key: string, tab: string, error: string) {
    const hosted = this.terminals.get(id(key, tab));
    if (!hosted) return;
    hosted.started = false;
    hosted.exited = true;
    this.setWaiting(hosted, false);
    const now = Date.now();
    if (hosted.lastFailure && hosted.lastFailure.error === error && now - hosted.lastFailure.at < 5000) return;
    hosted.lastFailure = { error, at: now };
    hosted.term.write(`\r\n\x1b[31mCould not start this terminal: ${error}\x1b[0m\r\n\x1b[2m[Press Enter to try again.]\x1b[0m\r\n`);
  }

  keys(): Set<string> {
    return new Set([...this.terminals.values()].map((t) => t.key));
  }

  private async start(hosted: HostedTerminal) {
    const dims = hosted.fit.proposeDimensions();
    const rows = dims?.rows && dims.rows > 0 ? dims.rows : 24;
    const cols = dims?.cols && dims.cols > 0 ? dims.cols : 80;
    try {
      hosted.started = true;
      await hubApi.start(hosted.key, hosted.tab, rows, cols, this.openChannel(hosted));
      if (!hosted.exited) this.nudgeRedraw(hosted);
    } catch (error) {
      this.markFailed(hosted.key, hosted.tab, String(error));
    }
  }

  /** A new channel for the tab's output, closing the one it replaces. */
  private openChannel(hosted: HostedTerminal): OutputChannel {
    hosted.channel?.close();
    const channel = new OutputChannel(
      (message) => this.receive(hosted, message),
      (missing, waiting) => {
        if (hosted.channel !== channel) return;
        hosted.channel = null;
        const { run, delayMs: delay } = nextReattach(hosted.gaps, Date.now());
        hosted.gaps = run;
        hubApi.log(
          `${hosted.key} ${hosted.tab}: output message ${missing} never arrived and ${waiting} later ones waited on it; ` +
            `attaching again${delay ? ` in ${delay / 1000} s (${hosted.gaps.count} in a row)` : ""}`,
        );
        if (delay) {
          hosted.term.write(`\r\n\x1b[2m[Output stopped arriving. Attaching again in ${delay / 1000} s; click or press a key to try now.]\x1b[0m\r\n`);
        }
        // Off screen too: a hidden terminal keeps its screen current, and the
        // backend would otherwise keep sending to a channel nobody reads, as
        // it does until a delayed attach replaces the channel.
        if (hosted.reattachTimer) clearTimeout(hosted.reattachTimer);
        hosted.reattachTimer = setTimeout(() => {
          hosted.reattachTimer = null;
          if (hosted.started && !hosted.exited && !hosted.channel) this.reattach(hosted);
        }, delay);
      },
    );
    hosted.channel = channel;
    return channel;
  }

  private receive(hosted: HostedTerminal, message: unknown) {
    if (isResetMarker(message)) {
      hosted.term.reset();
      return;
    }
    const data = toBytes(message);
    if (hosted.waiting && (typeof data === "string" ? data.length : data.byteLength) > 0) this.setWaiting(hosted, false);
    const term = hosted.term;
    const buf = term.buffer.active;
    if (buf.viewportY >= buf.baseY) {
      term.write(data);
    } else {
      const saved = buf.viewportY;
      term.write(data, () => term.scrollToLine(saved));
    }
  }

  /** A terminal waiting out a lost message attaches now: it was shown, clicked or typed in. */
  private retryNow(hosted: HostedTerminal) {
    if (!hosted.reattachTimer || hosted.channel || hosted.exited) return;
    clearTimeout(hosted.reattachTimer);
    hosted.reattachTimer = null;
    this.reattach(hosted);
  }

  /**
   * Attach a running tab's terminal to its PTY again on a new channel: the
   * backend clears the screen and replays the PTY's recent output. Sized
   * from the terminal itself, which keeps its size while off screen.
   */
  private reattach(hosted: HostedTerminal) {
    const { rows, cols } = hosted.term;
    hubApi
      .start(hosted.key, hosted.tab, rows, cols, this.openChannel(hosted))
      .then(() => this.nudgeRedraw(hosted))
      .catch((error) => this.markFailed(hosted.key, hosted.tab, String(error)));
  }

  /**
   * A replayed buffer can start partway through a frame. Harness TUIs redraw
   * fully on a size change, so a one-column wiggle repaints the screen.
   */
  private nudgeRedraw(hosted: HostedTerminal) {
    const { rows, cols } = hosted.term;
    if (cols < 2) return;
    hubApi.resize(hosted.key, hosted.tab, rows, cols - 1).catch(() => {});
    setTimeout(() => {
      hubApi.resize(hosted.key, hosted.tab, hosted.term.rows, hosted.term.cols).catch(() => {});
    }, 60);
  }

  /** Forget a tab's terminal so its next show starts from a clean screen. */
  reset(key: string, tab: string) {
    const hosted = this.terminals.get(id(key, tab));
    if (!hosted) return;
    hosted.started = false;
    hosted.exited = false;
    this.setWaiting(hosted, false);
    hosted.term.reset();
  }

  dispose(key: string, tab?: string) {
    for (const [k, hosted] of [...this.terminals.entries()]) {
      if (hosted.key !== key || (tab && hosted.tab !== tab)) continue;
      if (this.active === hosted) {
        this.dropWebgl();
        this.active = null;
      }
      this.setWaiting(hosted, false);
      hosted.channel?.close();
      if (hosted.reattachTimer) clearTimeout(hosted.reattachTimer);
      hosted.term.dispose();
      hosted.element.remove();
      this.terminals.delete(k);
    }
  }

  hide() {
    if (!this.active) return;
    this.active.element.style.display = "none";
    this.dropWebgl();
    this.active = null;
  }

  pasteImage() {
    this.active?.term.input("\x16");
  }

  focus() {
    this.active?.term.focus();
  }

  fitActive() {
    this.active?.fit.fit();
  }

  private scheduleFit() {
    if (this.fitTimer) clearTimeout(this.fitTimer);
    this.fitTimer = setTimeout(() => this.active?.fit.fit(), 100);
  }

  private attachWebgl(hosted: HostedTerminal) {
    if (this.webgl) return;
    try {
      const addon = new WebglAddon();
      addon.onContextLoss(() => {
        hubApi.log(`${hosted.key} ${hosted.tab}: the terminal lost its WebGL context; drawing without it`);
        addon.dispose();
        if (this.webgl === addon) this.webgl = null;
      });
      hosted.term.loadAddon(addon);
      this.webgl = addon;
    } catch {
      this.webgl = null;
    }
  }

  private dropWebgl() {
    if (!this.webgl) return;
    try {
      this.webgl.dispose();
    } catch {
      // already disposed with its terminal
    }
    this.webgl = null;
  }
}
